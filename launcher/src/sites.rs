//! What each address answers: the start page, the web apps (files), and the apps behind them.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use http_body_util::BodyExt;
use hyper::header::{self, HeaderValue};
use hyper::{Method, Response, StatusCode};
use sha2::{Digest, Sha256};

use crate::calls;
use crate::proc::Service;
use crate::update::hex;
use crate::web::*;

fn common(r: &mut Resp) {
    set(r, "x-content-type-options", "nosniff");
    set(r, "referrer-policy", "same-origin");
}

fn h<F, Fut>(f: F) -> Handler
where
    F: Fn(Req, Ctx) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Resp> + Send + 'static,
{
    Arc::new(move |req, ctx| Box::pin(f(req, ctx)))
}

/// The HomeSuite app (the start page over https) hands files to Office, PDF and the player through
/// /hs-receive on their own address: a hidden frame that keeps them in that app's storage, then the
/// app opens them.
pub fn with_receive(inner: Handler) -> Handler {
    Arc::new(move |req, ctx| {
        if req.uri().path() == "/hs-receive" {
            Box::pin(async {
                let mut r = html(
                    StatusCode::OK,
                    include_str!("../../web/portal/receive.html"),
                );
                set(&mut r, "cache-control", "no-cache");
                common(&mut r);
                r
            })
        } else {
            inner(req, ctx)
        }
    })
}

/// The player's link to YouTube: /hs-tube.json says TubeHaus' port and whether the internet is
/// there (checked at most once a minute), so the player shows YouTube when online and is a plain
/// player offline
pub fn with_tube(inner: Handler, port: u16) -> Handler {
    use std::sync::atomic::{AtomicU64, Ordering};
    // last check (seconds since start) << 1 | online
    let seen = Arc::new(AtomicU64::new(0));
    let start = std::time::Instant::now();
    Arc::new(move |req, ctx| {
        if req.uri().path() != "/hs-tube.json" {
            return inner(req, ctx);
        }
        let seen = seen.clone();
        Box::pin(async move {
            let now = start.elapsed().as_secs() + 61;
            let last = seen.load(Ordering::Relaxed);
            let online = if last != 0 && now - (last >> 1) < 60 {
                last & 1 == 1
            } else {
                let ok = port != 0
                    && matches!(
                        tokio::time::timeout(
                            std::time::Duration::from_secs(3),
                            tokio::net::TcpStream::connect("www.youtube.com:443")
                        )
                        .await,
                        Ok(Ok(_))
                    );
                seen.store(now << 1 | ok as u64, Ordering::Relaxed);
                ok
            };
            let mut r = json(format!("{{\"port\":{port},\"online\":{online}}}"));
            set(&mut r, "cache-control", "no-store");
            r
        })
    })
}

/// for files whose address changes with their content
const FOREVER: &str = "max-age=31536000, immutable";

