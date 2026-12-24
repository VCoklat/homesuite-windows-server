//! Less to send for the apps behind the proxy. Text goes out compressed for browsers that take it (the
//! chat, search and RSS pages send theirs as is, three to four times as large), and an answer whose app
//! says nothing about keeping it gets an ETag from its content, so an unchanged file is not sent twice.
use std::io::{self, Write};
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use base64::Engine;
use bytes::Bytes;
use http_body::Frame;
use http_body_util::BodyExt;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, StatusCode};
use sha2::Digest;

use crate::web::{empty, full, Body, Resp};

/// smaller answers are sent as they are
const MIN: u64 = 1024;
/// larger ones are not held in memory for an ETag
const MAX_TAGGED: u64 = 2 << 20;
/// marks the ETag of an answer that went out compressed, to give the app back its own when the browser asks
const MARK: &str = "W/\"hs~";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Br,
    Gzip,
}

/// What the request says about it: the compression the browser takes, and the copy it already has.
#[derive(Default)]
pub struct Asked {
    kind: Option<Kind>,
    have: Option<String>,
    get: bool,
}

/// Reads the request's headers, and gives the app its own ETag back in them.
pub fn asked(method: &Method, h: &mut HeaderMap) -> Asked {
    let takes = |name: &str| {
        h.get_all(header::ACCEPT_ENCODING)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|s| s.split(','))
            .any(|e| {
                let mut p = e.split(';').map(str::trim);
                p.next().is_some_and(|n| n.eq_ignore_ascii_case(name))
                    && !p.any(|q| q.starts_with("q=0") && !q.contains(|c| ('1'..='9').contains(&c)))
            })
    };
    let kind = match method {
        // no body to compress
        &Method::HEAD => None,
        _ if takes("br") => Some(Kind::Br),
        _ if takes("gzip") => Some(Kind::Gzip),
        _ => None,
    };
    let have = h
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    if let Some(s) = have.as_ref().filter(|s| s.contains(MARK)) {
        if let Ok(v) = HeaderValue::from_str(&s.replace(MARK, "\"")) {
            h.insert(header::IF_NONE_MATCH, v);
        }
    }
    Asked {
        kind,
        have,
        get: method == Method::GET,
    }
}

