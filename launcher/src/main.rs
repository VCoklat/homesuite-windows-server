//! HomeSuite Server for Windows: chat (WhatsApp), office, PDF, search, a media player,
//! TubeHaus (YouTube), Reddit, RSS, files and manga, as one portable folder. This program is the
//! whole front: it starts all the apps and keeps them running (the owner wants it so: AGENTS.md), serves every page itself (https
//! with its own local certificates), backs everything up and fetches updates.
mod apps;
mod asisten;
mod backup;
mod calls;
mod chat;
mod delta;
mod email;
mod fonts;
mod games;
mod laptop;
mod line;
mod media;
mod moving;
mod pack;
mod pictures;
mod precompress;
mod proc;
mod sites;
mod tls;
mod update;
mod util;
mod web;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use proc::{Phase, Service};
use util::*;

struct Args {
    root: Option<PathBuf>,
    no_browser: bool,
    exit_after_healthy: bool,
    command: Option<(String, Option<String>)>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        root: None,
        no_browser: false,
        exit_after_healthy: false,
        command: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(s) = it.next() {
        match s.as_str() {
            "--root" => a.root = it.next().map(PathBuf::from),
            "--no-browser" => a.no_browser = true,
            "--exit-after-healthy" => {
                a.exit_after_healthy = true;
                a.no_browser = true;
            }
            "--update" | "--backup" | "--backup-pindah" | "--doctor" | "--hash-password" => {
                a.command = Some((s.clone(), None))
            }
            "--restore" | "--import-tubehaus" => {
                a.command = Some((
                    s.clone(),
                    Some(it.next().ok_or(format!("{s} needs a path"))?),
                ))
            }
            "-h" | "--help" => {
                println!(
                    "HomeSuite-Server.exe [--no-browser] [--root <folder>]\n\
                     \x20 --backup                 back up the data folder now (to BACKUP_DIR)\n\
                     \x20 --backup-pindah          the same for another PC or system: with the mail accounts' passwords\n\
                     \x20 --restore <folder|zip>   put a backup back, or take over another HomeSuite folder's data\n\
                     \x20                          (HomeSuite must be closed); \"pick\" looks for them\n\
                     \x20 --update                 fetch the parts that changed in the newest release\n\
                     \x20 --import-tubehaus <dir>  take over the data of a TubeHaus Server folder\n\
                     \x20 --doctor                 the TubeHaus server's self-check\n\
                     \x20 --hash-password          a hash for TUBEHAUS_PASSWORD_HASH (TUBEHAUS_AUTH=basic)"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other} (see --help)")),
        }
    }
    Ok(a)
}

fn main() -> ExitCode {
    // the email part of the chat: this program again, started by itself
    let own: Vec<String> = std::env::args().skip(1).collect();
    if own.first().is_some_and(|a| a == "--chat") {
        return ExitCode::from(chat::main(&own[1..]) as u8);
    }
    if own.first().is_some_and(|a| a == "--email") {
        return ExitCode::from(email::main(&own[1..]) as u8);
    }
    if let [a, pid] = &own[..] {
        if a == "--ctrl-c" {
            return ExitCode::from(proc::ctrl_c(pid.parse().unwrap_or(0)) as u8);
        }
    }
    // the assistant, too
    if own.first().is_some_and(|a| a == "--asisten") {
        return ExitCode::from(asisten::main(&own[1..]) as u8);
    }
    // one change of this PC, with the rights that the person gave on its screen
    if own.first().is_some_and(|a| a == "--laptop-ubah") {
        return ExitCode::from(laptop::main(&own[1..]) as u8);
    }
    if own.first().is_some_and(|a| a == "--asisten-uji") {
        return ExitCode::from(asisten::trial(&own[1..]) as u8);
    }
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let root = args.root.clone().unwrap_or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    });
    let root = std::fs::canonicalize(&root).map(strip_unc).unwrap_or(root);
    let _ = std::env::set_current_dir(&root);
    update::cleanup(&root);
    let env_path = root.join("homesuite.env");
    if !env_path.exists() && root.join("homesuite.env.example").exists() {
        let _ = std::fs::copy(root.join("homesuite.env.example"), &env_path);
    }
    let cfg = Cfg::load(&[env_path]);
    let data = cfg
        .get("HOMESUITE_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("data"));
    let _ = std::fs::create_dir_all(&data);
    util::no_marking_by_accident();
    open_log(&data.join("logs").join("homesuite.log"));

    let code = match args.command.clone() {
        Some((c, arg)) => match command(&c, arg.as_deref(), &root, &data, &cfg) {
            Ok(()) => 0,
            Err(e) => {
                say!("launcher", "{e}");
                1
            }
        },
        None => {
            // a new folder: the data of the one it replaces, if wanted
            if !args.no_browser {
                if let Some(old) = moving::offer(&root, &data) {
                    match command("--restore", old.to_str(), &root, &data, &cfg) {
                        // its settings came along: read anew by a start of its own
                        Ok(()) => {
                            util::show_the_rest();
                            return again();
                        }
                        Err(e) => say!("launcher", "{e}"),
                    }
                }
            }
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().clamp(2, 4))
                .unwrap_or(2);
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(threads)
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(serve(root, data, cfg, args))
        }
    };
    util::show_the_rest();
    ExitCode::from(code as u8)
}

