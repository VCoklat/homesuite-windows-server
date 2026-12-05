//! What each address answers: the start page, the web apps (files), and the apps behind them.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hyper::header::{self, HeaderValue};
use hyper::{Method, StatusCode};

use crate::proc::Service;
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
                    // only from this PC: a backup stops the apps for a moment
                    if !ctx.remote.ip().to_canonical().is_loopback() {
                        text(
                            StatusCode::FORBIDDEN,
                            "Backup hanya bisa dimulai dari PC server ini.",
                        )
                    } else {
                        let b = p.backup.clone();
                        let started = b.start(p.services.clone());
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

fn status_json(p: &Portal) -> String {
    let apps: Vec<serde_json::Value> = p
        .services
        .iter()
        .map(|s| serde_json::json!({ "name": s.spec.name, "label": s.spec.label, "state": format!("{:?}", s.phase()).to_lowercase(), "on_demand": s.is_on_demand() }))
        .collect();
    serde_json::json!({ "apps": apps, "backup": p.backup.status() }).to_string()
}

// ------------------------------------------------------------------------------------- chat
pub fn chat(dir: PathBuf, matrix: Arc<Service>) -> Handler {
    h(move |req, ctx| {
        let dir = dir.clone();
        let matrix = matrix.clone();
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
            } else if path == "/config.json" {
                json(
                    serde_json::json!({
                        "defaultHomeserver": 0, "homeserverList": [format!("https://{host}")], "allowCustomHomeservers": false,
                        "featuredCommunities": {"openAsDefault": false, "spaces": [], "rooms": [], "servers": []},
                        "hashRouter": {"enabled": false, "basename": "/"}
                    })
                    .to_string(),
                )
            } else {
                let f = resolve(&dir, &path)
                    .filter(|f| is_file(f))
                    .unwrap_or_else(|| dir.join("index.html"));
                let mut r = file(&req, &f).await;
                if path.starts_with("/assets/") {
                    set(
                        &mut r,
                        "cache-control",
                        "public, max-age=31536000, immutable",
                    );
                } else {
                    set(&mut r, "cache-control", "no-cache");
                }
                r
            };
            common(&mut r);
            r
        }
    })
}

// ------------------------------------------------------------------------------------- office
pub fn office(dir: PathBuf) -> Handler {
    h(move |req, _ctx| {
        let dir = dir.clone();
        async move {
            let path = req.uri().path().to_string();
            let mut found = None;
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
            }
            let mut r = match found {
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
                    set(
                        &mut r,
                        "cache-control",
                        "public, max-age=31536000, immutable",
                    );
                    r
                }
                Some(f) => {
                    let font = path.starts_with("/fonts/");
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
                    let cc = if path.starts_with("/assets/") || font {
                        "public, max-age=31536000, immutable"
                    } else if path.starts_with("/sdkjs/common/spell/") {
                        // the spell checker bypasses the service worker: the browser's own cache keeps it offline
                        "public, max-age=2592000"
                    } else {
                        "no-cache"
                    };
                    set(&mut r, "cache-control", cc);
                    r
                }
            };
            common(&mut r);
            r
        }
    })
}