/// main-Bd3_xK9a.js: named by its content, as the tools that build web pages do
fn named_by_content(path: &str) -> bool {
    let Some((stem, ext)) = path.rsplit('/').next().and_then(|f| f.rsplit_once('.')) else {
        return false;
    };
    let hash = stem.len().checked_sub(8).and_then(|i| stem.get(i..));
    matches!(
        ext,
        "js" | "css" | "woff2" | "woff" | "svg" | "png" | "webp"
    ) && stem.len() > 9
        && stem.as_bytes()[stem.len() - 9] == b'-'
        && hash.is_some_and(|h| {
            h.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}

fn accepts_html(req: &Req) -> bool {
    req.headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|a| a.contains("text/html"))
        .unwrap_or(false)
}

async fn file(req: &Req, p: &Path) -> Resp {
    send_file(req.headers(), req.method(), p, FileOpts::default()).await
}

// ------------------------------------------------------------------------------------- portal
pub struct Portal {
    pub dir: PathBuf,
    pub ca: PathBuf,
    pub ports_json: String,
    pub backup: Arc<crate::backup::Backup>,
    pub services: Vec<Arc<Service>>,
}

pub fn portal(p: Portal) -> Handler {
    let p = Arc::new(p);
    h(move |req, ctx| {
        let p = p.clone();
        async move {
            let path = req.uri().path().to_string();
            let mut r = match path.as_str() {
                "/homesuite-ca.crt" => {
                    let mut r = send_file(
                        req.headers(),
                        req.method(),
                        &p.ca,
                        FileOpts {
                            content_type: Some("application/x-x509-ca-cert"),
                            gzip: false,
                            ..Default::default()
                        },
                    )
                    .await;
                    set(
                        &mut r,
                        "content-disposition",
                        "attachment; filename=homesuite-ca.crt",
                    );
                    r
                }
                "/ports.json" => json(p.ports_json.clone()),
                "/status.json" => json(status_json(&p)),
                "/backup" if req.method() == Method::POST => {
                    // only from this PC, and not by a page of another site in its browser: a backup stops the apps for a moment
                    if !from_this_pc(&ctx, req.headers()) || !same_origin(&req) {
                        text(
                            StatusCode::FORBIDDEN,
                            "Backup hanya bisa dimulai dari PC server ini.",
                        )
                    } else {
                        let b = p.backup.clone();
                        let moving = req.uri().query() == Some("pindah");
                        let started = b.start(p.services.clone(), moving);
                        json(serde_json::json!({ "started": started }).to_string())
                    }
                }
                _ => {
                    let target = resolve(&p.dir, &path).map(|f| {
                        if is_dir(&f) {
                            f.join("index.html")
                        } else {
                            f
                        }
                    });
                    match target {
                        Some(f) if is_file(&f) => {
                            let mut r = file(&req, &f).await;
                            set(&mut r, "cache-control", "no-cache");
                            r
                        }
                        _ => text(StatusCode::NOT_FOUND, "not found"),
                    }
                }
            };
            common(&mut r);
            r
        }
    })
}

/// Someone sits at this PC: its own browser, at an address of its own. What `tailscale serve` passes on comes from this PC
/// too, but names the device that asked, and the name that it was asked at.
fn from_this_pc(ctx: &crate::web::Ctx, h: &hyper::HeaderMap) -> bool {
    let host = h
        .get("host")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let name = host.rsplit_once(':').map_or(host.as_str(), |x| {
        if x.1.bytes().all(|b| b.is_ascii_digit()) {
            x.0
        } else {
            host.as_str()
        }
    });
    ctx.remote.ip().to_canonical().is_loopback()
        && !h.contains_key("x-forwarded-for")
        && !h.keys().any(|k| k.as_str().starts_with("tailscale-"))
        && ["localhost", "127.0.0.1", "[::1]"].contains(&name)
}

fn status_json(p: &Portal) -> String {
    let apps: Vec<serde_json::Value> = p
        .services
        .iter()
        .map(|s| serde_json::json!({ "name": s.spec.name, "label": s.spec.label, "state": format!("{:?}", s.phase()).to_lowercase() }))
        .collect();
    serde_json::json!({ "version": option_env!("HOMESUITE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")), "apps": apps, "backup": p.backup.status() }).to_string()
}

// ------------------------------------------------------------------------------------- chat
/// How long browsers keep the files of the chat page. gomuks says a week for those named by their
/// content, which never change, and nothing for the rest: the notification sound (150 KB) and the logo
/// came again each time the chat was opened.
fn chat_keep(path: &str) -> Option<&'static str> {
    if path.starts_with("/assets/") {
        return Some(FOREVER);
    }
    let rest = path == "/gomuks.png"
        || ["/sounds/", "/images/", "/_gomuks/codeblock/"]
            .iter()
            .any(|p| path.starts_with(p));
    rest.then_some("max-age=604800")
}

/// a page of this address asks, not another site's in the same browser
fn same_origin(req: &Req) -> bool {
    match req.headers().get(header::ORIGIN).map(|o| o.to_str()) {
        None => true,
        Some(Ok(o)) => o.split_once("://").map(|(_, h)| h) == Some(host_of(req).as_str()),
        Some(Err(_)) => false,
    }
}

/// gomuks knows who is signed in to the chat page
async fn signed_in(req: &Req, ctx: &Ctx, gomuks: u16) -> bool {
    let Some(r) = subrequest(req, ctx, gomuks, "/_gomuks/codeblock/github.css").await else {
        return false;
    };
    let ok = r.status() == StatusCode::OK;
    // read to its end, so that the connection serves the next question, too
    let _ = http_body_util::Limited::new(r.into_body(), 1 << 20)
        .collect()
        .await;
    ok
}

