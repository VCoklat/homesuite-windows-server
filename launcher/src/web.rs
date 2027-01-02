//! The web server: listeners (plain or https with the local certificates), static files (with the
//! gzip copies made in the background, ranges, caching), and a reverse proxy (streaming, WebSockets)
//! that starts an app on its first request and compresses what it sends (pack.rs).
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use bytes::Bytes;
use futures_util::TryStreamExt;
use http_body::Frame;
use http_body_util::{combinators::BoxBody, BodyExt, Empty, Full, StreamBody};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use crate::calls;
use crate::pack;
use crate::proc::Service;
use crate::say;

pub type Body = BoxBody<Bytes, io::Error>;
pub type Req = Request<Incoming>;
pub type Resp = Response<Body>;
pub type BoxFut = Pin<Box<dyn Future<Output = Resp> + Send>>;
pub type Handler = Arc<dyn Fn(Req, Ctx) -> BoxFut + Send + Sync>;

#[derive(Clone)]
pub struct Ctx {
    pub remote: SocketAddr,
    /// the address of this PC that was used
    pub local: SocketAddr,
    pub https: bool,
}

pub fn full(b: impl Into<Bytes>) -> Body {
    Full::new(b.into()).map_err(|never| match never {}).boxed()
}

pub fn empty() -> Body {
    Empty::new().map_err(|never| match never {}).boxed()
}

pub fn text(status: StatusCode, s: impl Into<String>) -> Resp {
    let mut r = Response::new(full(s.into()));
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    r
}

pub fn html(status: StatusCode, s: impl Into<String>) -> Resp {
    let mut r = text(status, s);
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    r
}

pub fn json(s: impl Into<String>) -> Resp {
    let mut r = text(StatusCode::OK, s);
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub fn redirect(status: StatusCode, location: &str) -> Resp {
    let mut r = Response::new(empty());
    *r.status_mut() = status;
    if let Ok(v) = HeaderValue::from_str(location) {
        r.headers_mut().insert(header::LOCATION, v);
    }
    r
}

pub fn set(r: &mut Resp, name: &'static str, value: &str) {
    if let Ok(v) = HeaderValue::from_str(value) {
        r.headers_mut().insert(HeaderName::from_static(name), v);
    }
}

/// the Host the browser used (HTTP/2 puts it in the URI instead of a header)
pub fn host_of<B>(req: &Request<B>) -> String {
    req.headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(|s| s.to_string())
        .or_else(|| req.uri().authority().map(|a| a.to_string()))
        .unwrap_or_else(|| "localhost".into())
}

// ------------------------------------------------------------------------------------- listening
/// how long one may take to begin (a slow line, or a browser that opened a connection in advance)
const SILENT: Duration = Duration::from_secs(30);

/// `sound`: the port on this PC for the sound of calls (calls.rs), where a page may send it over its own port
pub async fn listen(
    addr: SocketAddr,
    tls: Option<Arc<rustls::ServerConfig>>,
    handler: Handler,
    sound: Option<u16>,
) -> io::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    let acceptor = tls.map(tokio_rustls::TlsAcceptor::from);
    tokio::spawn(async move {
        loop {
            let Ok((stream, remote)) = listener.accept().await else {
                // no room for another one just now: it stays so for a moment, and trying without a pause keeps a core busy
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let _ = stream.set_nodelay(true);
            let local = stream.local_addr().unwrap_or(addr);
            let handler = handler.clone();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                match acceptor {
                    None => {
                        serve_conn(
                            TokioIo::new(stream),
                            Ctx {
                                remote,
                                local,
                                https: false,
                            },
                            handler,
                        )
                        .await
                    }
                    Some(acc) => {
                        let mut b = [0u8; 1];
                        // who says nothing, or never finishes its greeting, does not hold a place for ever
                        let begins = timeout(SILENT, stream.peek(&mut b)).await;
                        match begins.unwrap_or(Ok(0)) {
                            Ok(1) if b[0] == 0x16 => {
                                if let Ok(Ok(tls)) = timeout(SILENT, acc.accept(stream)).await {
                                    serve_conn(
                                        TokioIo::new(tls),
                                        Ctx {
                                            remote,
                                            local,
                                            https: true,
                                        },
                                        handler,
                                    )
                                    .await
                                }
                            }
                            // neither TLS nor http: the length of a packet of sound
                            Ok(1) if b[0] == 0 && sound.is_some() => {
                                calls::pass_on(stream, sound.unwrap_or_default()).await
                            }
                            // plain http on an https port: send the browser to https
                            Ok(1) => {
                                serve_conn(
                                    TokioIo::new(stream),
                                    Ctx {
                                        remote,
                                        local,
                                        https: false,
                                    },
                                    to_https(),
                                )
                                .await
                            }
                            _ => {}
                        }
                    }
                }
            });
        }
    });
    Ok(())
}

