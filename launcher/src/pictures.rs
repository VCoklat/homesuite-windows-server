//! Light pictures for a phone that is away: a manga page of half a megabyte takes four seconds on a line of
//! 1 Mbit/s. Sent as AVIF at a quality where no difference shows, and no wider than the phone's screen, it is about a
//! third of that; the original on the PC stays as it is.
//!
//! Only for devices that come over Tailscale (HOMESUITE_LIGHT_PICTURES=auto): at home the line is faster than ffmpeg.
//! A page tells once whether its browser shows AVIF and how wide its screen is (SCRIPT, a cookie that all HomeSuite
//! apps on this address see). What was made is kept in data/pictures, the pictures looked at longest ago go first.
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, StatusCode};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;

use crate::say;
use crate::update::hex;
use crate::util::Cfg;
use crate::web::{full, text, Ctx, Handler, Req, Resp};

/// smaller pictures are sent as they are
const MIN: usize = 24 << 10;
/// larger ones too: nothing that a page shows
const MAX: usize = 40 << 20;
const COOKIE: &str = "hs-pic";
/// the page's part: the cookie is set once a tiny AVIF picture could be shown
const SCRIPT: &str = "<script>(function(){try{var t=matchMedia('(pointer:coarse)').matches,w=Math.round(Math[t?'min':'max'](screen.width,screen.height)*(devicePixelRatio||1)),i=new Image;i.onload=function(){document.cookie='hs-pic='+w+';path=/;max-age=31536000;samesite=lax'};i.src='data:image/avif;base64,AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAASAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAAACAAAAAgAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EADAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAAAabWRhdAoFGAA2QCAyCR8AAABAAACwAg=='}catch(e){}})()</script>";

/// The manga reader asks for six pages at once, and on a slow line the one to be read comes as late as the sixth. This
/// has them come one after another, in the order they were asked for (three at a time once they come fast).
const IN_TURN: &str = r#"<script>(function(){
  var P=HTMLImageElement.prototype,D=Object.getOwnPropertyDescriptor(P,'src'),S=P.setAttribute,R=P.removeAttribute;
  var waiting=[],loading=[],width=1,PAGE=/\/chapter\/\d+\/page\/\d+/,here=new Set();
  function drop(l,i){ for(var k=l.length;k--;) if(l[k].i===i) l.splice(k,1) }
  function next(){
    while(loading.length<width&&waiting.length) (function(w){
      var t=performance.now(),over=false,timer;
      function end(e){ if(over) return; over=true; clearTimeout(timer); w.i.removeEventListener('load',end); w.i.removeEventListener('error',end);
        drop(loading,w.i); if(e) width=performance.now()-t<400?3:1; if(e&&e.type==='load') here.add(w.u); next() }
      loading.push(w); w.i.addEventListener('load',end); w.i.addEventListener('error',end); timer=setTimeout(end,15000); D.set.call(w.i,w.u);
    })(waiting.shift());
  }
  // A page is loaded out of sight first, and shown from the browser's cache then.
  function put(i,u,plain){ drop(waiting,i); if(!PAGE.test(u)||here.has(String(u))) return plain(); waiting.push({i:i,u:String(u)}); next() }
  function due(i){ for(var k=0;k<waiting.length;k++) if(waiting[k].i===i) return waiting[k].u }
  Object.defineProperty(P,'src',{configurable:true,enumerable:true,get:function(){ var u=due(this); return u?new URL(u,document.baseURI).href:D.get.call(this) },set:function(u){ var i=this; put(i,u,function(){ D.set.call(i,u) }) }});
  P.setAttribute=function(n,v){ var i=this; if(String(n).toLowerCase()!=='src') return S.call(i,n,v); put(i,v,function(){ S.call(i,n,v) }) };
  P.removeAttribute=function(n){ if(String(n).toLowerCase()==='src') drop(waiting,this); return R.call(this,n) };
})()</script>"#;

#[derive(Clone, Copy, PartialEq, Debug)]
enum When {
    Away,
    Always,
}

pub struct Pictures {
    ffmpeg: PathBuf,
    dir: PathBuf,
    when: When,
    max_bytes: u64,
    /// two at a time: a phone asks for the next pages all at once
    turns: Semaphore,
    made: AtomicU32,
}