pub fn chat(
    matrix: Arc<Service>,
    client: Option<Arc<Service>>,
    email: Option<Arc<Service>>,
    // the assistant, the word that opens its page, and where the page is
    asisten: Option<(Arc<Service>, String, PathBuf)>,
    calls_port: Option<u16>,
) -> Handler {
    h(move |mut req, ctx| {
        let matrix = matrix.clone();
        let client = client.clone();
        let email = email.clone();
        let asisten = asisten.clone();
        async move {
            let path = req.uri().path().to_string();
            let host = host_of(&req);
            let mut r = if path.starts_with("/_matrix/") || path.starts_with("/_tuwunel/") {
                proxy_to(&matrix, req, &ctx, "https").await
            } else if path == "/.well-known/matrix/client" {
                let mut r = json(
                    serde_json::json!({"m.homeserver": {"base_url": format!("https://{host}")}})
                        .to_string(),
                );
                set(&mut r, "access-control-allow-origin", "*");
                r
            } else if let Some(e) = email.filter(|_| path.starts_with("/hs-email/")) {
                // where an email account is connected, and mails as they were sent
                return proxy_to(&e, req, &ctx, "https").await;
            } else if path == "/hs-asisten" {
                redirect(StatusCode::PERMANENT_REDIRECT, "/hs-asisten/")
            } else if let Some(rest) = path.strip_prefix("/hs-asisten/") {
                let f = asisten.and_then(|(_, _, dir)| {
                    resolve(&dir, &format!("/{rest}"))
                        .map(|f| if is_dir(&f) { f.join("index.html") } else { f })
                        .filter(|f| is_file(f))
                });
                match f {
                    Some(f) => {
                        let mut r = file(&req, &f).await;
                        set(&mut r, "cache-control", "no-cache");
                        r
                    }
                    None => text(StatusCode::NOT_FOUND, "not found"),
                }
            } else if path.starts_with("/_gomuks/asisten/") {
                // the assistant's page asks (src/asisten/page.rs): only for the one who is signed in to the chat here
                let (Some((a, door, _)), Some(c)) = (asisten, client) else {
                    return text(StatusCode::NOT_FOUND, "the assistant is off");
                };
                if !same_origin(&req) || !signed_in(&req, &ctx, c.spec.port).await {
                    return text(StatusCode::UNAUTHORIZED, "sign in first");
                }
                req.headers_mut().remove("x-hs-door");
                if let Ok(v) = HeaderValue::from_str(&door) {
                    req.headers_mut().insert("x-hs-door", v);
                }
                return proxy_to(&a, req, &ctx, "https").await;
            } else if path == "/hs-register" {
                // a new Chat account (with the registration token); gomuks only signs in
                let mut r = html(StatusCode::OK, include_str!("../../web/chat/register.html"));
                set(&mut r, "cache-control", "no-cache");
                r
            } else if path.starts_with("/_gomuks/hs-call/") {
                // calls (build/whatsapp/hscalls): for the page that is signed in, and no other site's. The address
                // is one of gomuks' because the sign-in is only shown to those
                let (Some(port), Some(c)) = (calls_port, client) else {
                    return text(StatusCode::NOT_FOUND, "calls are off");
                };
                if !same_origin(&req) || !signed_in(&req, &ctx, c.spec.port).await {
                    return text(StatusCode::UNAUTHORIZED, "sign in first");
                }
                let ways = calls::ways_here(ctx.local).await;
                if let Ok(v) = HeaderValue::from_str(&ways) {
                    req.headers_mut().insert("x-homesuite-ways", v);
                }
                let here = HeaderValue::from(ctx.local.port());
                req.headers_mut().insert("x-homesuite-port", here);
                let to = req.uri().path_and_query().map(|p| p.as_str());
                let to = to.unwrap_or("/").trim_start_matches("/_gomuks").to_string();
                return proxy(req, &ctx, port, "https", Some(&to)).await;
            } else if path == "/hs-lupakan" {
                // "Hapus Chat dari perangkat ini" (web/gomuks/src/ui/EasySettings.tsx): the sign-in goes too, which
                // the page itself cannot remove
                let mut r = html(
                    StatusCode::OK,
                    include_str!("../../web/chat/forgotten.html"),
                );
                set(&mut r, "cache-control", "no-store");
                set(
                    &mut r,
                    "clear-site-data",
                    "\"cache\", \"cookies\", \"storage\"",
                );
                r
            } else if let Some(c) = client {
                let keep = chat_keep(&path);
                if keep.is_some() {
                    // whole: browsers keep a part only with an ETag
                    req.headers_mut().remove(header::RANGE);
                }
                let mut r = proxy_to(&c, req, &ctx, "https").await;
                if let Some(k) = keep {
                    if matches!(r.status(), StatusCode::OK | StatusCode::NOT_MODIFIED) {
                        set(&mut r, "cache-control", k);
                    }
                }
                r
            } else {
                text(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "the chat page (bin\\gomuks) is missing",
                )
            };
            common(&mut r);
            r
        }
    })
}