// ------------------------------------------------------------------------------------- pdf
pub fn pdf(dir: PathBuf) -> Handler {
    let hashed = Arc::new(regex_lite::Regex::new(r"-[0-9a-f]{8,}(_bg)?\.(js|wasm)$").unwrap());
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
                    if is_file(&f) {
                        let mut r = file(&req, &f).await;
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
/// an app behind its own port, started on first use; `proto` is what the app is told the browser used
pub fn proxied(svc: Arc<Service>, proto: &'static str, harden: bool) -> Handler {
    h(move |req, ctx| {
        let svc = svc.clone();
        async move {
            let mut r = proxy_to(&svc, req, &ctx, proto).await;
            if harden {
                common(&mut r);
            }
            r
        }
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

pub fn tubehaus(web: PathBuf, server: Arc<Service>, auth: TubeAuth) -> Handler {
    h(move |req, ctx| {
        let web = web.clone();
        let server = server.clone();
        let auth = auth.clone();
        async move {
            let mut r = tube_inner(req, ctx, &web, &server, &auth).await;
            set(&mut r, "referrer-policy", "same-origin");
            set(&mut r, "x-content-type-options", "nosniff");
            set(&mut r, "x-frame-options", "SAMEORIGIN");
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
                let guard = server.activity();
                return proxy(
                    req,
                    &ctx,
                    server.spec.port,
                    "http",
                    Some("/api/p/auth/basic-fail"),
                    Some(guard),
                )
                .await;
            }
        }
    }
    if path == "/robots.txt" {
        return text(StatusCode::OK, "User-agent: *\nDisallow: /\n");
    }
    if let Some(rest) = path.strip_prefix("/y/") {
        return match resolve(&web.join("y"), rest) {
            Some(f) if is_file(&f) => {
                let mut r = file(&req, &f).await;
                set(&mut r, "cache-control", "no-cache");
                r
            }
            _ => text(StatusCode::NOT_FOUND, "not found"),
        };
    }
    if is_page(&req, &path) {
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
    bcrypt::verify(p, &hash).unwrap_or(false)
}

// ------------------------------------------------------------------------------------- vs code
pub fn code(svc: Arc<Service>, token: String) -> Handler {
    h(move |req, ctx| {
        let svc = svc.clone();
        let token = token.clone();
        async move {
            // the first visit carries the token (?tkn=); VS Code then keeps it in a cookie
            let has_cookie = req.headers().get_all(header::COOKIE).iter().any(|c| {
                c.to_str()
                    .map(|s| s.contains("vscode-tkn="))
                    .unwrap_or(false)
            });
            let has_tkn = req
                .uri()
                .query()
                .map(|q| q.split('&').any(|kv| kv.starts_with("tkn=")))
                .unwrap_or(false);
            if !has_cookie && !has_tkn && accepts_html(&req) {
                let mut r = html(
                    StatusCode::UNAUTHORIZED,
                    "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width'><title>VS Code</title>\
                     <body style='font:16px system-ui;padding:40px;max-width:520px;margin:auto'><h2>VS Code</h2>\
                     <p>Masukkan token VS Code (tertulis di jendela HomeSuite dan di <code>data\\code\\token.txt</code>).</p>\
                     <form><input name=tkn style='width:100%;padding:8px;font-size:16px' autofocus><p><button>Buka</button></form>",
                );
                common(&mut r);
                return r;
            }
            let _ = token;
            proxy_to(&svc, req, &ctx, "https").await
        }
    })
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

#[allow(dead_code)]
fn _hv(s: &str) -> HeaderValue {
    HeaderValue::from_str(s).unwrap()
}

// ------------------------------------------------------------------------------------- android
pub fn android(dir: PathBuf, a: Arc<crate::android::Android>) -> Handler {
    h(move |mut req, _ctx| {
        let dir = dir.clone();
        let a = a.clone();
        async move {
            let path = req.uri().path().to_string();
            let mut r = match (req.method().clone(), path.as_str()) {
                (Method::GET, "/api/status") => {
                    let mut r = json(a.status());
                    set(&mut r, "cache-control", "no-store");
                    r
                }
                (Method::POST, "/api/install") => {
                    a.start_install();
                    json(a.status())
                }
                (Method::POST, "/api/stop") => {
                    if let Some(s) = a.svc.get() {
                        s.stop();
                    }
                    json(a.status())
                }
                (Method::GET, "/ws") => {
                    let key = req
                        .headers()
                        .get("sec-websocket-key")
                        .map(|k| k.as_bytes().to_vec());
                    let is_ws = req
                        .headers()
                        .get(header::UPGRADE)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
                    let Some(key) = key.filter(|_| is_ws) else {
                        return text(StatusCode::BAD_REQUEST, "websocket only");
                    };
                    let q = req.uri().query().unwrap_or("").to_string();
                    let prof_name = q
                        .split('&')
                        .find_map(|kv| kv.strip_prefix("p="))
                        .unwrap_or("hemat")
                        .to_string();
                    let prof = crate::android::profile(&prof_name, &a.cfg);
                    let on_up = hyper::upgrade::on(&mut req);
                    tokio::spawn(async move {
                        if let Ok(up) = on_up.await {
                            let ws = tokio_tungstenite::WebSocketStream::from_raw_socket(
                                hyper_util::rt::TokioIo::new(up),
                                tokio_tungstenite::tungstenite::protocol::Role::Server,
                                None,
                            )
                            .await;
                            a.session(ws, prof).await;
                        }
                    });
                    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(&key);
                    let mut r = hyper::Response::new(empty());
                    *r.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
                    let hd = r.headers_mut();
                    hd.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
                    hd.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
                    hd.insert(
                        "sec-websocket-accept",
                        HeaderValue::from_str(&accept).unwrap(),
                    );
                    return r;
                }
                _ => {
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
                }
            };
            common(&mut r);
            r
        }
    })
}
