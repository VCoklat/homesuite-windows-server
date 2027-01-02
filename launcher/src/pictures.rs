//! Light pictures for a phone that is away: a manga page of half a megabyte takes four seconds on a line of
//! 1 Mbit/s. Sent as AVIF at a quality where no difference shows, and no wider than the phone's screen, it is about a
//! third of that; the original on the PC stays as it is.
//!
//! Only for devices that are away (HOMESUITE_LIGHT_PICTURES=auto, see line.rs): at home the line is faster than ffmpeg.
//! A page tells once whether its browser shows AVIF and how wide its screen is (SCRIPT, a cookie that all HomeSuite
//! apps on this address see). What was made is kept in data/pictures, the pictures looked at longest ago go first.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
/// a page made ahead is not looked at again for so long
const AHEAD: Duration = Duration::from_secs(600);
const COOKIE: &str = "hs-pic";
/// the page's part: the cookie is set once a tiny AVIF picture could be shown; an older browser (Chromium before 85, as on
/// an Android 5 whose WebView was never renewed) gets WebP, for which a "w" stands behind the width
const SCRIPT: &str = "<script>(function(){try{var t=matchMedia('(pointer:coarse)').matches,w=Math.round(Math[t?'min':'max'](screen.width,screen.height)*(devicePixelRatio||1)),i=new Image;i.onload=function(){document.cookie='hs-pic='+w+';path=/;max-age=31536000;samesite=lax'};i.onerror=function(){var o=new Image;o.onload=function(){document.cookie='hs-pic='+w+'w;path=/;max-age=2592000;samesite=lax'};o.src='data:image/webp;base64,UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA'};i.src='data:image/avif;base64,AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAASAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAAACAAAAAgAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EADAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAAAabWRhdAoFGAA2QCAyCR8AAABAAACwAg=='}catch(e){}})()</script>";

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
    /// the manga pages that were made ahead lately (address, width): each is the next one of three others
    ahead: Mutex<HashMap<(String, Screen), Instant>>,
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
            ahead: Default::default(),
        });
        let m = me.clone();
        std::thread::spawn(move || m.tidy());
        Some(me)
    }

    fn wanted(&self, req: &Req, ctx: &Ctx) -> bool {
        self.when == When::Always || crate::line::away(ctx.remote, req.headers())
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
                let width = cookie(h, COOKIE).and_then(screen_of);
                // what a page shows says that it takes pictures; a download or a script's own request does not
                let shown = dest == "image" || value(h, "accept").starts_with("image/");
                let (Some(width), true) = (width, shown && !h.contains_key(header::RANGE)) else {
                    return inner(req, ctx).await;
                };
                // a cover in a list is a fraction of the screen
                let path = req.uri().path();
                let what = if path.contains("/thumbnail") || path.contains("/thumb/") {
                    What::Cover
                } else if reader.is_some() {
                    What::Page
                } else {
                    What::Photo
                };
                let have = value(h, "if-none-match").to_string();
                // the manga server packs even pictures, which are packed already
                req.headers_mut().remove(header::ACCEPT_ENCODING);
                if have.contains("hs-pic-") {
                    req.headers_mut().remove(header::IF_NONE_MATCH);
                    req.headers_mut().remove(header::IF_MODIFIED_SINCE);
                }
                if let Some(port) = reader.filter(|_| what == What::Page) {
                    me.ahead(h_of(&req), port, req.uri().to_string(), width);
                }
                me.lighter(inner(req, ctx).await, width, what, &have).await
            })
        })
    }

    /// The three pages after this one, made in the background: the reader will ask for them in a moment.
    fn ahead(self: &Arc<Self>, cookie: Option<HeaderValue>, port: u16, uri: String, width: Screen) {
        let Some((before, n, after)) = page_number(&uri) else {
            return;
        };
        for k in 1..=3 {
            let me = self.clone();
            let uri = format!("http://127.0.0.1:{port}{before}{}{after}", n + k);
            {
                let mut l = self.ahead.lock().unwrap();
                if l.len() > 200 {
                    l.retain(|_, t| t.elapsed() < AHEAD);
                }
                let at = (uri.clone(), width);
                if l.get(&at).is_some_and(|t| t.elapsed() < AHEAD) {
                    continue;
                }
                l.insert(at, Instant::now());
            }
            let cookie = cookie.clone();
            tokio::spawn(async move {
                let Some(raw) = crate::web::fetch(&uri, cookie, MAX).await else {
                    // not there yet, or not for this one: asked again the next time
                    me.ahead.lock().unwrap().remove(&(uri, width));
                    return;
                };
                if raw.len() >= MIN {
                    let _ = me
                        .make(&key(&raw, width, What::Page), &raw, width, What::Page)
                        .await;
                }
            });
        }
    }

    async fn lighter(&self, r: Resp, screen: Screen, what: What, have: &str) -> Resp {
        let min = if what == What::Cover { MIN / 3 } else { MIN };
        let h = r.headers();
        let kind = value(h, "content-type").to_ascii_lowercase();
        let small = value(h, "content-length")
            .parse::<usize>()
            .is_ok_and(|n| !(min..=MAX).contains(&n));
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
        if raw.len() < min {
            return Resp::from_parts(parts, full(raw));
        }
        let key = key(&raw, screen, what);
        let tag = format!("\"hs-pic-{key}\"");
        // (one that the browser has already is not read from the disk, or made, once more)
        let has = have.contains(&tag);
        let made = match has {
            true => Some(Bytes::new()),
            false => self.make(&key, &raw, screen, what).await,
        };
        let Some(light) = made else {
            return Resp::from_parts(parts, full(raw));
        };
        let h = &mut parts.headers;
        // a page of a chapter stays as it is: going back to it asks nothing for a week
        if what == What::Page && !h.contains_key(header::CACHE_CONTROL) {
            h.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=604800"),
            );
            h.append(header::VARY, HeaderValue::from_static("cookie"));
        }
        h.remove(header::LAST_MODIFIED);
        h.remove(header::ACCEPT_RANGES);
        if let Ok(v) = HeaderValue::from_str(&tag) {
            h.insert(header::ETAG, v);
        }
        if has {
            h.remove(header::CONTENT_LENGTH);
            parts.status = StatusCode::NOT_MODIFIED;
            return Resp::from_parts(parts, crate::web::empty());
        }
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(light.len()));
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(if screen.old {
                "image/webp"
            } else {
                "image/avif"
            }),
        );
        Resp::from_parts(parts, full(light))
    }

    /// The light picture, kept or made now; None: the original is as good (or it could not be made in time).
    async fn make(&self, key: &str, raw: &Bytes, screen: Screen, what: What) -> Option<Bytes> {
        let (turn, colours) = plain(raw)?;
        // WebP has no name for them
        if colours == Colours::Wide && screen.old {
            return None;
        }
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
            convert(
                &self.ffmpeg,
                raw.clone(),
                &tmp,
                what.width(screen.width),
                what,
                (turn, colours),
                screen.old,
            ),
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
fn key(raw: &[u8], screen: Screen, what: What) -> String {
    format!(
        "{}-{}{}{}",
        hex(&Sha256::digest(raw)[..12]),
        what.mark(),
        what.width(screen.width).0,
        if screen.old { "w" } else { "" }
    )
}

/// how wide a device's screen is, and whether its browser is one from before AVIF
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Screen {
    width: u32,
    old: bool,
}

/// "1080", or "1080w"
fn screen_of(cookie: &str) -> Option<Screen> {
    let n = cookie.strip_suffix('w');
    let width = n.unwrap_or(cookie).parse().ok()?;
    (240..=8000).contains(&width).then_some(Screen {
        width,
        old: n.is_some(),
    })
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
        // once an hour is enough for that, and spares the disk
        let at = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
        if at.is_some_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 3600)) {
            return;
        }
        if let Ok(f) = std::fs::File::options().write(true).open(f) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
    });
    Some((!b.is_empty()).then(|| Bytes::from(b)))
}