impl Pictures {
    /// None: turned off, or no ffmpeg
    pub fn new(cfg: &Cfg, ffmpeg: PathBuf, data: &Path) -> Option<Arc<Pictures>> {
        let when = match cfg.str("HOMESUITE_LIGHT_PICTURES", "auto").as_str() {
            "0" | "off" => return None,
            "1" | "on" => When::Always,
            _ => When::Away,
        };
        if !ffmpeg.exists() {
            return None;
        }
        let me = Arc::new(Pictures {
            ffmpeg,
            dir: data.join("pictures"),
            when,
            max_bytes: cfg.num("HOMESUITE_LIGHT_PICTURES_MB", 500) << 20,
            turns: Semaphore::new(2),
            made: AtomicU32::new(0),
        });
        let m = me.clone();
        std::thread::spawn(move || m.tidy());
        Some(me)
    }

    fn wanted(&self, req: &Req, ctx: &Ctx) -> bool {
        self.when == When::Always || away(ctx.remote, req.headers())
    }

    /// `inner` with light pictures. `reader`: the manga server's port; its pages come in turn, and the next ones are
    /// made while one is being read.
    pub fn light(self: &Arc<Self>, inner: Handler, reader: Option<u16>) -> Handler {
        let me = self.clone();
        Arc::new(move |mut req, ctx| {
            if req.method() != Method::GET || !me.wanted(&req, &ctx) {
                return inner(req, ctx);
            }
            let me = me.clone();
            let inner = inner.clone();
            Box::pin(async move {
                let h = req.headers();
                let dest = value(h, "sec-fetch-dest").to_string();
                if value(h, "accept").contains("text/html") || dest == "document" {
                    return page(req, ctx, inner, reader.is_some()).await;
                }
                let width = cookie(h, COOKIE)
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|w| (240..=8000).contains(w));
                // what a page shows says that it takes pictures; a download or a script's own request does not
                let shown = dest == "image" || value(h, "accept").starts_with("image/");
                let (Some(width), true) = (width, shown && !h.contains_key(header::RANGE)) else {
                    return inner(req, ctx).await;
                };
                // a cover in a list is a fraction of the screen
                let path = req.uri().path();
                let cover = path.contains("/thumbnail") || path.contains("/thumb/");
                let have = value(h, "if-none-match").to_string();
                // the manga server packs even pictures, which are packed already
                req.headers_mut().remove(header::ACCEPT_ENCODING);
                if have.contains("hs-pic-") {
                    req.headers_mut().remove(header::IF_NONE_MATCH);
                    req.headers_mut().remove(header::IF_MODIFIED_SINCE);
                }
                if let Some(port) = reader.filter(|_| !cover) {
                    me.ahead(h_of(&req), port, req.uri().to_string(), width);
                }
                me.lighter(inner(req, ctx).await, width, cover, &have).await
            })
        })
    }

    /// The three pages after this one, made in the background: the reader will ask for them in a moment.
    fn ahead(self: &Arc<Self>, cookie: Option<HeaderValue>, port: u16, uri: String, width: u32) {
        let Some((before, n, after)) = page_number(&uri) else {
            return;
        };
        for k in 1..=3 {
            let me = self.clone();
            let uri = format!("http://127.0.0.1:{port}{before}{}{after}", n + k);
            let cookie = cookie.clone();
            tokio::spawn(async move {
                let Some(raw) = crate::web::fetch(&uri, cookie, MAX).await else {
                    return;
                };
                if raw.len() >= MIN && !moving(&raw) {
                    let _ = me.make(&key(&raw, width, false), &raw, width, false).await;
                }
            });
        }
    }

    async fn lighter(&self, r: Resp, screen: u32, cover: bool, have: &str) -> Resp {
        let h = r.headers();
        let kind = value(h, "content-type").to_ascii_lowercase();
        let small = value(h, "content-length")
            .parse::<usize>()
            .is_ok_and(|n| !(MIN / if cover { 3 } else { 1 }..=MAX).contains(&n));
        if r.status() != StatusCode::OK
            || small
            || h.contains_key(header::CONTENT_ENCODING)
            || !["image/jpeg", "image/jpg", "image/png", "image/webp"]
                .iter()
                .any(|k| kind.starts_with(k))
        {
            return r;
        }
        let (mut parts, body) = r.into_parts();
        let raw = match body.collect().await {
            Ok(b) => b.to_bytes(),
            Err(_) => return text(StatusCode::BAD_GATEWAY, "the app stopped answering"),
        };
        if raw.len() < MIN / if cover { 3 } else { 1 } || moving(&raw) {
            return Resp::from_parts(parts, full(raw));
        }
        let width = if cover {
            (screen * 9 / 20).max(320)
        } else {
            screen
        };
        let key = key(&raw, width, cover);
        let tag = format!("\"hs-pic-{key}\"");
        let made = self.make(&key, &raw, width, cover).await;
        let Some(light) = made else {
            return Resp::from_parts(parts, full(raw));
        };
        let h = &mut parts.headers;
        h.remove(header::LAST_MODIFIED);
        h.remove(header::ACCEPT_RANGES);
        if let Ok(v) = HeaderValue::from_str(&tag) {
            h.insert(header::ETAG, v);
        }
        if have.contains(&tag) {
            h.remove(header::CONTENT_LENGTH);
            parts.status = StatusCode::NOT_MODIFIED;
            return Resp::from_parts(parts, crate::web::empty());
        }
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(light.len()));
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/avif"));
        Resp::from_parts(parts, full(light))
    }

    /// The light picture, kept or made now; None: the original is as good (or it could not be made in time).
    async fn make(&self, key: &str, raw: &Bytes, width: u32, cover: bool) -> Option<Bytes> {
        let dir = self.dir.join(&key[..2]);
        let file = dir.join(format!("{key}.avif"));
        if let Some(kept) = kept(&file).await {
            return kept;
        }
        let _turn = self.turns.acquire().await.ok()?;
        // it may have been made while this one waited
        if let Some(kept) = kept(&file).await {
            return kept;
        }
        let _ = tokio::fs::create_dir_all(&dir).await;
        let tmp = dir.join(format!(
            "{key}.{}.tmp",
            self.made.fetch_add(1, Ordering::Relaxed)
        ));
        let out = tokio::time::timeout(
            Duration::from_secs(12),
            convert(&self.ffmpeg, raw.clone(), &tmp, width, cover),
        )
        .await;
        let light = match out {
            Ok(true) => tokio::fs::read(&tmp).await.ok(),
            _ => None,
        };
        let light = light.filter(|l| !l.is_empty());
        // remembered as an empty file when it gains nothing
        let gains = light
            .as_ref()
            .is_some_and(|l| l.len() * 20 < raw.len() * 17);
        if light.is_some() {
            let done = if gains {
                tokio::fs::rename(&tmp, &file).await
            } else {
                tokio::fs::write(&file, b"").await
            };
            if done.is_err() {
                say!("pictures", "{} could not be kept", file.display());
            }
        }
        let _ = tokio::fs::remove_file(&tmp).await;
        if self.made.load(Ordering::Relaxed) % 200 == 199 {
            let (dir, max) = (self.dir.clone(), self.max_bytes);
            tokio::task::spawn_blocking(move || tidy(&dir, max));
        }
        light.filter(|_| gains).map(Bytes::from)
    }

    fn tidy(&self) {
        crate::util::background_thread();
        tidy(&self.dir, self.max_bytes);
    }
}