// ------------------------------------------------------------------------------------- office
pub fn office(dir: PathBuf, data: &Path) -> Handler {
    let far = Arc::new(crate::fonts::Far::new(&dir, data));
    h(move |req, _ctx| {
        let (dir, far) = (dir.clone(), far.clone());
        async move {
            let path = req.uri().path().to_string();
            let mut found = None;
            // most of it is there only packed (only_packed in build/build.py)
            let mut packed = None;
            if let Some(base) = resolve(&dir, &path) {
                let s = base.to_string_lossy().to_string();
                for c in [
                    base.clone(),
                    PathBuf::from(format!("{s}.html")),
                    base.join("index.html"),
                ] {
                    if is_file(&c) {
                        found = Some(c);
                        break;
                    }
                }
                if found.is_none() {
                    let p = PathBuf::from(format!("{s}.br"));
                    if is_file(&p) {
                        packed = Some(p);
                    }
                }
            }
            let mut stand_in = false;
            if let Some(n) = path.strip_prefix("/fonts/").filter(|n| far.has(n)) {
                let (all, n) = (far.clone(), n.to_string());
                match tokio::task::spawn_blocking(move || all.get(&n)).await {
                    Ok(Ok(p)) => packed = Some(p),
                    // No internet now: the editor stops at a font that does not come, so it gets another. Nothing of this is
                    // kept (build.py, not_kept), and the next document asks again.
                    _ => {
                        let p = dir.join("fonts").join(format!("{}.br", far.near()));
                        packed = is_file(&p).then_some(p);
                        stand_in = true;
                    }
                }
            }
            let font = path.starts_with("/fonts/");
            let how_long = if path.starts_with("/assets/") || font {
                "public, max-age=31536000, immutable"
            } else if path.starts_with("/sdkjs/common/spell/") {
                // the spell checker bypasses the service worker: the browser's own cache keeps it offline
                "public, max-age=2592000"
            } else {
                "no-cache"
            };
            let mut r = match found {
                None if packed.is_some() => {
                    let kind = if font {
                        "font/ttf"
                    } else {
                        mime(Path::new(&path))
                    };
                    let mut r = packed_only(&req, &packed.unwrap_or_default(), kind).await;
                    set(
                        &mut r,
                        "cache-control",
                        if stand_in { "no-store" } else { how_long },
                    );
                    r
                }
                None => {
                    let mut r = send_file(
                        req.headers(),
                        req.method(),
                        &dir.join("404.html"),
                        FileOpts {
                            status: StatusCode::NOT_FOUND,
                            ..Default::default()
                        },
                    )
                    .await;
                    *r.status_mut() = StatusCode::NOT_FOUND;
                    r
                }
                Some(f) if path.ends_with("/x2t.wasm.br") => {
                    // stored brotli-compressed; the browser unpacks it
                    let mut r = send_file(
                        req.headers(),
                        req.method(),
                        &f,
                        FileOpts {
                            content_type: Some("application/wasm"),
                            gzip: false,
                            ..Default::default()
                        },
                    )
                    .await;
                    set(&mut r, "content-encoding", "br");
                    // kept for good only under an address that names its content (stamp_wasm in build/build.py)
                    let named = req.uri().query().is_some_and(|q| q.starts_with("v="));
                    let how_long = if named { FOREVER } else { "no-cache" };
                    set(&mut r, "cache-control", how_long);
                    r
                }
                Some(f) => {
                    let mut r = send_file(
                        req.headers(),
                        req.method(),
                        &f,
                        FileOpts {
                            content_type: if font { Some("font/ttf") } else { None },
                            ..Default::default()
                        },
                    )
                    .await;
                    set(&mut r, "cache-control", how_long);
                    r
                }
            };
            common(&mut r);
            r
        }
    })
}

// ------------------------------------------------------------------------------------- pdf
/// a file that is there only packed (the parts of PdfCraft's program, most of Office)
async fn packed_only(req: &Req, packed: &Path, kind: &str) -> Resp {
    let takes = req
        .headers()
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|e| e.trim().starts_with("br")));
    if !takes {
        // a page over plain http: browsers offer brotli on https only
        let p = packed.to_path_buf();
        let whole = tokio::task::spawn_blocking(move || {
            let raw = std::fs::read(p).ok()?;
            let mut out = Vec::new();
            brotli::BrotliDecompress(&mut &raw[..], &mut out).ok()?;
            Some(out)
        })
        .await;
        return match whole {
            Ok(Some(b)) => {
                let mut r = hyper::Response::new(full(b));
                set(&mut r, "content-type", kind);
                r
            }
            _ => text(StatusCode::INTERNAL_SERVER_ERROR, "read error"),
        };
    }
    let mut r = send_file(
        req.headers(),
        req.method(),
        packed,
        FileOpts {
            content_type: Some(kind),
            gzip: false,
            ..Default::default()
        },
    )
    .await;
    set(&mut r, "content-encoding", "br");
    set(&mut r, "vary", "Accept-Encoding");
    r
}

pub fn pdf(dir: PathBuf) -> Handler {
    let hashed =
        Arc::new(regex_lite::Regex::new(r"-[0-9a-f]{8,}(_bg)?\.(js|wasm|wasm\.\d+)$").unwrap());
    h(move |req, _ctx| {
        let dir = dir.clone();
        let hashed = hashed.clone();
        async move {
            let path = req.uri().path().to_string();
            let mut r = match resolve(&dir, &path) {
                Some(f) if is_dir(&f) && !path.ends_with('/') => {
                    let q = req
                        .uri()
                        .query()
                        .map(|q| format!("?{q}"))
                        .unwrap_or_default();
                    redirect(StatusCode::PERMANENT_REDIRECT, &format!("{path}/{q}"))
                }
                Some(f) => {
                    let f = if is_dir(&f) { f.join("index.html") } else { f };
                    let packed = PathBuf::from(format!("{}.br", f.display()));
                    let part = !is_file(&f) && is_file(&packed);
                    if part || is_file(&f) {
                        let mut r = if part {
                            packed_only(&req, &packed, "application/octet-stream").await
                        } else {
                            file(&req, &f).await
                        };
                        set(
                            &mut r,
                            "cache-control",
                            if hashed.is_match(&path) {
                                "public, max-age=31536000, immutable"
                            } else {
                                "no-cache"
                            },
                        );
                        r
                    } else {
                        text(StatusCode::NOT_FOUND, "not found")
                    }
                }
                None => text(StatusCode::NOT_FOUND, "not found"),
            };
            set(&mut r, "cross-origin-opener-policy", "same-origin");
            common(&mut r);
            r
        }
    })
}