/// this program once more, in the same window
fn again() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done =
        std::env::current_exe().and_then(|p| std::process::Command::new(p).args(args).status());
    ExitCode::from(done.ok().and_then(|s| s.code()).unwrap_or(1) as u8)
}

fn command(c: &str, arg: Option<&str>, root: &Path, data: &Path, cfg: &Cfg) -> Result<(), String> {
    let portal = cfg.port("PORTAL_PORT", 9400);
    match c {
        "--update" => update::run(root, cfg),
        "--hash-password" => {
            eprint!("Password: ");
            let mut pw = String::new();
            std::io::stdin()
                .read_line(&mut pw)
                .map_err(|e| e.to_string())?;
            let pw = pw.trim_end_matches(['\r', '\n']);
            if pw.is_empty() {
                return Err("no password given".into());
            }
            let h = bcrypt::hash(pw, 12).map_err(|e| e.to_string())?;
            println!("TUBEHAUS_PASSWORD_HASH={h}");
            Ok(())
        }
        "--restore" => {
            if port_busy(portal) {
                return Err("HomeSuite is running: close its window first, then restore".into());
            }
            let from = match arg.unwrap() {
                "pick" => moving::pick(
                    root,
                    &backup::Backup::new(data.to_path_buf(), cfg, root).dest,
                )?,
                path => PathBuf::from(path),
            };
            let kept = backup::restore(&from, root, data)?;
            say!("backup", "restored: start HomeSuite again");
            if kept.exists() {
                say!(
                    "backup",
                    "the data from before is kept in {}",
                    kept.display()
                );
            }
            Ok(())
        }
        "--backup" | "--backup-pindah" => {
            let moving = c == "--backup-pindah";
            if port_busy(portal) {
                // running: it stops and restarts its apps around the copy itself
                let url = format!("http://127.0.0.1:{portal}");
                ureq::post(&format!(
                    "{url}/backup{}",
                    if moving { "?pindah" } else { "" }
                ))
                .call()
                .map_err(|e| e.to_string())?;
                say!("backup", "started; waiting until it is done");
                loop {
                    std::thread::sleep(Duration::from_secs(2));
                    let s: serde_json::Value = ureq::get(&format!("{url}/status.json"))
                        .call()
                        .map_err(|e| e.to_string())
                        .and_then(|r| r.into_string().map_err(|e| e.to_string()))
                        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))?;
                    if s["backup"]["running"] != true {
                        return match s["backup"]["error"].as_str() {
                            Some(e) => Err(format!("backup failed: {e}")),
                            None => {
                                say!(
                                    "backup",
                                    "done: {}",
                                    s["backup"]["file"].as_str().unwrap_or("?")
                                );
                                Ok(())
                            }
                        };
                    }
                }
            }
            let b = backup::Backup::new(data.to_path_buf(), cfg, root);
            let (p, size) = b.make(moving)?;
            say!("backup", "done: {} ({} MB)", p.display(), size >> 20);
            Ok(())
        }
        "--import-tubehaus" => import_tubehaus(Path::new(arg.unwrap()), root, data),
        "--doctor" => {
            let hosts = local_addresses();
            let env = apps::Env {
                root,
                data,
                cfg,
                hosts: &hosts,
            };
            let spec = apps::tubehaus(&env, 8080).ok_or("TubeHaus is not in this folder")?;
            let st = hidden_command(&spec.program)
                .args(&spec.args)
                .arg("--doctor")
                .envs(spec.env.iter().map(|(a, b)| (a, b)))
                .current_dir(&spec.cwd)
                .status();
            st.map(|_| ()).map_err(|e| e.to_string())
        }
        _ => Err(format!("unknown command {c}")),
    }
}