fn to_https() -> Handler {
    Arc::new(|req: Req, _ctx: Ctx| -> BoxFut {
        Box::pin(async move {
            let pq = req
                .uri()
                .path_and_query()
                .map(|p| p.as_str())
                .unwrap_or("/");
            redirect(
                StatusCode::MOVED_PERMANENTLY,
                &format!("https://{}{}", host_of(&req), pq),
            )
        })
    })
}

async fn serve_conn<I>(io: I, ctx: Ctx, handler: Handler)
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let svc = hyper::service::service_fn(move |req: Req| {
        let h = handler.clone();
        let ctx = ctx.clone();
        async move {
            let mut r = h(req, ctx).await;
            r.headers_mut().remove(header::SERVER);
            Ok::<_, Infallible>(r)
        }
    });
    let mut b = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
    b.http1()
        .keep_alive(true)
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(std::time::Duration::from_secs(60));
    b.http2()
        .max_concurrent_streams(250)
        // (what is sent to us: with 64 KB at a time a photo from far away waited for each answer)
        .initial_stream_window_size(1 << 20)
        .initial_connection_window_size(2 << 20)
        .timer(hyper_util::rt::TokioTimer::new());
    let _ = b.serve_connection_with_upgrades(io, svc).await;
}

// ------------------------------------------------------------------------------------- static files
pub fn mime(path: &Path) -> &'static str {
    // lower case without allocating: extensions are short
    let raw = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .as_bytes();
    let mut buf = [0u8; 12];
    let ext = if raw.len() <= buf.len() {
        buf[..raw.len()].copy_from_slice(raw);
        buf[..raw.len()].make_ascii_lowercase();
        std::str::from_utf8(&buf[..raw.len()]).unwrap_or("")
    } else {
        ""
    };
    match ext {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "xml" => "text/xml; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "pdf" => "application/pdf",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "crt" | "cer" => "application/x-x509-ca-cert",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// a URL path under `root`, or None when it tries to leave it
pub fn resolve(root: &Path, url_path: &str) -> Option<PathBuf> {
    let decoded = percent_encoding::percent_decode_str(url_path)
        .decode_utf8()
        .ok()?;
    if decoded.contains('\0') || decoded.contains('\\') {
        return None;
    }
    let mut p = root.to_path_buf();
    for part in decoded.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None;
        }
        let c = Path::new(part);
        if c.components().count() != 1
            || !matches!(c.components().next(), Some(Component::Normal(_)))
        {
            return None;
        }
        p.push(part);
    }
    Some(p)
}

pub fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

pub fn is_dir(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

pub struct FileOpts<'a> {
    pub content_type: Option<&'a str>,
    pub status: StatusCode,
    pub gzip: bool,
}

impl Default for FileOpts<'_> {
    fn default() -> Self {
        FileOpts {
            content_type: None,
            status: StatusCode::OK,
            gzip: true,
        }
    }
}