async fn convert(
    ffmpeg: &Path,
    raw: Bytes,
    out: &Path,
    (width, from): (u32, u32),
    what: What,
    (turn, colours): (u8, Colours),
    old: bool,
) -> bool {
    let upright = match turn {
        2 => "hflip,",
        3 => "hflip,vflip,",
        4 => "vflip,",
        5 => "transpose=0,",
        6 => "transpose=1,",
        7 => "transpose=3,",
        8 => "transpose=2,",
        _ => "",
    };
    let scale = format!(
        "{upright}scale=w='if(gt(iw,{from}),{width},iw)':h=-1:flags=lanczos+accurate_rnd+full_chroma_int:out_range={}:out_color_matrix=bt601,format=yuv420p",
        if old { "limited" } else { "full" }
    );
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.args(["-v", "error", "-y", "-noautorotate", "-i", "pipe:0"])
        .args(["-frames:v", "1", "-vf"])
        .arg(&scale)
        .args(["-map_metadata", "-1"]);
    if old {
        let q = if what == What::Cover { "60" } else { "70" };
        cmd.args(["-c:v", "libwebp", "-quality", q]).args([
            "-compression_level",
            "4",
            "-f",
            "webp",
        ]);
    } else {
        cmd.args([
            "-color_range",
            "pc",
            "-colorspace",
            "smpte170m",
            "-color_primaries",
            match colours {
                Colours::Usual => "bt709",
                Colours::Wide => "smpte432",
            },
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
            if what == What::Cover { "32" } else { "28" },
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
        ]);
    }
    cmd.arg(out)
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

/// Which colours the numbers of a picture stand for
#[derive(Clone, Copy, PartialEq, Debug)]
enum Colours {
    /// as on most screens
    Usual,
    /// Display P3, as most phones take their photos: the same numbers, told by a name that AVIF has too
    Wide,
}

/// a colour profile's name, in letters of one byte or of two
fn named(profile: &[u8], name: &str) -> bool {
    let two: Vec<u8> = name.bytes().flat_map(|b| [0, b]).collect();
    [name.as_bytes(), &two[..]]
        .iter()
        .any(|n| profile.windows(n.len()).any(|w| w == *n))
}

/// What a picture has besides its dots: None when a light copy would lose it (movement, transparency, colours that are
/// not known here, ink colours), so it stays as it is; else how it has to be turned (EXIF: 1 is upright), and its colours.
fn plain(raw: &[u8]) -> Option<(u8, Colours)> {
    use Colours::{Usual, Wide};
    let has = |part: &[u8], what: &[u8]| part.windows(what.len()).any(|w| w == what);
    if raw.starts_with(b"RIFF") && raw.len() > 40 && &raw[8..12] == b"WEBP" {
        let clear = match &raw[12..16] {
            b"VP8X" => raw[20] & 0b0011_0010 != 0, // a colour profile, transparency, movement
            b"VP8L" => raw[24] & 0x10 != 0,
            _ => false,
        };
        return (!clear).then_some((1, Usual));
    }
    if raw.starts_with(b"\x89PNG") && raw.len() > 40 {
        // what is told before the first dots
        let head = &raw[..raw.len().min(1 << 16)];
        let head = &head[..head
            .windows(4)
            .position(|w| w == b"IDAT")
            .unwrap_or(head.len())];
        let clear = raw[25] & 4 != 0
            || [&b"tRNS"[..], b"iCCP", b"acTL"]
                .iter()
                .any(|c| has(head, c));
        return (!clear).then_some((1, Usual));
    }
    if !raw.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let (mut at, mut turn, mut colours) = (2, 1, Usual);
    while at + 4 <= raw.len() && raw[at] == 0xff {
        let kind = raw[at + 1];
        let len = usize::from(raw[at + 2]) << 8 | usize::from(raw[at + 3]);
        let part = raw.get(at + 4..at + 2 + len.max(2))?;
        match kind {
            0xc0..=0xc2 => return (part.get(5)? < &4).then_some((turn, colours)),
            0xe1 if part.starts_with(b"Exif\0\0") => turn = turned(&part[6..]).unwrap_or(1),
            0xe2 if part.starts_with(b"ICC_PROFILE\0") => {
                // P3 first: Samsung's name for it has "sRGB" in it as well
                if named(part, "Display P3") || named(part, "DCI-P3 D65 Gamut with sRGB Transfer") {
                    colours = Wide;
                } else if !named(part, "sRGB") {
                    return None;
                }
            }
            0xda => return None,
            _ => {}
        }
        at += 2 + len;
    }
    None
}

/// the orientation in a photo's EXIF data
fn turned(t: &[u8]) -> Option<u8> {
    let big = t.starts_with(b"MM");
    let n16 = |at: usize| {
        let b = t.get(at..at + 2)?;
        Some(if big {
            u16::from_be_bytes([b[0], b[1]])
        } else {
            u16::from_le_bytes([b[0], b[1]])
        })
    };
    let (hi, lo) = (n16(if big { 4 } else { 6 })?, n16(if big { 6 } else { 4 })?);
    let ifd = usize::from(hi) << 16 | usize::from(lo);
    (0..usize::from(n16(ifd)?))
        .find_map(|i| {
            let e = ifd + 2 + i * 12;
            (n16(e)? == 0x0112).then(|| n16(e + 8)).flatten()
        })
        .filter(|v| (1..=8).contains(v))
        .map(|v| v as u8)
}

/// what a picture is on the page, which says how large it has to be
#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    /// in a list: a fraction of the screen
    Cover,
    /// a page of the reader: as wide as the screen
    Page,
    /// a photo, which may be looked at closely: up to twice as wide as the screen
    Photo,
}