fn value(h: &HeaderMap, n: HeaderName) -> &str {
    h.get(n).and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn length(h: &HeaderMap) -> Option<u64> {
    value(h, header::CONTENT_LENGTH).parse().ok()
}

fn is_text(content_type: &str) -> bool {
    let t = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    // events are sent one by one and must not wait
    t != "text/event-stream"
        && (t.starts_with("text/")
            || t.ends_with("+json")
            || t.ends_with("+xml")
            || matches!(
                t.as_str(),
                "application/json"
                    | "application/javascript"
                    | "application/x-javascript"
                    | "application/xml"
                    | "application/wasm"
                    | "font/ttf"
                    | "font/otf"
            ))
}

/// The app's answer, as small as this browser takes it.
pub async fn pack(r: Resp, asked: Asked) -> Resp {
    if r.status() != StatusCode::OK {
        return r;
    }
    let r = if asked.get && untold(r.headers()) {
        match tag(r, asked.have.as_deref()).await {
            Ok(r) if r.status() == StatusCode::OK => r,
            Ok(r) | Err(r) => return r,
        }
    } else {
        r
    };
    let h = r.headers();
    let as_is = h.contains_key(header::CONTENT_ENCODING)
        || value(h, header::CACHE_CONTROL).contains("no-transform")
        // a download: with its size, and to be continued where it stopped
        || value(h, header::CONTENT_DISPOSITION).starts_with("attachment")
        || length(h).is_some_and(|n| n < MIN)
        || !is_text(value(h, header::CONTENT_TYPE));
    match asked.kind {
        Some(kind) if !as_is => compress(r, kind),
        _ => r,
    }
}

/// the app says nothing about keeping this answer, and it is small enough to look at whole
fn untold(h: &HeaderMap) -> bool {
    [
        header::ETAG,
        header::LAST_MODIFIED,
        header::CACHE_CONTROL,
        header::EXPIRES,
        header::SET_COOKIE,
        header::CONTENT_DISPOSITION,
    ]
    .iter()
    .all(|n| !h.contains_key(n))
        && length(h).is_some_and(|n| (MIN..=MAX_TAGGED).contains(&n))
}

/// An ETag from the content: the browser still asks each time, but an unchanged file is not sent again.
async fn tag(r: Resp, have: Option<&str>) -> Result<Resp, Resp> {
    let (mut parts, body) = r.into_parts();
    let bytes = match body.collect().await {
        Ok(b) => b.to_bytes(),
        Err(_) => {
            return Err(crate::web::text(
                StatusCode::BAD_GATEWAY,
                "the app stopped answering",
            ))
        }
    };
    let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(&sha2::Sha256::digest(&bytes)[..12]);
    let tag = format!("W/\"hs-{hash}\"");
    parts
        .headers
        .insert(header::ETAG, HeaderValue::from_str(&tag).unwrap());
    // kept, but asked about each time
    parts
        .headers
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if have.is_some_and(|s| s.split(',').any(|t| t.trim() == tag)) {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(header::CONTENT_LENGTH);
        return Ok(Resp::from_parts(parts, empty()));
    }
    Ok(Resp::from_parts(parts, full(bytes)))
}

fn compress(r: Resp, kind: Kind) -> Resp {
    let (mut parts, body) = r.into_parts();
    let h = &mut parts.headers;
    // its length is not told beforehand: it comes bit by bit, and must go on so
    let live = h.remove(header::CONTENT_LENGTH).is_none();
    h.remove(header::ACCEPT_RANGES);
    h.insert(
        header::CONTENT_ENCODING,
        HeaderValue::from_static(match kind {
            Kind::Br => "br",
            Kind::Gzip => "gzip",
        }),
    );
    if !value(h, header::VARY)
        .to_ascii_lowercase()
        .contains("accept-encoding")
    {
        h.append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    }
    // the same page in other bytes: a strong ETag would promise the same bytes
    if let Some(t) = value(h, header::ETAG).strip_prefix('"') {
        if let Ok(v) = HeaderValue::from_str(&format!("{MARK}{t}")) {
            h.insert(header::ETAG, v);
        }
    }
    let enc = match kind {
        Kind::Br => Encoder::Br(Box::new(brotli::CompressorWriter::new(
            Vec::new(),
            16 << 10,
            5,
            19,
        ))),
        Kind::Gzip => Encoder::Gzip(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::new(6),
        )),
    };
    Resp::from_parts(
        parts,
        Packed {
            inner: body,
            enc: Some(enc),
            live,
        }
        .boxed(),
    )
}

enum Encoder {
    Br(Box<brotli::CompressorWriter<Vec<u8>>>),
    Gzip(flate2::write::GzEncoder<Vec<u8>>),
}

impl Encoder {
    fn part(&mut self, data: &[u8], flush: bool) -> io::Result<Vec<u8>> {
        match self {
            Encoder::Br(e) => {
                e.write_all(data)?;
                if flush {
                    e.flush()?;
                }
                Ok(std::mem::take(e.get_mut()))
            }
            Encoder::Gzip(e) => {
                e.write_all(data)?;
                if flush {
                    e.flush()?;
                }
                Ok(std::mem::take(e.get_mut()))
            }
        }
    }

    fn end(self) -> io::Result<Vec<u8>> {
        match self {
            Encoder::Br(e) => Ok(e.into_inner()),
            Encoder::Gzip(e) => e.finish(),
        }
    }
}

/// a body compressed as it passes
struct Packed {
    inner: Body,
    enc: Option<Encoder>,
    live: bool,
}