/// sends a file: its gzip copy when the browser takes one, a byte range when asked, 304 when unchanged
pub async fn send_file(
    req_headers: &HeaderMap,
    method: &Method,
    path: &Path,
    opts: FileOpts<'_>,
) -> Resp {
    let Ok(meta) = tokio::fs::metadata(path).await else {
        return text(StatusCode::NOT_FOUND, "not found");
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut resp = Response::new(empty());
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(opts.content_type.unwrap_or_else(|| mime(path))).unwrap(),
    );
    h.insert(
        header::LAST_MODIFIED,
        HeaderValue::from_str(&httpdate::fmt_http_date(
            UNIX_EPOCH + std::time::Duration::from_secs(mtime),
        ))
        .unwrap(),
    );
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    // The plain file and its packed copies each have a tag of their own. A download that broke off is carried on from
    // where it stopped (Range with If-Range: the tag): the middle of another form would ruin the file.
    let base = format!("{:x}-{:x}", mtime, meta.len());
    let etag = |form: &str| match form {
        "" => format!("\"{base}\""),
        f => format!("\"{base}-{f}\""),
    };
    let asked = |n: header::HeaderName| req_headers.get(n).and_then(|v| v.to_str().ok());
    if opts.status == StatusCode::OK {
        if let Some(inm) = asked(header::IF_NONE_MATCH) {
            let known = inm
                .split(',')
                .map(|t| t.trim().trim_start_matches("W/"))
                .find(|t| ["", "br", "gz"].iter().any(|f| *t == etag(f)));
            if let Some(t) = known {
                resp.headers_mut()
                    .insert(header::ETAG, HeaderValue::from_str(t).unwrap());
                *resp.status_mut() = StatusCode::NOT_MODIFIED;
                return resp;
            }
        }
    }
    let mut range = asked(header::RANGE).map(|s| s.to_string());
    let mut form = "";
    if range.is_some() {
        if let Some(tag) = asked(header::IF_RANGE) {
            match ["", "br", "gz"].into_iter().find(|f| tag == etag(f)) {
                Some(f) => form = f,
                // another version, or a date: the whole file
                None => range = None,
            }
        }
    }
    let accepts = |enc: &str| {
        asked(header::ACCEPT_ENCODING)
            .map(|s| s.split(',').any(|e| e.trim().starts_with(enc)))
            .unwrap_or(false)
    };
    let mut file_path = path.to_path_buf();
    let mut len = meta.len();
    let mut sent = "";
    // (a picture or a video is never packed: not looked for on the disk each time)
    if opts.gzip && crate::precompress::compressible(path) {
        // brotli first (smaller), then gzip
        for (ext, name) in [("br", "br"), ("gz", "gzip")] {
            let c = PathBuf::from(format!("{}.{ext}", path.display()));
            let Ok(cm) = tokio::fs::metadata(&c).await else {
                continue;
            };
            resp.headers_mut()
                .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
            let wanted = if range.is_some() {
                form == ext
            } else {
                accepts(name)
            };
            if wanted && cm.modified().ok() >= meta.modified().ok() {
                file_path = c;
                len = cm.len();
                sent = ext;
                resp.headers_mut()
                    .insert(header::CONTENT_ENCODING, HeaderValue::from_static(name));
                break;
            }
        }
    }
    if sent != form {
        range = None; // the packed copy that was begun is gone
    }
    resp.headers_mut()
        .insert(header::ETAG, HeaderValue::from_str(&etag(sent)).unwrap());
    let (mut start, mut end) = (0u64, len.saturating_sub(1));
    if let Some(r) = range.as_deref().and_then(|r| r.strip_prefix("bytes=")) {
        if !r.contains(',') {
            let (a, b) = r.split_once('-').unwrap_or((r, ""));
            let parsed = match (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok()) {
                (Some(a), Some(b)) if a <= b => Some((a, b.min(len.saturating_sub(1)))),
                (Some(a), None) => Some((a, len.saturating_sub(1))),
                (None, Some(n)) if n > 0 => Some((len.saturating_sub(n), len.saturating_sub(1))),
                _ => None,
            };
            match parsed {
                Some((a, b)) if a < len => {
                    start = a;
                    end = b;
                    *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
                    resp.headers_mut().insert(
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes {a}-{b}/{len}")).unwrap(),
                    );
                }
                _ => {
                    let mut r = text(StatusCode::RANGE_NOT_SATISFIABLE, "");
                    r.headers_mut().insert(
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes */{len}")).unwrap(),
                    );
                    return r;
                }
            }
        }
    }
    if resp.status() == StatusCode::OK {
        *resp.status_mut() = opts.status;
    }
    let count = if len == 0 { 0 } else { end - start + 1 };
    resp.headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from(count));
    if method == Method::HEAD || count == 0 {
        return resp;
    }
    let Ok(mut f) = tokio::fs::File::open(&file_path).await else {
        return text(StatusCode::NOT_FOUND, "not found");
    };
    if start > 0 && f.seek(io::SeekFrom::Start(start)).await.is_err() {
        return text(StatusCode::INTERNAL_SERVER_ERROR, "read error");
    }
    let stream =
        tokio_util::io::ReaderStream::with_capacity(f.take(count), 64 * 1024).map_ok(Frame::data);
    *resp.body_mut() = StreamBody::new(stream).boxed();
    resp
}