// ------------------------------------------------------------------------------------- plain proxies
/// an app behind its own port, started on first use; `proto` is what the app is told the browser used.
/// Files under /assets/ that are named by their content stay with the browser: Suwayomi has it ask again about each of
/// its 70 whenever the library is opened, FileBrowser sends its scripts anew every day.
pub fn proxied(svc: Arc<Service>, proto: &'static str, harden: bool) -> Handler {
    h(move |req, ctx| {
        let svc = svc.clone();
        async move {
            let path = req.uri().path();
            let keep = (path.starts_with("/assets/") || path.starts_with("/public/static/assets/"))
                && named_by_content(path);
            let mut r = proxy_to(&svc, req, &ctx, proto).await;
            if keep
                && matches!(r.status(), StatusCode::OK | StatusCode::NOT_MODIFIED)
                && r.headers()
                    .get(header::CACHE_CONTROL)
                    .is_none_or(|v| v == "max-age=0" || v == "public, max-age=86400")
            {
                set(&mut r, "cache-control", FOREVER);
            }
            if harden {
                common(&mut r);
            }
            r
        }
    })
}

/// The Files app with its icons in the one weight that it uses: 450 KB instead of 3.8 MB, which took the line of a
/// phone for half a minute (build.py, part_tools).
pub fn files(inner: Handler, dir: PathBuf) -> Handler {
    let icons = dir.join("material-symbols.woff2");
    Arc::new(move |req, ctx| {
        let mine = req.uri().path().ends_with("/fonts/material-symbols.woff2");
        if !mine || req.method() != Method::GET || !is_file(&icons) {
            return inner(req, ctx);
        }
        let icons = icons.clone();
        Box::pin(async move {
            let mut r = file(&req, &icons).await;
            set(
                &mut r,
                "cache-control",
                "public, max-age=604800, stale-while-revalidate=31536000",
            );
            r
        })
    })
}

// ------------------------------------------------------------------------------------- tubehaus
#[derive(Clone)]
pub enum TubeAuth {
    /// the TubeHaus server decides (its settings page): accounts, guests, or nobody asked
    Auto,
    None,
    Basic {
        user: String,
        hash: String,
    },
}

/// TubeHaus' page as it is sent. Its 35 files had to be asked about one round after another each time it was opened
/// (each names the next ones), two seconds on mobile data before anything showed. Now they have an address that
/// changes with them, /y/~<tag>/, so browsers keep them, and the page names all it needs at the start.
struct TubePage {
    tag: String,
    etag: String,
    html: Vec<u8>,
    br: Option<Vec<u8>>,
}

impl TubePage {
    fn new(web: &Path) -> Option<TubePage> {
        let page = std::fs::read_to_string(web.join("index.html")).ok()?;
        // what the scripts name at their top is needed before the first line of them runs
        let mut parts = vec!["i18n.js".to_string(), "main.js".to_string()];
        let mut sum = Sha256::new();
        sum.update(&page);
        let mut i = 0;
        while i < parts.len() {
            let text = std::fs::read_to_string(web.join("y").join(&parts[i])).ok()?;
            for (at, from) in text.match_indices("from \"./") {
                let rest = &text[at + from.len()..];
                let Some(name) = rest.split('"').next().filter(|n| n.ends_with(".js")) else {
                    continue;
                };
                if !name.contains('/') && !parts.iter().any(|p| p == name) {
                    parts.push(name.to_string());
                }
            }
            i += 1;
        }
        // any changed file changes the address of all
        let mut files = Vec::new();
        let mut dirs = vec![web.join("y")];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).ok()?.flatten() {
                let Ok(m) = e.metadata() else { continue };
                if m.is_dir() {
                    dirs.push(e.path());
                } else if !matches!(
                    e.path().extension().and_then(|x| x.to_str()),
                    Some("br" | "gz")
                ) {
                    files.push(e.path());
                }
            }
        }
        files.sort();
        for f in &files {
            sum.update(std::fs::read(f).ok()?);
        }
        let tag = hex(&sum.finalize()[..6]);
        let mut early: String = parts
            .iter()
            .map(|p| format!("<link rel=\"modulepreload\" href=\"/y/~{tag}/{p}\">\n"))
            .collect();
        // the first three questions to the server, asked while the scripts load
        for api in ["/api/p/health", "/api/p/auth/me", "/api/p/yt/lib"] {
            early.push_str(&format!(
                "<link rel=\"preload\" as=\"fetch\" crossorigin href=\"{api}\">\n"
            ));
        }
        let html = page
            .replace("/y/main.js?v=__V__", "/y/main.js")
            .replace("?v=__V__\"", "\"")
            .replace("\"/y/", &format!("\"/y/~{tag}/"))
            .replacen("</head>", &format!("{early}</head>"), 1)
            .into_bytes();
        Some(TubePage {
            etag: format!("\"{tag}\""),
            br: crate::precompress::brotli_bytes(&html),
            tag,
            html,
        })
    }

    fn send(&self, req: &Req) -> Resp {
        let has = |name: header::HeaderName, what: &str| {
            req.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.split(',')
                        .any(|t| t.trim().trim_start_matches("W/").starts_with(what))
                })
        };
        let mut r = if has(header::IF_NONE_MATCH, &self.etag) {
            let mut r = Response::new(empty());
            *r.status_mut() = StatusCode::NOT_MODIFIED;
            r
        } else if let Some(br) = self
            .br
            .as_ref()
            .filter(|_| has(header::ACCEPT_ENCODING, "br"))
        {
            let mut r = Response::new(full(br.clone()));
            set(&mut r, "content-encoding", "br");
            r
        } else {
            Response::new(full(self.html.clone()))
        };
        set(&mut r, "content-type", "text/html; charset=utf-8");
        set(&mut r, "vary", "Accept-Encoding");
        set(&mut r, "etag", &self.etag);
        set(&mut r, "cache-control", "no-cache");
        r
    }
}