impl What {
    /// (the width it gets, the width from which on it is made smaller): a little smaller only would blur the dots of
    /// printed tones
    fn width(self, screen: u32) -> (u32, u32) {
        match self {
            What::Cover => {
                let w = (screen * 9 / 20).max(320);
                (w, w)
            }
            What::Page => (screen, screen * 13 / 10),
            What::Photo => (screen * 2, screen * 2),
        }
    }
    fn mark(self) -> &'static str {
        match self {
            What::Cover => "c",
            What::Page => "",
            What::Photo => "p",
        }
    }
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
    fn the_cookie() {
        let mut h = HeaderMap::new();
        h.append(header::COOKIE, HeaderValue::from_static("a=1; hs-pic=1080"));
        assert_eq!(cookie(&h, "hs-pic"), Some("1080"));
        assert_eq!(cookie(&h, "pic"), None);
    }

    #[test]
    fn the_screen() {
        let s = |c| screen_of(c).map(|s| (s.width, s.old));
        assert_eq!(s("1080"), Some((1080, false)));
        assert_eq!(s("720w"), Some((720, true)));
        assert_eq!(
            (s("w"), s("99"), s("9000w"), s("x")),
            (None, None, None, None)
        );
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

    /// a picture from ffmpeg; None without one on PATH
    fn picture(source: &str, more: &[&str]) -> Option<Bytes> {
        let out = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", source, "-frames:v", "1"])
            .args(more)
            .arg("-")
            .output()
            .ok()?;
        (!out.stdout.is_empty()).then(|| Bytes::from(out.stdout))
    }

    fn with_exif(jpeg: &[u8], turn: u8) -> Bytes {
        let mut out = jpeg[..2].to_vec();
        let mut part = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        part.extend([turn, 0, 0, 0, 0, 0, 0, 0]);
        out.extend([0xff, 0xe1]);
        out.extend((part.len() as u16 + 2).to_be_bytes());
        out.extend(part);
        out.extend(&jpeg[2..]);
        out.into()
    }

    #[test]
    fn what_would_be_lost() {
        let src = "testsrc2=s=300x200";
        let Some(jpeg) = picture(src, &["-f", "mjpeg"]) else {
            return;
        };
        let usual = |turn| Some((turn, Colours::Usual));
        assert_eq!(plain(&jpeg), usual(1));
        for t in 1..=8 {
            assert_eq!(plain(&with_exif(&jpeg, t)), usual(t));
        }
        assert_eq!(plain(&with_exif(&jpeg, 9)), usual(1));
        // a wide colour space (a photo of an iPhone), and the usual one
        let profile = |name: &[u8]| {
            let mut out = jpeg[..2].to_vec();
            let part = [&b"ICC_PROFILE\0\x01\x01"[..], name].concat();
            out.extend([0xff, 0xe2]);
            out.extend((part.len() as u16 + 2).to_be_bytes());
            out.extend(part);
            out.extend(&jpeg[2..]);
            out
        };
        let wide = Some((1, Colours::Wide));
        assert_eq!(plain(&profile(b"Display P3")), wide);
        assert_eq!(plain(&profile(b"\0D\0i\0s\0p\0l\0a\0y\0 \0P\x003")), wide);
        assert_eq!(
            plain(&profile(b"DCI-P3 D65 Gamut with sRGB Transfer")),
            wide
        );
        assert_eq!(plain(&profile(b"Adobe RGB (1998)")), None);
        assert_eq!(plain(&profile(b"sRGB IEC61966-2.1")), usual(1));
        let png = |f| picture(src, &["-pix_fmt", f, "-c:v", "png", "-f", "image2pipe"]).unwrap();
        assert_eq!(plain(&png("rgb24")), usual(1));
        assert_eq!(plain(&png("gray")), usual(1));
        assert_eq!(plain(&png("rgba")), None);
        if let Some(w) = picture(
            src,
            &["-pix_fmt", "yuv420p", "-c:v", "libwebp", "-f", "image2pipe"],
        ) {
            assert_eq!(plain(&w), usual(1));
            let clear = [
                "-pix_fmt",
                "yuva420p",
                "-c:v",
                "libwebp",
                "-f",
                "image2pipe",
            ];
            let seen = picture("color=red@0.5:s=300x200,format=yuva420p", &clear).unwrap();
            assert_eq!(plain(&seen), None);
        }
        assert_eq!(plain(b""), None);
        assert_eq!(plain(b"GIF89a and so on, which moves"), None);
        assert_eq!(plain(&jpeg[..20]), None);
    }

    /// needs an ffmpeg that writes AVIF on PATH; does nothing without it
    #[tokio::test]
    async fn makes_them_lighter() {
        let all = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .output();
        if !all.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("libaom-av1")) {
            // on the server that builds a release it has to
            assert!(
                std::env::var("HS_AVIF").is_err(),
                "this ffmpeg writes no AVIF"
            );
            return;
        }
        const NEW: Screen = Screen {
            width: 1080,
            old: false,
        };
        let Some(raw) = picture(
            "testsrc2=s=1600x2300,noise=alls=12",
            &["-q:v", "2", "-f", "mjpeg"],
        ) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("hs-light-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Pictures {
            ffmpeg: "ffmpeg".into(),
            dir: dir.clone(),
            when: When::Always,
            max_bytes: 1 << 30,
            turns: Semaphore::new(2),
            made: AtomicU32::new(0),
            ahead: Default::default(),
        };
        // (width, height) in an AVIF file: its "ispe" box
        let size = |b: &[u8]| {
            let at = b.windows(4).position(|w| w == b"ispe").unwrap() + 8;
            let n = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
            (n(at), n(at + 4))
        };
        let a = p.make("abc", &raw, NEW, What::Page).await.expect("made");
        assert!(a.len() * 2 < raw.len(), "{} {}", a.len(), raw.len());
        assert_eq!(&a[4..12], b"ftypavif");
        assert_eq!(size(&a), (1080, 1553));
        // kept
        assert_eq!(p.make("abc", &raw, NEW, What::Page).await, Some(a.clone()));
        // a browser from before AVIF
        let was = Screen {
            width: 1080,
            old: true,
        };
        let w = p.make("abw", &raw, was, What::Page).await.expect("made");
        assert!(w.len() * 2 < raw.len(), "{} {}", w.len(), raw.len());
        assert_eq!((&w[..4], &w[8..12]), (&b"RIFF"[..], &b"WEBP"[..]));
        // a photo keeps what is needed to look closely, and is upright
        let photo = p
            .make("abp", &with_exif(&raw, 6), NEW, What::Photo)
            .await
            .expect("made");
        assert_eq!(size(&photo), (2160, 1503));
        let cover = p.make("abq", &raw, NEW, What::Cover).await.expect("made");
        assert_eq!(size(&cover), (486, 699));
        // what gains nothing stays, and that is remembered
        let poor = picture(
            "testsrc2=s=1000x1000,noise=alls=80",
            &["-q:v", "31", "-f", "mjpeg"],
        )
        .unwrap();
        assert_eq!(p.make("abd", &poor, NEW, What::Page).await, None);
        assert_eq!(std::fs::metadata(dir.join("ab/abd.avif")).unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