// ------------------------------------------------------------------------------------- proxy
fn client() -> &'static Client<HttpConnector, Body> {
    static C: OnceLock<Client<HttpConnector, Body>> = OnceLock::new();
    C.get_or_init(|| {
        let mut conn = HttpConnector::new();
        conn.set_nodelay(true);
        Client::builder(TokioExecutor::new())
            .pool_idle_timeout(std::time::Duration::from_secs(30))
            .build(conn)
    })
}

const HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

fn strip_hop(h: &mut HeaderMap) {
    if let Some(c) = h
        .get(header::CONNECTION)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
    {
        for name in c.split(',') {
            if let Ok(n) = HeaderName::from_bytes(name.trim().as_bytes()) {
                h.remove(n);
            }
        }
    }
    for n in HOP {
        h.remove(*n);
    }
}

/// the request's headers for the app behind: who asked, how, and for which host
pub fn forwarded_headers<B>(req: &mut Request<B>, ctx: &Ctx, proto: &str) {
    let host = host_of(req);
    let h = req.headers_mut();
    let ip = ctx.remote.ip().to_canonical().to_string();
    let xff = match h.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        Some(prev) if ctx.remote.ip().is_loopback() => format!("{prev}, {ip}"),
        _ => ip,
    };
    h.insert("x-forwarded-for", HeaderValue::from_str(&xff).unwrap());
    h.insert("x-forwarded-proto", HeaderValue::from_str(proto).unwrap());
    h.insert(
        "x-forwarded-host",
        HeaderValue::from_str(&host).unwrap_or(HeaderValue::from_static("localhost")),
    );
    h.insert(
        header::HOST,
        HeaderValue::from_str(&host).unwrap_or(HeaderValue::from_static("localhost")),
    );
}

fn io_err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

pub fn starting_page(label: &str) -> Resp {
    let mut r = html(
        StatusCode::SERVICE_UNAVAILABLE,
        format!(
            "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width'>\
             <meta http-equiv=refresh content=3><title>{label}</title>\
             <body style='font:16px system-ui;padding:40px;text-align:center'><p>{label} sedang dinyalakan&hellip;</p>\
             <p style='color:#888'>Halaman ini memuat ulang sendiri.</p>"
        ),
    );
    set(&mut r, "retry-after", "3");
    r
}

/// sends the request to the app (starting it first when needed)
pub async fn proxy_to(svc: &Arc<Service>, req: Req, ctx: &Ctx, proto: &str) -> Resp {
    if !svc.ensure_up().await {
        let wants_html = req
            .headers()
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .map(|a| a.contains("text/html"))
            .unwrap_or(false);
        return if wants_html {
            starting_page(&svc.spec.label)
        } else {
            text(StatusCode::SERVICE_UNAVAILABLE, "starting, try again")
        };
    }
    proxy(req, ctx, svc.spec.port, proto, None).await
}