/// what a picture is kept under: by its content, so a page that was changed at its source is made anew
fn key(raw: &[u8], width: u32, cover: bool) -> String {
    format!(
        "{}-{}{width}",
        hex(&Sha256::digest(raw)[..12]),
        if cover { "c" } else { "" }
    )
}

fn h_of(req: &Req) -> Option<HeaderValue> {
    req.headers().get(header::COOKIE).cloned()
}

/// "/api/v1/manga/1/chapter/2/page/3?x" -> what is before the page's number, the number, and what follows
fn page_number(uri: &str) -> Option<(&str, u32, &str)> {
    let at = uri.find("/page/")? + 6;
    let end = uri[at..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(uri.len(), |i| at + i);
    Some((&uri[..at], uri[at..end].parse().ok()?, &uri[end..]))
}

/// Some(None): it was tried, and the original is as good
async fn kept(file: &Path) -> Option<Option<Bytes>> {
    let b = tokio::fs::read(file).await.ok()?;
    // looked at now: the file's time is what `tidy` goes by
    let f = file.to_path_buf();
    tokio::task::spawn_blocking(move || {
        if let Ok(f) = std::fs::File::options().write(true).open(f) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
    });
    Some((!b.is_empty()).then(|| Bytes::from(b)))
}

async fn convert(ffmpeg: &Path, raw: Bytes, out: &Path, width: u32, cover: bool) -> bool {
    // only pictures much wider than the screen are made smaller: a little less would blur the dots of printed tones
    let wide = width * if cover { 10 } else { 13 } / 10;
    let scale = format!(
        "scale=w='if(gt(iw,{wide}),{width},iw)':h=-1:flags=lanczos+accurate_rnd+full_chroma_int:out_range=full:out_color_matrix=bt601,format=yuv420p"
    );
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.args(["-v", "error", "-y", "-i", "pipe:0", "-frames:v", "1", "-vf"])
        .arg(&scale)
        .args([
            "-map_metadata",
            "-1",
            "-color_range",
            "pc",
            "-colorspace",
            "smpte170m",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "iec61966-2-1",
            "-c:v",
            "libaom-av1",
            "-usage",
            "allintra",
            "-still-picture",
            "1",
            "-cpu-used",
            "6",
            "-crf",
            if cover { "32" } else { "28" },
            "-b:v",
            "0",
            "-row-mt",
            "1",
            "-tiles",
            "2x2",
            "-threads",
            "4",
            "-f",
            "avif",
        ])
        .arg(out)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000 | 0x0000_4000); // no window, below normal priority
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        // ffmpeg may stop reading when it has the picture
        let _ = stdin.write_all(&raw).await;
        let _ = stdin.shutdown().await;
    }
    child.wait().await.is_ok_and(|s| s.success())
}