/// takes over a TubeHaus Server folder's data (and its settings, appended to homesuite.env)
fn import_tubehaus(from: &Path, root: &Path, data: &Path) -> Result<(), String> {
    let src = if from.join("data").is_dir() {
        from.join("data")
    } else {
        from.to_path_buf()
    };
    if !src.is_dir() {
        return Err(format!("{}: no data folder there", from.display()));
    }
    let rd = std::fs::read_dir(&src).map_err(|e| e.to_string())?;
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if matches!(name.as_str(), "logs" | "caddy" | "chat" | "caddy-chat") {
            continue;
        }
        let to = if matches!(name.as_str(), "rss" | "files" | "manga" | "redlib") {
            data.join(&name)
        } else {
            data.join("tubehaus").join(&name)
        };
        if to.exists() {
            say!("import", "{} is there already: left as it is", to.display());
            continue;
        }
        copy_all(&e.path(), &to).map_err(|e| format!("{name}: {e}"))?;
        n += 1;
    }
    let env = from.join("tubehaus.env");
    if let Ok(text) = std::fs::read_to_string(&env) {
        let lines: Vec<&str> = text
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .collect();
        if !lines.is_empty() {
            let mut out = std::fs::read_to_string(root.join("homesuite.env")).unwrap_or_default();
            out.push_str("\n# ---- taken over from TubeHaus Server\n");
            for l in lines {
                out.push_str(l);
                out.push('\n');
            }
            std::fs::write(root.join("homesuite.env"), out).map_err(|e| e.to_string())?;
        }
    }
    say!("import", "done: {n} folders copied from {}", src.display());
    Ok(())
}

fn site_port(cfg: &Cfg) -> u16 {
    // TUBEHAUS_SITE as TubeHaus had it (":8080", "http://:8080"); a domain name is not served here
    let site = cfg.str("TUBEHAUS_SITE", ":8080");
    let s = site
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_start_matches("http://")
        .trim_end_matches('/');
    match s.rsplit_once(':').and_then(|(_, p)| p.parse().ok()) {
        Some(p) => p,
        None => {
            say!("launcher", "TUBEHAUS_SITE={site}: only a port (:8080) is served; for a domain use Tailscale or a tunnel. Using 8080.");
            8080
        }
    }
}