pub async fn proxy(mut req: Req, ctx: &Ctx, port: u16, proto: &str, path: Option<&str>) -> Resp {
    let upgrade = req.headers().get(header::UPGRADE).cloned();
    let pq = path.map(|p| p.to_string()).unwrap_or_else(|| {
        req.uri()
            .path_and_query()
            .map(|p| p.as_str().to_string())
            .unwrap_or_else(|| "/".into())
    });
    forwarded_headers(&mut req, ctx, proto);
    if upgrade.is_some() {
        return proxy_upgrade(req, port, &pq, upgrade.unwrap()).await;
    }
    let (mut parts, body) = req.into_parts();
    strip_hop(&mut parts.headers);
    let asked = pack::asked(&parts.method, &mut parts.headers);
    parts.version = hyper::Version::HTTP_11;
    parts.uri = match format!("http://127.0.0.1:{port}{pq}").parse() {
        Ok(u) => u,
        Err(_) => return text(StatusCode::BAD_REQUEST, "bad path"),
    };
    let out = Request::from_parts(parts, body.map_err(io_err).boxed());
    match client().request(out).await {
        Ok(resp) => {
            let (mut parts, body) = resp.into_parts();
            strip_hop(&mut parts.headers);
            // the HomeSuite desktop shows each app in a window (a frame from another port)
            parts.headers.remove(header::X_FRAME_OPTIONS);
            pack::pack(
                Response::from_parts(parts, body.map_err(io_err).boxed()),
                asked,
            )
            .await
        }
        Err(e) => {
            say!("proxy", "127.0.0.1:{port}{pq}: {e}");
            text(StatusCode::BAD_GATEWAY, "the app is not answering")
        }
    }
}

async fn proxy_upgrade(mut req: Req, port: u16, pq: &str, upgrade: HeaderValue) -> Resp {
    let client_up = hyper::upgrade::on(&mut req);
    let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await else {
        return text(StatusCode::BAD_GATEWAY, "the app is not answering");
    };
    let Ok((mut sender, conn)) =
        hyper::client::conn::http1::handshake::<_, Body>(TokioIo::new(stream)).await
    else {
        return text(StatusCode::BAD_GATEWAY, "the app is not answering");
    };
    tokio::spawn(conn.with_upgrades());
    let (mut parts, _) = req.into_parts();
    strip_hop(&mut parts.headers);
    parts
        .headers
        .insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    parts.headers.insert(header::UPGRADE, upgrade);
    parts.version = hyper::Version::HTTP_11;
    parts.uri = pq.parse().unwrap_or_else(|_| "/".parse().unwrap());
    let mut resp = match sender
        .send_request(Request::from_parts(parts, empty()))
        .await
    {
        Ok(r) => r,
        Err(_) => return text(StatusCode::BAD_GATEWAY, "the app is not answering"),
    };
    if resp.status() == StatusCode::SWITCHING_PROTOCOLS {
        let app_up = hyper::upgrade::on(&mut resp);
        tokio::spawn(async move {
            if let (Ok(a), Ok(b)) = (client_up.await, app_up.await) {
                let (mut a, mut b) = (TokioIo::new(a), TokioIo::new(b));
                let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
            }
        });
    }
    let (parts, body) = resp.into_parts();
    Response::from_parts(parts, body.map_err(io_err).boxed())
}

/// asks the app (a GET with the request's headers) and returns its answer, as Caddy's forward_auth does
pub async fn subrequest<B>(
    req: &Request<B>,
    ctx: &Ctx,
    port: u16,
    path: &str,
) -> Option<Response<Incoming>> {
    let mut b = Request::builder()
        .method(Method::GET)
        .uri(format!("http://127.0.0.1:{port}{path}"));
    for (k, v) in req.headers() {
        if !HOP.contains(&k.as_str()) && k != header::CONTENT_LENGTH && k != header::CONTENT_TYPE {
            b = b.header(k, v);
        }
    }
    let mut out = b
        .header("x-forwarded-method", req.method().as_str())
        .header(
            "x-forwarded-uri",
            req.uri()
                .path_and_query()
                .map(|p| p.as_str())
                .unwrap_or("/"),
        )
        .body(empty())
        .ok()?;
    let host = host_of(req);
    let h = out.headers_mut();
    h.insert(
        "x-forwarded-for",
        HeaderValue::from_str(&ctx.remote.ip().to_canonical().to_string()).ok()?,
    );
    h.insert(
        "x-forwarded-proto",
        HeaderValue::from_static(if ctx.https { "https" } else { "http" }),
    );
    h.insert("x-forwarded-host", HeaderValue::from_str(&host).ok()?);
    h.insert(header::HOST, HeaderValue::from_str(&host).ok()?);
    client().request(out).await.ok()
}