/// the oldest go when there is too much, down to four fifths
fn tidy(dir: &Path, max: u64) {
    let mut all = vec![];
    let mut sum = 0u64;
    for d in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let Ok(m) = f.metadata() else { continue };
            // an empty one takes a block of the disk too
            sum += m.len().max(4096);
            all.push((m.modified().ok(), m.len().max(4096), f.path()));
        }
    }
    if sum <= max {
        return;
    }
    all.sort();
    for (_, n, p) in all {
        if sum <= max / 5 * 4 {
            break;
        }
        if std::fs::remove_file(p).is_ok() {
            sum -= n;
        }
    }
}

fn value<'a>(h: &'a HeaderMap, name: &str) -> &'a str {
    h.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn cookie<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|p| p.trim().strip_prefix(name)?.strip_prefix('='))
}

/// The device is somewhere else: its address is one of Tailscale's, or `tailscale serve` on this PC brought it.
pub fn away(remote: SocketAddr, h: &HeaderMap) -> bool {
    let tailscale = |ip: IpAddr| match ip.to_canonical() {
        IpAddr::V4(a) => a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]),
        IpAddr::V6(a) => a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    };
    tailscale(remote.ip())
        || remote.ip().to_canonical().is_loopback()
            && value(h, "x-forwarded-for")
                .split(',')
                .filter_map(|a| a.trim().parse().ok())
                .any(tailscale)
}

/// more than one picture in a file (WebP): stays as it is
fn moving(raw: &[u8]) -> bool {
    raw.len() > 40 && &raw[..4] == b"RIFF" && &raw[8..16] == b"WEBPVP8X" && raw[20] & 2 != 0
}

/// marks the ETag of a page that went out with the script: without it, the page is sent anew
const MARK: &str = "+pic\"";

/// A page: asked for as plain text, to put the script in, and packed afterwards.
async fn page(mut req: Req, ctx: Ctx, inner: Handler, reader: bool) -> Resp {
    let had = req.headers().get(header::IF_NONE_MATCH).cloned();
    let method = req.method().clone();
    let h = req.headers_mut();
    let asked = crate::pack::asked(&method, h);
    let have = value(h, "if-none-match").to_string();
    h.remove(header::ACCEPT_ENCODING);
    h.remove(header::IF_MODIFIED_SINCE);
    h.remove(header::IF_NONE_MATCH);
    if have.contains(MARK) {
        if let Ok(v) = HeaderValue::from_str(&have.replace(MARK, "\"")) {
            h.insert(header::IF_NONE_MATCH, v);
        }
    }
    let mut r = inner(req, ctx).await;
    if r.status() == StatusCode::NOT_MODIFIED {
        if let Some(v) = had {
            r.headers_mut().insert(header::ETAG, v);
        }
        return r;
    }
    crate::pack::pack(with_script(r, reader).await, asked).await
}