async fn serve(root: PathBuf, data: PathBuf, cfg: Cfg, args: Args) -> i32 {
    say!(
        "launcher",
        "HomeSuite Server {} for {}, folder {}",
        env!("CARGO_PKG_VERSION"),
        if cfg!(windows) { "Windows" } else { "Linux" },
        root.display()
    );
    let lan = cfg.on("HOMESUITE_LAN");
    let p = |k: &str, d: u16| cfg.port(k, d);
    let portal_port = p("PORTAL_PORT", 9400);
    if port_busy(portal_port) {
        say!("launcher", "port {portal_port} is already in use: is HomeSuite already running? (or change PORTAL_PORT in homesuite.env)");
        return 1;
    }
    let mut hosts = local_addresses();
    for h in cfg
        .str("HOMESUITE_HOSTS", "")
        .replace(',', " ")
        .split_whitespace()
    {
        if !hosts.contains(&h.to_lowercase()) {
            hosts.push(h.to_lowercase());
        }
    }
    if !lan {
        hosts = vec!["localhost".into(), "127.0.0.1".into()];
    }
    let ca = match tls::Ca::load_or_create(&data) {
        Ok(c) => c,
        Err(e) => {
            say!("launcher", "certificates: {e}");
            return 1;
        }
    };
    let ca_path = ca.root_pem_path.clone();
    let resolver = match tls::Resolver::new(ca, hosts.clone()) {
        Ok(r) => Arc::new(r),
        Err(e) => {
            say!("launcher", "certificates: {e}");
            return 1;
        }
    };
    let tls_cfg = tls::server_config(resolver);
    let any = |on_lan: bool, port: u16| {
        SocketAddr::new(
            if on_lan {
                IpAddr::V4(Ipv4Addr::UNSPECIFIED)
            } else {
                IpAddr::V4(Ipv4Addr::LOCALHOST)
            },
            port,
        )
    };

    let env = apps::Env {
        root: &root,
        data: &data,
        cfg: &cfg,
        hosts: &hosts,
    };
    let mut services: Vec<Arc<Service>> = vec![];
    let mut ports = serde_json::Map::new();
    let mut lines: Vec<String> = vec![];
    let shown = lan_ip(&hosts).unwrap_or_else(|| "localhost".into());
    let mut fatal = false;

    macro_rules! site {
        ($key:expr, $label:expr, $addr:expr, $tls:expr, $handler:expr, $scheme:expr) => {
            site!($key, $label, $addr, $tls, $handler, $scheme, None)
        };
        ($key:expr, $label:expr, $addr:expr, $tls:expr, $handler:expr, $scheme:expr, $sound:expr) => {{
            let addr: SocketAddr = $addr;
            match web::listen(addr, $tls, $handler, $sound).await {
                Ok(()) => {
                    ports.insert($key.into(), addr.port().into());
                    lines.push(format!(
                        "{}: {}://{}:{}",
                        $label,
                        $scheme,
                        shown,
                        addr.port()
                    ));
                }
                Err(e) => {
                    say!(
                        "launcher",
                        "port {} ({}) could not be opened: {e}",
                        addr.port(),
                        $label
                    );
                    ports.insert($key.into(), 0.into());
                }
            }
        }};
    }

    let pictures = pictures::Pictures::new(&cfg, env.bin("ffmpeg"), &data);
    let light = |inner: web::Handler, reader: Option<u16>| match &pictures {
        Some(p) => p.light(inner, reader),
        None => inner,
    };

    // ---- chat: always running (WhatsApp keeps arriving)
    match apps::chat(&env) {
        Some(chat) => {
            let mut svcs: Vec<Arc<Service>> = chat.specs.into_iter().map(Service::new).collect();
            let matrix = svcs[0].clone();
            let email = svcs.iter().find(|s| s.spec.name == "email").cloned();
            let asisten = svcs
                .iter()
                .find(|s| s.spec.name == "asisten")
                .map(|s| (s.clone(), chat.door.clone(), root.join("apps/asisten")));
            // its page is on the chat's address: the sign-in is the same
            if asisten.is_some() {
                ports.insert("asisten".into(), p("CHAT_PORT", 9401).into());
            }
            services.append(&mut svcs);
            let client = apps::gomuks(&env).map(Service::new);
            if let Some(c) = &client {
                services.push(c.clone());
            }
            site!(
                "chat",
                "Chat",
                any(lan, p("CHAT_PORT", 9401)),
                Some(tls_cfg.clone()),
                light(
                    sites::chat(matrix, client, email, asisten, chat.calls),
                    None
                ),
                "https",
                chat.calls.map(|port| port + 1)
            );
            if let Some(port) = chat.calls {
                let addr = any(lan, port);
                if let Err(e) = calls::relay(addr, port + 1).await {
                    say!(
                        "launcher",
                        "calls: UDP port {port} could not be opened: {e}"
                    );
                }
            }
            let _ = (chat.hs_port, chat.server_name);
        }
        None => {
            ports.insert("chat".into(), 0.into());
        }
    }
    // ---- office and PDF: files only, no program
    if cfg.on("OFFICE_ENABLE") && root.join("apps/office").is_dir() {
        site!(
            "office",
            "Office",
            any(lan, p("OFFICE_PORT", 9402)),
            Some(tls_cfg.clone()),
            line::with_line(sites::with_receive(sites::office(
                root.join("apps/office"),
                &data
            ))),
            "https"
        );
    } else {
        ports.insert("office".into(), 0.into());
    }
    if cfg.on("PDF_ENABLE") && root.join("apps/pdf").is_dir() {
        site!(
            "pdf",
            "PDF",
            any(lan, p("PDF_PORT", 9403)),
            Some(tls_cfg.clone()),
            sites::with_receive(sites::pdf(root.join("apps/pdf"))),
            "https"
        );
    } else {
        ports.insert("pdf".into(), 0.into());
    }
    // ---- search
    if let Some(spec) = apps::search(&env) {
        let s = Service::new(spec);
        services.push(s.clone());
        site!(
            "search",
            "Cari",
            any(lan, p("SEARCH_PORT", 9404)),
            Some(tls_cfg.clone()),
            light(sites::proxied(s, "https", true), None),
            "https"
        );
    } else {
        ports.insert("search".into(), 0.into());
    }
    let tube_port = site_port(&cfg);
    // ---- media player: files, plus ffmpeg for what browsers cannot play; YouTube (TubeHaus) when online
    if cfg.on("PLAYER_ENABLE") && root.join("apps/player").is_dir() {
        let m = Arc::new(media::Media {
            ffmpeg: env.bin("ffmpeg"),
            ffprobe: env.bin("ffprobe"),
            dir: data.join("player"),
            max_bytes: cfg.num("PLAYER_MAX_GB", 20) << 30,
            hardware: cfg.get("PLAYER_ENCODER") != Some("x264"),
            encoder: Default::default(),
            seen: Default::default(),
        });
        m.clean(true);
        site!(
            "player",
            "Pemutar",
            any(lan, p("PLAYER_PORT", 9406)),
            Some(tls_cfg.clone()),
            sites::with_tube(
                sites::with_receive(sites::player(root.join("apps/player"), m)),
                if cfg.on("TUBEHAUS_ENABLE") {
                    tube_port
                } else {
                    0
                }
            ),
            "https"
        );
    } else {
        ports.insert("player".into(), 0.into());
    }
    // ---- games: played on the device, kept on this PC
    if cfg.on("GAME_ENABLE") && root.join("apps/game").is_dir() {
        let more = cfg
            .str("GAMES_ROOT", "")
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect();
        site!(
            "game",
            "Game",
            any(lan, p("GAME_PORT", 9407)),
            Some(tls_cfg.clone()),
            sites::game(
                root.join("apps/game"),
                games::Games::new(data.join("games"), more)
            ),
            "https"
        );
    } else {
        ports.insert("game".into(), 0.into());
    }
    // ---- TubeHaus and its neighbours (plain http, on the ports they always had)
    if let Some(spec) = apps::tubehaus(&env, tube_port) {
        let s = Service::new(spec);
        services.push(s.clone());
        let auth = match cfg.str("TUBEHAUS_AUTH", "auto").to_lowercase().as_str() {
            "none" => sites::TubeAuth::None,
            "basic" => sites::TubeAuth::Basic {
                user: cfg.str("TUBEHAUS_USER", ""),
                hash: cfg.str("TUBEHAUS_PASSWORD_HASH", ""),
            },
            _ => sites::TubeAuth::Auto,
        };
        site!(
            "tube",
            "TubeHaus",
            any(cfg.on("TUBEHAUS_LAN"), tube_port),
            None,
            light(sites::tubehaus(root.join("tubehaus/web"), s, auth), None),
            "http"
        );
    } else {
        ports.insert("tube".into(), 0.into());
    }
    let reddit_port = p("REDLIB_PORT", 8484);
    if let Some(spec) = apps::redlib(&env) {
        let s = Service::new(spec);
        services.push(s.clone());
        site!(
            "reddit",
            "Reddit",
            any(cfg.on("REDLIB_LAN"), reddit_port),
            None,
            light(sites::proxied(s, "http", false), None),
            "http"
        );
    } else {
        ports.insert("reddit".into(), 0.into());
    }
    if let Some(spec) = apps::rss(&env, reddit_port) {
        let s = Service::new(spec);
        services.push(s.clone());
        site!(
            "rss",
            "RSS",
            any(cfg.on("RSS_LAN"), p("RSS_PORT", 7070)),
            None,
            sites::proxied(s, "http", false),
            "http"
        );
    } else {
        ports.insert("rss".into(), 0.into());
    }
    if let Some((spec, user, pw)) = apps::files(&env) {
        let s = Service::new(spec);
        services.push(s.clone());
        site!(
            "files",
            "Files",
            any(cfg.on("FILES_LAN"), p("FILES_PORT", 8585)),
            None,
            sites::files(sites::proxied(s, "http", false), root.join("apps/files")),
            "http"
        );
        if let Some(l) = lines.last_mut() {
            l.push_str(&format!("  (user {user}, password {pw})"));
        }
    } else {
        ports.insert("files".into(), 0.into());
    }
    if let Some(spec) = apps::manga(&env) {
        let manga_port = spec.port;
        let s = Service::new(spec);
        services.push(s.clone());
        site!(
            "manga",
            "Manga",
            any(cfg.on("MANGA_LAN"), p("MANGA_PORT", 4567)),
            None,
            light(sites::proxied(s, "http", false), Some(manga_port)),
            "http"
        );
    } else {
        ports.insert("manga".into(), 0.into());
    }

    // ---- backups
    let backup = Arc::new(backup::Backup::new(data.clone(), &cfg, &root));
    // ---- the start page (plain http, so a phone can fetch the certificate before trusting it), and
    // the same over https: the one HomeSuite app that opens files and links in the right app
    let home_port = p("PORTAL_HTTPS_PORT", 9408);
    ports.insert("home".into(), home_port.into());
    let portal = sites::portal(sites::Portal {
        dir: root.join("apps/portal"),
        ca: ca_path,
        ports_json: serde_json::Value::Object(ports.clone()).to_string(),
        backup: backup.clone(),
        services: services.clone(),
    });
    let portal = light(portal, None);
    if let Err(e) = web::listen(any(true, portal_port), None, portal.clone(), None).await {
        say!("launcher", "port {portal_port}: {e}");
        fatal = true;
    }
    match web::listen(any(true, home_port), Some(tls_cfg.clone()), portal, None).await {
        Ok(()) => say!(
            "launcher",
            "HomeSuite app (opens files and links): https://{shown}:{home_port}"
        ),
        Err(e) => say!("launcher", "port {home_port} (HomeSuite app): {e}"),
    }

    // ---- start the apps: the chat server, then gomuks and WhatsApp (both need it), then the rest
    let mut code = if fatal { 1 } else { 0 };
    let stage = |names: &[&str]| -> Vec<Arc<Service>> {
        services
            .iter()
            .filter(|s| names.contains(&s.spec.name.as_str()))
            .cloned()
            .collect()
    };
    const FIRST: [&[&str]; 2] = [&["matrix"], &["chat-web", "whatsapp"]];
    let rest: Vec<Arc<Service>> = services
        .iter()
        .filter(|s| {
            let n = s.spec.name.as_str();
            !FIRST.iter().any(|f| f.contains(&n))
        })
        .cloned()
        .collect();
    for group in [stage(FIRST[0]), stage(FIRST[1]), rest] {
        let starting: Vec<_> = group
            .into_iter()
            .map(|s| tokio::spawn(async move { (s.ensure_up().await, s) }))
            .collect();
        for t in starting {
            let Ok((up, s)) = t.await else { continue };
            if up {
                say!("launcher", "{} is ready", s.spec.label);
                continue;
            }
            say!(
                "launcher",
                "{} is not answering yet; see the [{}] lines above (also in data\\logs\\homesuite.log)",
                s.spec.label,
                s.spec.name
            );
            code = 1;
        }
    }
    if let Some(s) = services.iter().find(|s| s.spec.name == "manga").cloned() {
        let sign_in = cfg.get("MANGA_AUTH").map(String::from);
        std::thread::spawn(move || {
            moving::manga_library(s.spec.port, sign_in.as_deref(), &s.spec.cwd);
            moving::reader_defaults(s.spec.port, sign_in.as_deref(), &s.spec.cwd);
            moving::find_covers(s.spec.port, sign_in.as_deref(), &s.spec.cwd)
        });
    }
    // ---- backups, once everything is up (a missed one is made up at once)
    if cfg.on("BACKUP_ENABLE") && !args.exit_after_healthy {
        match backup::Plan::parse(
            &cfg.str("BACKUP_SCHEDULE", "daily"),
            &cfg.str("BACKUP_TIME", "03:00"),
        ) {
            Some(plan) => {
                say!(
                    "launcher",
                    "backup: {} to {}",
                    plan.describe(),
                    backup.dest.display()
                );
                backup.clone().schedule(services.clone(), plan);
            }
            None => say!(
                "launcher",
                "backup: only when asked (BACKUP_SCHEDULE={}): Backup.cmd or the start page",
                cfg.str("BACKUP_SCHEDULE", "")
            ),
        }
    }

    say!("launcher", "{}", "=".repeat(64));
    say!(
        "launcher",
        "HomeSuite is up. Start page: http://localhost:{portal_port}{}",
        if shown != "localhost" {
            format!("  (other devices: http://{shown}:{portal_port})")
        } else {
            String::new()
        }
    );
    for l in &lines {
        say!("launcher", "{l}");
    }
    // the laptop's Wi-Fi hotspot, also without internet (Hotspot.ps1 next to this program)
    if cfg!(windows) && cfg.on_or("HOTSPOT_AUTO", false) {
        let script = root.join("Hotspot.ps1");
        std::thread::spawn(move || {
            let ok = hidden_command("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&script)
                .arg("-Quiet")
                .output();
            match ok {
                Ok(o) => {
                    for l in String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                    {
                        say!("launcher", "{l}");
                    }
                }
                Err(e) => say!("launcher", "Hotspot: {e}"),
            }
        });
    }
    say!(
        "launcher",
        "Close this window (or press Ctrl+C) to stop everything."
    );
    say!("launcher", "{}", "=".repeat(64));

    if args.exit_after_healthy {
        for s in &services {
            s.shutdown().await;
        }
        return code;
    }
    if !args.no_browser && cfg.on("HOMESUITE_OPEN_BROWSER") {
        open_browser(&format!("http://localhost:{portal_port}"));
    }
    {
        let root = root.clone();
        std::thread::spawn(move || {
            precompress::run(
                &root,
                &[
                    // the small ones first: they are opened first, and Office takes minutes
                    "apps/portal",
                    "apps/asisten",
                    "apps/player",
                    "tubehaus/web",
                    "apps/game",
                    "apps/pdf",
                    "apps/office",
                ],
            )
        });
    }
    end_wanted().await;
    say!("launcher", "stopping");
    let all: Vec<_> = services
        .iter()
        .map(|s| {
            let s = s.clone();
            tokio::spawn(async move { s.shutdown().await })
        })
        .collect();
    for t in all {
        let _ = t.await;
    }
    let _ = Phase::Stopped;
    code
}

/// Ctrl+C, the window's X (Windows gives a program some five seconds then), or the computer going off
async fn end_wanted() {
    #[cfg(windows)]
    {
        use tokio::signal::windows;
        if let (Ok(mut x), Ok(mut off), Ok(mut out)) = (
            windows::ctrl_close(),
            windows::ctrl_shutdown(),
            windows::ctrl_logoff(),
        ) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = x.recv() => {}
                _ = off.recv() => {}
                _ = out.recv() => {}
            }
            return;
        }
    }
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    let _ = hidden_command("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}