/// what an app on this PC answers with 200, whole; None: something else, or more than `max` bytes
pub async fn fetch(uri: &str, cookie: Option<HeaderValue>, max: usize) -> Option<Bytes> {
    let mut b = Request::builder().method(Method::GET).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    let r = client().request(b.body(empty()).ok()?).await.ok()?;
    if r.status() != StatusCode::OK {
        return None;
    }
    let body = http_body_util::Limited::new(r.into_body(), max);
    Some(body.collect().await.ok()?.to_bytes())
}

pub fn incoming_to_resp(r: Response<Incoming>) -> Resp {
    let (mut parts, body) = r.into_parts();
    strip_hop(&mut parts.headers);
    Response::from_parts(parts, body.map_err(io_err).boxed())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ask(p: &Path, headers: &[(&'static str, &str)]) -> (u16, String, String, Bytes) {
        let mut h = HeaderMap::new();
        for (k, v) in headers {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        let r = send_file(&h, &Method::GET, p, FileOpts::default()).await;
        let of = |n: &str| {
            r.headers()
                .get(n)
                .map(|v| v.to_str().unwrap().to_string())
                .unwrap_or_default()
        };
        let (status, enc, tag) = (r.status().as_u16(), of("content-encoding"), of("etag"));
        (
            status,
            enc,
            tag,
            r.into_body().collect().await.unwrap().to_bytes(),
        )
    }

    /// A download that broke off goes on in the form it was begun in, or starts anew.
    #[tokio::test]
    async fn broken_downloads_go_on() {
        let dir = std::env::temp_dir().join(format!("hs-send-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.js");
        std::fs::write(&p, b"the plain file, as it is").unwrap();
        std::fs::write(dir.join("a.js.br"), b"PACKED-copy").unwrap();
        let br = ("accept-encoding", "gzip, deflate, br");

        let (s, e, plain, b) = ask(&p, &[]).await;
        assert_eq!(
            (s, e.as_str(), &b[..]),
            (200, "", &b"the plain file, as it is"[..])
        );
        let (s, e, packed, b) = ask(&p, &[br]).await;
        assert_eq!((s, e.as_str(), &b[..]), (200, "br", &b"PACKED-copy"[..]));
        assert_ne!(plain, packed);
        for t in [&plain, &packed] {
            assert_eq!(ask(&p, &[br, ("if-none-match", t)]).await.0, 304);
        }
        assert_eq!(ask(&p, &[br, ("if-none-match", "\"other\"")]).await.0, 200);

        let range = ("range", "bytes=7-");
        let (s, e, _, b) = ask(&p, &[br, range, ("if-range", &packed)]).await;
        assert_eq!((s, e.as_str(), &b[..]), (206, "br", &b"copy"[..]));
        let (s, e, _, b) = ask(&p, &[br, range, ("if-range", &plain)]).await;
        assert_eq!(
            (s, e.as_str(), &b[..]),
            (206, "", &b"in file, as it is"[..])
        );
        // a player's own request for a piece is about the plain file
        let (s, e, _, b) = ask(&p, &[br, range]).await;
        assert_eq!(
            (s, e.as_str(), &b[..]),
            (206, "", &b"in file, as it is"[..])
        );
        // the file is another one by now: all of it
        let (s, e, _, b) = ask(&p, &[br, range, ("if-range", "\"old\"")]).await;
        assert_eq!((s, e.as_str(), &b[..]), (200, "br", &b"PACKED-copy"[..]));
        std::fs::remove_file(dir.join("a.js.br")).unwrap();
        let (s, e, _, b) = ask(&p, &[br, range, ("if-range", &packed)]).await;
        assert_eq!(
            (s, e.as_str(), &b[..]),
            (200, "", &b"the plain file, as it is"[..])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