impl http_body::Body for Packed {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        let me = self.get_mut();
        loop {
            let Some(enc) = me.enc.as_mut() else {
                return Poll::Ready(None);
            };
            let out = match ready!(Pin::new(&mut me.inner).poll_frame(cx)) {
                Some(Ok(f)) => match f.into_data() {
                    Ok(d) => enc.part(&d, me.live),
                    Err(_) => continue,
                },
                // cut off: the browser must not take what came for the whole
                Some(Err(e)) => {
                    me.enc = None;
                    return Poll::Ready(Some(Err(e)));
                }
                None => me.enc.take().unwrap().end(),
            };
            match out {
                Ok(o) if o.is_empty() => continue,
                Ok(o) => return Poll::Ready(Some(Ok(Frame::data(o.into())))),
                Err(e) => return Poll::Ready(Some(Err(e))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use http_body_util::StreamBody;
    use std::io::Read;

    fn answer(headers: &[(&'static str, &str)], body: Body) -> Resp {
        let mut r = Resp::new(body);
        for (k, v) in headers {
            r.headers_mut().append(
                HeaderName::from_static(k),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        r
    }

    fn ask(headers: &[(&'static str, &str)]) -> (Asked, HeaderMap) {
        let mut h = HeaderMap::new();
        for (k, v) in headers {
            h.append(
                HeaderName::from_static(k),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        (asked(&Method::GET, &mut h), h)
    }

    async fn bytes(r: Resp) -> Bytes {
        r.into_body().collect().await.unwrap().to_bytes()
    }

    fn unbr(b: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        brotli::Decompressor::new(b, 4096)
            .read_to_end(&mut out)
            .unwrap();
        out
    }

    fn page() -> String {
        (0..4000)
            .map(|i| format!("<li>baris ke-{i}</li>"))
            .collect()
    }

    #[test]
    fn what_the_browser_takes() {
        assert_eq!(
            ask(&[("accept-encoding", "gzip, deflate, br, zstd")])
                .0
                .kind,
            Some(Kind::Br)
        );
        assert_eq!(ask(&[("accept-encoding", "gzip")]).0.kind, Some(Kind::Gzip));
        assert_eq!(
            ask(&[("accept-encoding", "br;q=0, gzip;q=0.5")]).0.kind,
            Some(Kind::Gzip)
        );
        assert_eq!(ask(&[("accept-encoding", "identity")]).0.kind, None);
        assert_eq!(ask(&[]).0.kind, None);
        let mut h = HeaderMap::new();
        h.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("br"));
        assert_eq!(asked(&Method::HEAD, &mut h).kind, None);
    }

    #[tokio::test]
    async fn text_is_compressed() {
        let p = page();
        let len = p.len().to_string();
        for (accept, name) in [("br, gzip", "br"), ("gzip", "gzip")] {
            let r = answer(
                &[
                    ("content-type", "text/html"),
                    ("content-length", &len),
                    ("etag", "\"v1\""),
                    ("vary", "Cookie"),
                ],
                full(p.clone()),
            );
            let r = pack(r, ask(&[("accept-encoding", accept)]).0).await;
            assert_eq!(r.headers()["content-encoding"], name);
            assert!(!r.headers().contains_key("content-length"));
            assert_eq!(r.headers()["etag"], "W/\"hs~v1\"");
            assert_eq!(r.headers().get_all("vary").iter().count(), 2);
            let b = bytes(r).await;
            assert!(b.len() * 4 < p.len(), "{} of {}", b.len(), p.len());
            let back = if name == "br" {
                unbr(&b)
            } else {
                let mut o = vec![];
                flate2::read::GzDecoder::new(&b[..])
                    .read_to_end(&mut o)
                    .unwrap();
                o
            };
            assert_eq!(back, p.as_bytes());
        }
    }

    #[tokio::test]
    async fn the_rest_is_left_alone() {
        let p = page();
        let len = p.len().to_string();
        let cc = ("cache-control", "no-store");
        for h in [
            vec![("content-type", "image/png"), ("content-length", &len), cc],
            vec![
                ("content-type", "text/css"),
                ("content-length", &len),
                ("content-encoding", "gzip"),
                cc,
            ],
            vec![("content-type", "text/event-stream"), cc],
            vec![
                ("content-type", "text/plain"),
                ("content-length", &len),
                ("content-disposition", "attachment; filename=a.txt"),
            ],
            vec![("content-type", "text/plain"), ("content-length", "20"), cc],
            vec![
                ("content-type", "application/json"),
                ("content-length", &len),
                ("cache-control", "no-transform"),
            ],
        ] {
            let before = h.iter().any(|x| x.0 == "content-encoding");
            let r = pack(
                answer(&h, full(p.clone())),
                ask(&[("accept-encoding", "br")]).0,
            )
            .await;
            assert_eq!(
                r.headers().contains_key("content-encoding"),
                before,
                "{h:?}"
            );
            assert_eq!(bytes(r).await, p.as_bytes());
        }
        let mut part = answer(
            &[
                ("content-type", "text/plain"),
                ("content-range", "bytes 0-9/20"),
            ],
            full(p.clone()),
        );
        *part.status_mut() = StatusCode::PARTIAL_CONTENT;
        assert!(!pack(part, ask(&[("accept-encoding", "br")]).0)
            .await
            .headers()
            .contains_key("content-encoding"));
    }

    #[tokio::test]
    async fn the_apps_own_etag_comes_back() {
        let (_, h) = ask(&[("if-none-match", "W/\"hs~v1\", \"b\"")]);
        assert_eq!(h["if-none-match"], "\"v1\", \"b\"");
        let (_, h) = ask(&[("if-none-match", "W/\"own\"")]);
        assert_eq!(h["if-none-match"], "W/\"own\"");
    }

    #[tokio::test]
    async fn an_untold_file_is_sent_once() {
        let p = page();
        let len = p.len().to_string();
        let h = [
            ("content-type", "text/javascript"),
            ("content-length", len.as_str()),
        ];
        let r = pack(
            answer(&h, full(p.clone())),
            ask(&[("accept-encoding", "br")]).0,
        )
        .await;
        let tag = r.headers()["etag"].to_str().unwrap().to_string();
        assert!(tag.starts_with("W/\"hs-"));
        assert_eq!(r.headers()["cache-control"], "no-cache");
        assert_eq!(unbr(&bytes(r).await), p.as_bytes());
        let again = [("accept-encoding", "br"), ("if-none-match", tag.as_str())];
        let r = pack(answer(&h, full(p.clone())), ask(&again).0).await;
        assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
        assert!(bytes(r).await.is_empty());
        // changed: sent again
        let r = pack(answer(&h, full(p.replace("ke-1", "ke-x"))), ask(&again).0).await;
        assert_eq!(r.status(), StatusCode::OK);
        // what the app says itself is left alone
        let own = [h[0], h[1], ("cache-control", "max-age=60")];
        let r = pack(answer(&own, full(p)), ask(&again).0).await;
        assert!(!r.headers().contains_key("etag"));
    }

    #[tokio::test]
    async fn what_comes_bit_by_bit_goes_on_so() {
        let parts = stream::iter(
            ["satu ", "dua ", "tiga"].map(|s| Ok::<_, io::Error>(Frame::data(Bytes::from(s)))),
        );
        let r = answer(
            &[("content-type", "application/json")],
            StreamBody::new(parts).boxed(),
        );
        let mut b = pack(r, ask(&[("accept-encoding", "br")]).0)
            .await
            .into_body();
        // each part can be read before the next one comes
        let mut seen = vec![];
        for want in ["satu ", "satu dua ", "satu dua tiga"] {
            seen.extend_from_slice(&b.frame().await.unwrap().unwrap().into_data().unwrap());
            let mut out = vec![0; 64];
            let n = brotli::Decompressor::new(&seen[..], 4096)
                .read(&mut out)
                .unwrap_or(0);
            assert_eq!(std::str::from_utf8(&out[..n]).unwrap(), want);
        }
    }

    #[tokio::test]
    async fn a_broken_answer_stays_broken() {
        let parts = stream::iter([
            Ok(Frame::data(Bytes::from("satu"))),
            Err(io::Error::other("cut")),
        ]);
        let r = answer(
            &[("content-type", "text/html")],
            StreamBody::new(parts).boxed(),
        );
        assert!(pack(r, ask(&[("accept-encoding", "gzip")]).0)
            .await
            .into_body()
            .collect()
            .await
            .is_err());
    }
}