pub fn tubehaus(web: PathBuf, server: Arc<Service>, auth: TubeAuth) -> Handler {
    let page = Arc::new(TubePage::new(&web));
    h(move |req, ctx| {
        let web = web.clone();
        let server = server.clone();
        let auth = auth.clone();
        let page = page.clone();
        async move {
            let mut r = tube_inner(req, ctx, &web, &server, &auth, page.as_ref().as_ref()).await;
            set(&mut r, "referrer-policy", "same-origin");
            set(&mut r, "x-content-type-options", "nosniff");
            set(
                &mut r,
                "permissions-policy",
                "interest-cohort=(), browsing-topics=()",
            );
            r
        }
    })
}

const TUBE_OPEN: &[&str] = &["/signup", "/login", "/api/p/health", "/robots.txt"];

async fn tube_inner(
    req: Req,
    ctx: Ctx,
    web: &Path,
    server: &Arc<Service>,
    auth: &TubeAuth,
    page: Option<&TubePage>,
) -> Resp {
    let path = req.uri().path().to_string();
    match auth {
        TubeAuth::None => {}
        TubeAuth::Auto => {
            let open = TUBE_OPEN.contains(&path.as_str())
                || path.starts_with("/y/")
                || path.starts_with("/api/p/auth/");
            if !open {
                if !server.ensure_up().await {
                    return if accepts_html(&req) {
                        starting_page("TubeHaus")
                    } else {
                        text(StatusCode::SERVICE_UNAVAILABLE, "starting")
                    };
                }
                match subrequest(&req, &ctx, server.spec.port, "/api/p/auth/check").await {
                    Some(a) if a.status().is_success() => {}
                    Some(a) if a.status() == StatusCode::UNAUTHORIZED => {
                        if accepts_html(&req) {
                            let uri = req
                                .uri()
                                .path_and_query()
                                .map(|p| p.as_str())
                                .unwrap_or("/");
                            let enc = percent_encoding::utf8_percent_encode(
                                uri,
                                percent_encoding::NON_ALPHANUMERIC,
                            );
                            return redirect(StatusCode::FOUND, &format!("/login?r={enc}"));
                        }
                        return text(StatusCode::UNAUTHORIZED, "");
                    }
                    Some(a) => return incoming_to_resp(a),
                    None => return text(StatusCode::BAD_GATEWAY, "TubeHaus is not answering"),
                }
            }
            if path == "/signup" || path == "/login" {
                let mut r = file(&req, &web.join("y/auth.html")).await;
                set(&mut r, "cache-control", "no-cache");
                return r;
            }
        }
        TubeAuth::Basic { user, hash } => {
            if !server.ensure_up().await {
                return text(StatusCode::SERVICE_UNAVAILABLE, "starting");
            }
            let given = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            if given.is_some() {
                // the server counts wrong passwords (429 after 10 from one address in 10 minutes)
                match subrequest(&req, &ctx, server.spec.port, "/api/p/auth/basic-gate").await {
                    Some(a) if a.status().is_success() => {}
                    Some(a) => return incoming_to_resp(a),
                    None => return text(StatusCode::BAD_GATEWAY, "TubeHaus is not answering"),
                }
            }
            if !basic_ok(given.as_deref(), user, hash) {
                return proxy(
                    req,
                    &ctx,
                    server.spec.port,
                    "http",
                    Some("/api/p/auth/basic-fail"),
                )
                .await;
            }
        }
    }
    if path == "/robots.txt" {
        return text(StatusCode::OK, "User-agent: *\nDisallow: /\n");
    }
    if let Some(rest) = path.strip_prefix("/y/") {
        // /y/~<tag>/main.js: kept for good, unless a page from before an update asks for it
        let (tag, rest) = match rest.strip_prefix('~').and_then(|r| r.split_once('/')) {
            Some((tag, rest)) => (Some(tag), rest),
            None => (None, rest),
        };
        let keep = tag.is_some_and(|t| page.is_some_and(|p| p.tag == t));
        return match resolve(&web.join("y"), rest) {
            Some(f) if is_file(&f) => {
                let mut r = file(&req, &f).await;
                let how_long = if keep { FOREVER } else { "no-cache" };
                set(&mut r, "cache-control", how_long);
                r
            }
            _ => text(StatusCode::NOT_FOUND, "not found"),
        };
    }
    if is_page(&req, &path) {
        if let Some(p) = page {
            return p.send(&req);
        }
        let mut r = file(&req, &web.join("index.html")).await;
        set(&mut r, "cache-control", "no-cache");
        return r;
    }
    let mut r = proxy_to(server, req, &ctx, "http").await;
    r.headers_mut().remove(header::SERVER);
    r
}