async fn with_script(r: Resp, reader: bool) -> Resp {
    let h = r.headers();
    if r.status() != StatusCode::OK
        || !value(h, "content-type").starts_with("text/html")
        || h.contains_key(header::CONTENT_ENCODING)
        || value(h, "content-security-policy").contains("script-src")
    {
        return r;
    }
    let (mut parts, body) = r.into_parts();
    let Ok(b) = body.collect().await else {
        return text(StatusCode::BAD_GATEWAY, "the app stopped answering");
    };
    let b = b.to_bytes();
    let at = b
        .windows(6)
        .position(|w| w.eq_ignore_ascii_case(b"<head>"))
        .map(|i| i + 6);
    let Some(at) = at else {
        return Resp::from_parts(parts, full(b));
    };
    let mut out = Vec::with_capacity(b.len() + SCRIPT.len());
    out.extend_from_slice(&b[..at]);
    out.extend_from_slice(SCRIPT.as_bytes());
    if reader {
        out.extend_from_slice(IN_TURN.as_bytes());
    }
    out.extend_from_slice(&b[at..]);
    let h = &mut parts.headers;
    let tag = value(h, "etag")
        .strip_suffix('"')
        .map(|t| format!("{t}{MARK}"));
    h.remove(header::ETAG);
    if let Some(v) = tag.and_then(|t| HeaderValue::from_str(&t).ok()) {
        h.insert(header::ETAG, v);
    }
    h.remove(header::LAST_MODIFIED);
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(out.len()));
    // kept, but asked about each time
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Resp::from_parts(parts, full(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_away() {
        let h = HeaderMap::new();
        let at = |s: &str| away(SocketAddr::new(s.parse().unwrap(), 5), &h);
        assert!(at("100.64.0.1") && at("100.101.2.3") && at("100.127.255.254"));
        assert!(at("::ffff:100.101.2.3") && at("fd7a:115c:a1e0::5"));
        assert!(!at("100.63.0.1") && !at("100.128.0.1") && !at("192.168.1.7") && !at("127.0.0.1"));
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", HeaderValue::from_static("100.90.1.2"));
        assert!(away("127.0.0.1:5".parse().unwrap(), &h));
        // only this PC's own tailscale is believed
        assert!(!away("192.168.1.7:5".parse().unwrap(), &h));
    }

    #[test]
    fn the_cookie() {
        let mut h = HeaderMap::new();
        h.append(header::COOKIE, HeaderValue::from_static("a=1; hs-pic=1080"));
        assert_eq!(cookie(&h, "hs-pic"), Some("1080"));
        assert_eq!(cookie(&h, "pic"), None);
    }

    #[test]
    fn pages_ahead() {
        assert_eq!(
            page_number("/api/v1/manga/1/chapter/12/page/9?sourceId=0"),
            Some(("/api/v1/manga/1/chapter/12/page/", 9, "?sourceId=0"))
        );
        assert_eq!(page_number("/a/page/7"), Some(("/a/page/", 7, "")));
        assert_eq!(page_number("/api/v1/manga/1/thumbnail"), None);
        assert_eq!(page_number("/a/page/x"), None);
    }

    #[test]
    fn the_oldest_go() {
        let dir = std::env::temp_dir().join(format!("hs-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ab")).unwrap();
        for i in 0..10u64 {
            let f = dir.join("ab").join(i.to_string());
            std::fs::write(&f, vec![0u8; 10_000]).unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + i);
            std::fs::File::options()
                .write(true)
                .open(&f)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        tidy(&dir, 200_000);
        assert_eq!(std::fs::read_dir(dir.join("ab")).unwrap().count(), 10);
        tidy(&dir, 50_000);
        assert!(
            !dir.join("ab/5").exists() && dir.join("ab/6").exists() && dir.join("ab/9").exists()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// needs ffmpeg on PATH; does nothing without it
    #[tokio::test]
    async fn makes_them_lighter() {
        let Ok(out) = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=1600x2300,noise=alls=12",
            ])
            .args(["-frames:v", "1", "-q:v", "2", "-f", "mjpeg", "-"])
            .output()
        else {
            return;
        };
        let raw = Bytes::from(out.stdout);
        if raw.is_empty() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("hs-light-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Pictures {
            ffmpeg: "ffmpeg".into(),
            dir: dir.clone(),
            when: When::Always,
            max_bytes: 1 << 30,
            turns: Semaphore::new(2),
            made: AtomicU32::new(0),
        };
        let a = p.make("abc-1080", &raw, 1080, false).await.expect("made");
        assert!(a.len() * 2 < raw.len(), "{} {}", a.len(), raw.len());
        assert_eq!(&a[4..12], b"ftypavif");
        // kept
        assert_eq!(p.make("abc-1080", &raw, 1080, false).await, Some(a.clone()));
        // made again from what is small already: the original stays, and that is remembered
        assert_eq!(p.make("abd-1080", &a, 1080, false).await, None);
        assert!(dir.join("ab/abd-1080.avif").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