/// the app's pages (served from the web folder); everything else goes to the server
fn is_page(req: &Req, path: &str) -> bool {
    if !(req.method() == Method::GET || req.method() == Method::HEAD) || !accepts_html(req) {
        return false;
    }
    if req
        .uri()
        .query()
        .map(|q| q.split('&').any(|kv| kv.starts_with("classic=")))
        .unwrap_or(false)
    {
        return false;
    }
    if [
        "/feed/channel/",
        "/feed/playlist/",
        "/feed/private",
        "/feed/webhook/",
    ]
    .iter()
    .any(|p| path.starts_with(p))
    {
        return false;
    }
    matches!(
        path,
        "/" | "/watch" | "/results" | "/shorts" | "/playlist" | "/settings"
    ) || [
        "/shorts/",
        "/channel/",
        "/c/",
        "/user/",
        "/@",
        "/feed/",
        "/hashtag/",
    ]
    .iter()
    .any(|p| path.starts_with(p))
}

fn basic_ok(given: Option<&str>, user: &str, hash: &str) -> bool {
    use base64::Engine;
    let Some(b64) = given.and_then(|g| {
        g.strip_prefix("Basic ")
            .or_else(|| g.strip_prefix("basic "))
    }) else {
        return false;
    };
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else {
        return false;
    };
    let raw = String::from_utf8_lossy(&raw);
    let Some((u, p)) = raw.split_once(':') else {
        return false;
    };
    if u != user {
        return false;
    }
    // Caddy's hash-password gives a bcrypt hash (older versions: base64 of it)
    let hash = if hash.starts_with("$2") {
        hash.to_string()
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(hash)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).to_string())
            .unwrap_or_default()
    };
    // The browser sends it with every picture and script, and working it out takes a quarter of a second: one that was
    // right is known for ten minutes, by a checksum with a secret of this run.
    use sha2::{Digest, Sha256};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    type Right = Mutex<Vec<([u8; 32], Instant)>>;
    static RIGHT: OnceLock<(String, Right)> = OnceLock::new();
    let (secret, right) = RIGHT.get_or_init(|| (crate::util::random_token(32), Mutex::new(vec![])));
    let mark: [u8; 32] = Sha256::digest(format!("{secret}\0{hash}\0{p}")).into();
    {
        let mut l = right.lock().unwrap();
        l.retain(|x| x.1.elapsed() < Duration::from_secs(600));
        if l.iter().any(|x| x.0 == mark) {
            return true;
        }
    }
    let ok = bcrypt::verify(p, &hash).unwrap_or(false);
    if ok {
        let mut l = right.lock().unwrap();
        l.truncate(20);
        l.push((mark, Instant::now()));
    }
    ok
}

// ------------------------------------------------------------------------------------- media player
pub fn player(dir: PathBuf, media: Arc<crate::media::Media>) -> Handler {
    h(move |req, ctx| {
        let dir = dir.clone();
        let media = media.clone();
        async move {
            let path = req.uri().path().to_string();
            let mut r = if path.starts_with("/api/") {
                media.handle(req, &ctx).await
            } else {
                let f = resolve(&dir, &path)
                    .map(|f| if is_dir(&f) { f.join("index.html") } else { f })
                    .filter(|f| is_file(f));
                match f {
                    Some(f) => {
                        let mut r = file(&req, &f).await;
                        set(&mut r, "cache-control", "no-cache");
                        r
                    }
                    None => text(StatusCode::NOT_FOUND, "not found"),
                }
            };
            common(&mut r);
            r
        }
    })
}

/// the games' page and their data (games.rs)
pub fn game(dir: PathBuf, games: Arc<crate::games::Games>) -> Handler {
    h(move |req, _| {
        let (dir, games) = (dir.clone(), games.clone());
        async move {
            let path = req.uri().path().to_string();
            let mut r = if path.starts_with("/hs-game/") {
                games.handle(req).await
            } else {
                let f = resolve(&dir, &path)
                    .map(|f| if is_dir(&f) { f.join("index.html") } else { f })
                    .filter(|f| is_file(f));
                match f {
                    Some(f) => {
                        let mut r = file(&req, &f).await;
                        set(&mut r, "cache-control", "no-cache");
                        r
                    }
                    None => text(StatusCode::NOT_FOUND, "not found"),
                }
            };
            common(&mut r);
            // the emulator runs in threads that share memory, which browsers allow only a page on its own
            set(&mut r, "cross-origin-opener-policy", "same-origin");
            set(&mut r, "cross-origin-embedder-policy", "require-corp");
            set(&mut r, "cross-origin-resource-policy", "same-origin");
            // the same for a page in a window of the HomeSuite desktop, where the browser knows this one
            set(
                &mut r,
                "document-isolation-policy",
                "isolate-and-require-corp",
            );
            r
        }
    })
}

#[allow(dead_code)]
fn _hv(s: &str) -> HeaderValue {
    HeaderValue::from_str(s).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_is_begun_at_this_pc_only() {
        let at = |from: &str, head: &[(&'static str, &str)]| {
            let ctx = Ctx {
                remote: from.parse().unwrap(),
                local: "127.0.0.1:9400".parse().unwrap(),
                https: false,
            };
            let mut h = hyper::HeaderMap::new();
            for (k, v) in head {
                h.insert(*k, HeaderValue::from_str(v).unwrap());
            }
            from_this_pc(&ctx, &h)
        };
        let here = "127.0.0.1:50000";
        assert!(at(here, &[("host", "localhost:9400")]));
        assert!(at(here, &[("host", "127.0.0.1:9400")]));
        assert!(at("[::1]:50000", &[("host", "[::1]:9400")]));
        // a phone: in the same network, and through tailscale serve
        assert!(!at("192.168.1.7:50000", &[("host", "localhost:9400")]));
        assert!(!at(here, &[("host", "pc.nama.ts.net")]));
        assert!(!at(
            here,
            &[
                ("host", "localhost:9400"),
                ("x-forwarded-for", "100.90.1.2")
            ]
        ));
        assert!(!at(
            here,
            &[("host", "localhost:9400"), ("tailscale-user-login", "a@b")]
        ));
        // a page of a stranger whose name leads to this PC
        assert!(!at(here, &[("host", "127.0.0.1.jahat.example:9400")]));
        assert!(!at(here, &[]));
    }

    #[test]
    fn names_that_change_with_the_content() {
        for yes in [
            "/assets/index-BD8EcPZF.js",
            "/assets/index-TZrNw7dA.css",
            "/assets/usePress-CwskegA8.js",
            "/assets/a-b_c-DTazDQ-v.js",
        ] {
            assert!(named_by_content(yes), "{yes}");
        }
        for no in [
            "/registerSW.js",
            "/assets/logo.png",
            "/assets/web-app-manifest-192x192.png",
            "/assets/index.js",
            "/assets/",
            "/assets/é-ééééé.js",
        ] {
            assert!(!named_by_content(no), "{no}");
        }
    }

    #[test]
    fn tubehaus_page_names_what_it_needs() {
        let d = std::env::temp_dir().join(format!("hs-tube-{}", std::process::id()));
        std::fs::create_dir_all(d.join("y/lang")).unwrap();
        let w = |n: &str, t: &str| std::fs::write(d.join(n), t).unwrap();
        w("index.html", "<head><link rel=\"stylesheet\" href=\"/y/app.css?v=__V__\"></head><script type=\"module\">import(\"/y/i18n.js\").then(() => import(\"/y/main.js?v=__V__\"))</script>");
        w("y/i18n.js", "export const a = 1;");
        w(
            "y/main.js",
            "import { a } from \"./core.js\";\nimport * as P from \"./pages.js\";",
        );
        w("y/core.js", "import { b } from \"./i18n.js\";");
        w(
            "y/pages.js",
            "export { c } from \"./core.js\";\nconst l = await import(\"./late.js\");",
        );
        w("y/late.js", "");
        w("y/app.css", "");
        let p = TubePage::new(&d).unwrap();
        let html = String::from_utf8(p.html.clone()).unwrap();
        let at = format!("/y/~{}/", p.tag);
        for part in ["i18n.js", "main.js", "core.js", "pages.js"] {
            assert_eq!(
                html.matches(&format!("href=\"{at}{part}\"")).count(),
                1,
                "{part}"
            );
        }
        assert!(html.contains(&format!("import(\"{at}main.js\")")));
        assert!(html.contains(&format!("href=\"{at}app.css\"")));
        assert!(!html.contains("late.js") && !html.contains("__V__"));
        w("y/late.js", "changed");
        assert_ne!(TubePage::new(&d).unwrap().tag, p.tag);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
