//! What each app runs: its program, settings files and environment.
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::proc::Spec;
use crate::say;
use crate::util::*;

pub struct Env<'a> {
    pub root: &'a Path,
    pub data: &'a Path,
    pub cfg: &'a Cfg,
    pub hosts: &'a [String],
}

impl Env<'_> {
    pub fn bin(&self, name: &str) -> PathBuf {
        self.root.join("bin").join(format!("{name}{EXE}"))
    }

    /// PATH with bin\ first, and a home, AppData and temp folder of the app's own inside data\home,
    /// so nothing an app writes lands in C:\Users (portable: the whole folder moves as one)
    pub fn base_env(&self, app: &str) -> Vec<(String, String)> {
        let path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ";" } else { ":" };
        let home = self.data.join("home").join(app);
        // TEMP, TMP and TMPDIR (and HOME, USERPROFILE) are one folder: made once
        let mut made = std::collections::HashSet::new();
        let mut mk = |rel: &str| {
            let p = if rel.is_empty() {
                home.clone()
            } else {
                home.join(rel)
            };
            if made.insert(rel.to_string()) {
                let _ = fs::create_dir_all(&p);
            }
            p.to_string_lossy().to_string()
        };
        // the bundled MinGit too: the search engine's "Add a repository" (git clone)
        let git = self.root.join("bin/git");
        let git_dirs = if git.is_dir() {
            format!(
                "{}{sep}{}{sep}",
                git.join("cmd").display(),
                git.join("usr/bin").display()
            )
        } else {
            String::new()
        };
        let mut v = vec![(
            "PATH".into(),
            format!("{}{sep}{git_dirs}{path}", self.root.join("bin").display()),
        )];
        for (k, rel) in [
            ("USERPROFILE", ""),
            ("HOME", ""),
            ("APPDATA", "AppData/Roaming"),
            ("LOCALAPPDATA", "AppData/Local"),
            ("TEMP", "Temp"),
            ("TMP", "Temp"),
            ("TMPDIR", "Temp"),
            ("XDG_CACHE_HOME", ".cache"),
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_DATA_HOME", ".local/share"),
        ] {
            v.push((k.into(), mk(rel)));
        }
        v
    }
}

fn os(v: &[&str]) -> Vec<OsString> {
    v.iter().map(OsString::from).collect()
}

fn mkdir(p: &Path) -> PathBuf {
    let _ = fs::create_dir_all(p);
    p.to_path_buf()
}

// ------------------------------------------------------------------------------------------- chat
pub struct Chat {
    pub specs: Vec<Spec>,
    pub hs_port: u16,
    pub server_name: String,
    /// where WhatsApp calls are made: this TCP port on this PC, and the page's sound by UDP
    pub calls: Option<u16>,
    /// the word that lets the launcher (and nothing else on this PC) into the assistant's page; empty: there is none
    pub door: String,
}

/// The chat server's database puts away every finished journal, up to a gigabyte of files of a few kilobytes: for
/// followers of the database, which there are none of. What is in them is in its tables. They made backups take
/// hours; so they go at the start, and once an hour those that came since.
pub fn clear_journals(hsdir: PathBuf) {
    let (archive, old) = (hsdir.join("archive"), hsdir.join("archive.old"));
    // the chat server starts right after this: moved away in one step, removed in the background
    let _ = fs::rename(&archive, &old);
    std::thread::spawn(move || {
        background_thread();
        let _ = fs::remove_dir_all(&old);
        loop {
            std::thread::sleep(Duration::from_secs(3600));
            for e in fs::read_dir(&archive).into_iter().flatten().flatten() {
                let age = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok());
                if age.is_some_and(|a| a > Duration::from_secs(3600)) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
    });
}

/// None = off
fn calls_port(cfg: &Cfg) -> Option<u16> {
    let p = cfg.port("CHAT_CALLS_PORT", 9419);
    (cfg.on("CHAT_CALLS_ENABLE") && cfg.on("CHAT_WHATSAPP_ENABLE") && p < u16::MAX).then_some(p)
}

/// Chat over Matrix: Tuwunel (homeserver) + the mautrix bridges (WhatsApp, Instagram), always running
pub fn chat(e: &Env) -> Option<Chat> {
    let cfg = e.cfg;
    let hs_exe = e.bin("tuwunel");
    if !cfg.on("CHAT_ENABLE") || !hs_exe.exists() {
        return None;
    }
    let hport = cfg.port("CHAT_HS_PORT", 9411);
    let bport = cfg.port("CHAT_BRIDGE_PORT", 9412);
    for (p, what) in [(hport, "CHAT_HS_PORT"), (bport, "CHAT_BRIDGE_PORT")] {
        if port_busy(p) {
            say!(
                "launcher",
                "port {p} is already in use: chat skipped; set {what} in homesuite.env"
            );
            return None;
        }
    }
    let cdir = mkdir(&e.data.join("chat"));
    let hsdir = mkdir(&cdir.join("homeserver"));
    let asdir = mkdir(&cdir.join("appservices"));
    clear_journals(hsdir.clone());

    let name_file = cdir.join("server_name.txt");
    let server_name = match fs::read_to_string(&name_file) {
        Ok(s) => {
            let s = s.trim().to_string();
            if cfg.get("CHAT_SERVER_NAME").is_some_and(|n| n != s) {
                say!(
                    "launcher",
                    "CHAT_SERVER_NAME is ignored: this chat server is already {s}"
                );
            }
            s
        }
        Err(_) => {
            let s = cfg
                .str("CHAT_SERVER_NAME", "home.lan")
                .trim()
                .to_lowercase();
            let ok = regex_lite::Regex::new(r"^[a-z0-9.-]+(:\d+)?$")
                .unwrap()
                .is_match(&s);
            if !ok {
                say!(
                    "launcher",
                    "CHAT_SERVER_NAME {s:?} is not a valid name: chat skipped"
                );
                return None;
            }
            let _ = fs::write(&name_file, format!("{s}\n"));
            s
        }
    };
    let token = cfg
        .get("CHAT_REGISTRATION_TOKEN")
        .map(|s| s.to_string())
        .unwrap_or_else(|| secret_file(&cdir.join("registration-token.txt"), 18));
    let registration = cfg.on("CHAT_REGISTRATION");

    // the bridges: WhatsApp, and the others when their program is there
    let backfill = cfg.num("CHAT_BACKFILL", 50);
    let mut bridges: Vec<Spec> = vec![];
    let mut bots: Vec<String> = vec![];
    for b in BRIDGES {
        let exe = e.bin(b.exe);
        if !exe.exists() || !cfg.on(&format!("CHAT_{}_ENABLE", b.key)) {
            continue;
        }
        let port = if b.key == "WHATSAPP" {
            bport
        } else {
            cfg.port(&format!("CHAT_{}_PORT", b.key), b.port)
        };
        if b.key != "WHATSAPP" && port_busy(port) {
            say!(
                "launcher",
                "port {port} is already in use: {} skipped; set CHAT_{}_PORT in homesuite.env",
                b.label,
                b.key
            );
            continue;
        }
        let network = match (b.network)(cfg) {
            Ok(n) => n,
            Err(why) => {
                say!("launcher", "{} skipped: {why}", b.label);
                continue;
            }
        };
        let dir = mkdir(&cdir.join(b.dir));
        if let Some(spec) = bridge(
            b,
            &exe,
            &dir,
            &asdir,
            &network,
            &server_name,
            hport,
            port,
            backfill,
            e,
        ) {
            bridges.push(spec);
            bots.push(format!("@{}:{server_name} ({})", b.bot, b.login));
        }
    }

    if let Some(spec) = email(e, &cdir, &asdir, &server_name, hport) {
        bridges.push(spec);
        bots.push(format!(
            "@emailbot:{server_name} (login, for Gmail and Yahoo)"
        ));
    }

    let mut door = String::new();
    if let Some((spec, word)) = asisten(e, &asdir, &server_name, hport) {
        bridges.push(spec);
        door = word;
        bots.push(format!("@asisten:{server_name} (the assistant)"));
    }

    let hs_cfg = cdir.join("tuwunel.toml");
    let cache_mb = cfg.num("CHAT_CACHE_MB", 64);
    // the largest file that a chat takes; the server itself refuses to start with less than 10
    let file_mb = cfg.num("CHAT_MAX_UPLOAD_MB", 100).clamp(10, 2000);
    let _ = fs::write(
        &hs_cfg,
        format!(
            "# made by HomeSuite-Server.exe at every start; put changes in tuwunel-extra.toml next to it\n[global]\nserver_name = {}\n\
             database_path = {}\nappservice_dir = {}\n\n[global.http]\nmax_request_size = \"{file_mb} MiB\"\n\n[global.http.listen]\naddress = [\"127.0.0.1\"]\nport = {hport}\n\n\
             [global.federation]\nenable = false\n\n[global.registration]\nenable = {registration}\ntoken = {}\ndisplayname_suffix = \"\"\n\n\
             [global.encryption]\nallow = false\n\n[global.presence]\nallow_local = false\nallow_incoming = false\nallow_outgoing = false\n\n\
             [global.media.url_preview]\ndomain_explicit_allowlist = []\n\n[global.cache]\ncapacity_modifier = 0.25\n\n\
             [global.rocksdb]\ncache_capacity_mb = {cache_mb}\nwrite_buffer_capacity_mb = 16\ndirect_io = false\n\n\
             [global.logging]\nfilter = \"info\"\ncolors = false\n",
            toml_str(&server_name),
            toml_str(&hsdir.to_string_lossy()),
            toml_str(&asdir.to_string_lossy()),
            toml_str(&token)
        ),
    );
    let mut args: Vec<OsString> = vec!["-c".into(), hs_cfg.into()];
    let extra = cdir.join("tuwunel-extra.toml");
    if extra.exists() {
        args.extend(["-c".into(), extra.into()]);
    }
    let mut env = e.base_env("chat");
    env.push(("RUST_LOG_STYLE".into(), "never".into()));
    let mut specs = vec![Spec {
        name: "matrix".into(),
        label: "Chat server".into(),
        program: hs_exe,
        args,
        env: env.clone(),
        cwd: cdir.clone(),
        port: hport,
        health: Some("/_matrix/client/versions".into()),
        start_timeout: Duration::from_secs(120),
        prepare: None,
        stop: None,
    }];
    specs.extend(bridges);
    say!(
        "launcher",
        "chat: sign up as @<name>:{server_name}; {}",
        if registration {
            format!("sign-up token: {token}")
        } else {
            "sign-up is off (CHAT_REGISTRATION=0)".into()
        }
    );
    for b in &bots {
        say!("launcher", "chat: message {b}");
    }
    Some(Chat {
        specs,
        hs_port: hport,
        server_name,
        calls: calls_port(cfg),
        door,
    })
}

/// A mautrix bridge (all built on mautrix-go's bridgev2, so their settings files look alike)
pub struct Bridge {
    /// for homesuite.env: CHAT_<key>_ENABLE, CHAT_<key>_PORT
    key: &'static str,
    label: &'static str,
    exe: &'static str,
    /// its folder in data\chat, and its database's name
    dir: &'static str,
    port: u16,
    bot: &'static str,
    /// what to send the bot (for the console)
    login: &'static str,
    /// its own "network:" settings, kept up to date at each start
    network: NetworkFn,
}

type NetworkFn = fn(&Cfg) -> Result<Vec<(String, String)>, String>;

fn no_network(_: &Cfg) -> Result<Vec<(String, String)>, String> {
    Ok(vec![])
}

pub const BRIDGES: &[Bridge] = &[
    Bridge {
        key: "WHATSAPP",
        label: "WhatsApp bridge",
        exe: "mautrix-whatsapp",
        dir: "whatsapp",
        port: 9412,
        bot: "whatsappbot",
        login: "login qr, then scan it in WhatsApp > Linked devices",
        network: no_network,
    },
    Bridge {
        key: "INSTAGRAM",
        label: "Instagram bridge",
        exe: "mautrix-instagram",
        dir: "instagram",
        port: 9417,
        bot: "instagrambot",
        login: "login android, with your username and password",
        network: no_network,
    },
];

/// Copies as_token and hs_token from a bridge's registration into its settings (under appservice:)
/// when the settings do not have them yet
fn sync_tokens(conf: &Path, reg: &Path) {
    let (Ok(c), Ok(r)) = (fs::read_to_string(conf), fs::read_to_string(reg)) else {
        return;
    };
    let tok = |k: &str| {
        r.lines()
            .find_map(|l| l.strip_prefix(k))
            .map(|v| v.trim().trim_matches('"').to_string())
            .filter(|v| !v.is_empty())
    };
    let (Some(at), Some(ht)) = (tok("as_token:"), tok("hs_token:")) else {
        return;
    };
    if c.contains(&at) {
        return;
    }
    let mut lines: Vec<String> = c
        .lines()
        .filter(|l| !(l.starts_with("    as_token:") || l.starts_with("    hs_token:")))
        .map(String::from)
        .collect();
    let Some(i) = lines.iter().position(|l| l.trim_end() == "appservice:") else {
        return;
    };
    lines.insert(i + 1, format!("    hs_token: {ht}"));
    lines.insert(i + 1, format!("    as_token: {at}"));
    let _ = fs::write(conf, lines.join("\n") + "\n");
}

/// Is this the light test version, installed beside the usual one?
pub fn is_light(root: &Path) -> bool {
    fs::read_to_string(root.join("VERSIONS.txt"))
        .is_ok_and(|t| t.lines().next().is_some_and(|l| l.contains("-ringan")))
}

/// The light version works with a copy of the usual one's data. Its WhatsApp link must not be a copy too: two programs
/// that write under one link confuse its keys, and WhatsApp drops both. So the first time with data from elsewhere the link
/// is taken out of the copy; the chats stay, and WhatsApp is linked again as a device of its own.
fn own_link(py: &Path, dir: &Path) -> Result<(), String> {
    let mark = dir.join("ringan.txt");
    if mark.exists() {
        return Ok(());
    }
    let db = dir.join("whatsapp.db");
    if db.exists() {
        const TAKE_OUT: &str = "import sqlite3,sys\nc=sqlite3.connect(sys.argv[1],timeout=20)\nc.execute('PRAGMA foreign_keys=ON')\nif c.execute(\"SELECT 1 FROM sqlite_master WHERE name='whatsmeow_device'\").fetchone(): c.execute('DELETE FROM whatsmeow_device')\nc.commit()\nc.close()";
        let out = hidden_command(py)
            .args(["-c", TAKE_OUT])
            .arg(&db)
            .output()
            .map_err(|e| format!("the WhatsApp link could not be taken out: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "the WhatsApp link could not be taken out: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        say!(
            "launcher",
            "WhatsApp: link it again in this version (it is a device of its own)"
        );
    }
    fs::write(&mark, "WhatsApp di versi ringan ini ditautkan sendiri.\n").map_err(|e| e.to_string())
}

/// One bridge's settings (made once; the bridge fills in every default), its registration with
/// the chat server, and how it runs
#[allow(clippy::too_many_arguments)]
fn bridge(
    b: &Bridge,
    exe: &Path,
    dir: &Path,
    asdir: &Path,
    network: &[(String, String)],
    server_name: &str,
    hport: u16,
    port: u16,
    backfill: u64,
    e: &Env,
) -> Option<Spec> {
    let conf = dir.join("config.yaml");
    let reg = asdir.join(format!("{}.yaml", b.dir));
    let sn = yaml_str(server_name);
    if !conf.exists() {
        let mut net = String::new();
        if !network.is_empty() {
            net.push_str("network:\n");
            for (k, v) in network {
                net.push_str(&format!("    {k}: {v}\n"));
            }
        }
        let _ = fs::write(
            &conf,
            format!(
                "{net}homeserver:\n    address: http://127.0.0.1:{hport}\n    domain: {sn}\nappservice:\n    address: http://127.0.0.1:{port}\n    hostname: 127.0.0.1\n    port: {port}\n\
                 database:\n    type: sqlite3-fk-wal\n    uri: file:{}.db?_txlock=immediate\nbridge:\n    permissions:\n        {sn}: user\n\
                 # rooms stay unencrypted on your own server: the web app only shows them, and search works\n\
                 encryption:\n    allow: false\nbackfill:\n    enabled: {}\n    max_initial_messages: {backfill}\n    max_catchup_messages: 500\n\
                 logging:\n    min_level: info\n    writers:\n        - type: stdout\n          format: pretty\n",
                b.dir,
                backfill > 0
            ),
        );
    }
    if let Ok(t) = fs::read_to_string(&conf) {
        let mut text = t.clone();
        // every person on this server links their own account; nobody manages another's (user, not admin)
        text = text.replace(
            &format!("    permissions:\n        {sn}: admin\n"),
            &format!("    permissions:\n        {sn}: user\n"),
        );
        // the "network:" values HomeSuite owns (Telegram's app id) follow homesuite.env
        if !network.is_empty() {
            let mut lines: Vec<String> = text.split('\n').map(|s| s.to_string()).collect();
            if let Some(start) = lines.iter().position(|l| l.trim_end() == "network:") {
                let end = (start + 1..lines.len())
                    .find(|&n| {
                        let l = &lines[n];
                        !l.is_empty() && !l.starts_with(' ') && !l.starts_with('#')
                    })
                    .unwrap_or(lines.len());
                for (k, v) in network {
                    let key = format!("    {k}:");
                    if let Some(l) = lines[start + 1..end]
                        .iter_mut()
                        .find(|l| l.starts_with(&key))
                    {
                        *l = format!("    {k}: {v}");
                    }
                }
                text = lines.join("\n");
            }
        }
        if text != t {
            let _ = fs::write(&conf, text);
        }
    }
    if !reg.exists() {
        let ok = hidden_command(exe)
            .args([
                OsString::from("-g"),
                "-c".into(),
                conf.clone().into(),
                "-r".into(),
                reg.clone().into(),
            ])
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok || !reg.exists() {
            say!(
                "launcher",
                "{} could not make its registration: skipped",
                b.exe
            );
            return None;
        }
    }
    // the bridge reads its tokens from its own settings: some versions write only the registration
    // with -g, so the settings get the registration's tokens when they lack them
    sync_tokens(&conf, &reg);
    // double puppeting: chats join your account by themselves, and what you send from the phone
    // shows as yours
    if let Err(err) = double_puppet(asdir, &conf, server_name) {
        say!(
            "launcher",
            "{}: double puppeting not set up ({err}); accept its chats as invites instead",
            b.label
        );
    }
    let mut env = e.base_env("chat");
    env.push(("RUST_LOG_STYLE".into(), "never".into()));
    if let (true, Some(p)) = (b.key == "WHATSAPP", calls_port(e.cfg)) {
        env.push(("HOMESUITE_CALLS".into(), format!("127.0.0.1:{p}")));
        env.push(("HOMESUITE_CALLS_SOUND".into(), (p + 1).to_string()));
        if e.cfg.get("HOMESUITE_CALLS_DEBUG") == Some("1") {
            env.push(("HOMESUITE_CALLS_DEBUG".into(), "1".into()));
        }
    }
    Some(Spec {
        name: b.dir.into(),
        label: b.label.into(),
        program: exe.to_path_buf(),
        args: vec![
            "-c".into(),
            conf.into(),
            "-r".into(),
            reg.into(),
            "--no-update".into(),
        ],
        env,
        cwd: dir.to_path_buf(),
        port,
        health: None,
        start_timeout: Duration::from_secs(120),
        prepare: (b.key == "WHATSAPP" && is_light(e.root)).then(|| {
            let (py, dir) = (python(e), dir.to_path_buf());
            Box::new(move || own_link(&py, &dir))
                as Box<dyn Fn() -> Result<(), String> + Send + Sync>
        }),
        stop: None,
    })
}

/// Gmail, Yahoo and other mail in the chat (src/email): this program again, as a process of its own
fn email(e: &Env, cdir: &Path, asdir: &Path, server_name: &str, hport: u16) -> Option<Spec> {
    if !e.cfg.on("CHAT_EMAIL_ENABLE") {
        return None;
    }
    let port = e.cfg.port("CHAT_EMAIL_PORT", 9418);
    if port_busy(port) {
        say!("launcher", "port {port} is already in use: email in the chat skipped; set CHAT_EMAIL_PORT in homesuite.env");
        return None;
    }
    let program = std::env::current_exe().ok()?;
    let reg = asdir.join("email.yaml");
    // its tokens stay, the rest follows the settings
    let old = |k: &str| crate::email::token(&reg, k).unwrap_or_else(|| random_token(32));
    let re = server_name.replace('.', "\\.");
    let text = format!(
        "id: email\nurl: http://127.0.0.1:{port}\nas_token: {}\nhs_token: {}\nsender_localpart: emailbot\n\
         rate_limited: false\nreceive_ephemeral: true\nde.sorunome.msc2409.push_ephemeral: true\nnamespaces:\n    users:\n\
         \x20       - regex: '^@emailbot:{re}$'\n          exclusive: true\n        - regex: '^@email_.*:{re}$'\n          exclusive: true\n",
        old("as_token"),
        old("hs_token")
    );
    if fs::read_to_string(&reg).ok().as_deref() != Some(text.as_str()) {
        fs::write(&reg, text).ok()?;
    }
    if let Err(err) = puppet_token(asdir, server_name) {
        say!(
            "launcher",
            "email: double puppeting not set up ({err}); accept its chats as invites instead"
        );
    }
    Some(Spec {
        name: "email".into(),
        label: "Email in the chat".into(),
        program,
        args: vec![
            "--email".into(),
            cdir.into(),
            port.to_string().into(),
            hport.to_string().into(),
        ],
        env: vec![],
        cwd: cdir.to_path_buf(),
        port,
        health: Some("/hs-email/health".into()),
        start_timeout: Duration::from_secs(60),
        prepare: None,
        stop: None,
    })
}

/// The assistant (src/asisten): this program again, with a model on this PC. Its page is let through by the launcher
/// only, with a word that is new at every start
fn asisten(e: &Env, asdir: &Path, server_name: &str, hport: u16) -> Option<(Spec, String)> {
    if !e.cfg.on("ASISTEN_ENABLE") {
        return None;
    }
    let port = e.cfg.port("ASISTEN_INTERNAL_PORT", 9416);
    let engine = e.cfg.port("ASISTEN_ENGINE_PORT", 9427);
    for (p, what) in [
        (port, "ASISTEN_INTERNAL_PORT"),
        (engine, "ASISTEN_ENGINE_PORT"),
        // the next one is for hearing voice messages
        (engine + 1, "ASISTEN_ENGINE_PORT"),
    ] {
        if port_busy(p) {
            say!(
                "launcher",
                "port {p} is already in use: the assistant skipped; set {what} in homesuite.env"
            );
            return None;
        }
    }
    let program = std::env::current_exe().ok()?;
    let reg = asdir.join("asisten.yaml");
    let old = |k: &str| crate::email::token(&reg, k).unwrap_or_else(|| random_token(32));
    let re = server_name.replace('.', "\\.");
    let text = format!(
        "id: asisten\nurl: http://127.0.0.1:{port}\nas_token: {}\nhs_token: {}\nsender_localpart: asisten\n\
         rate_limited: false\nnamespaces:\n    users:\n        - regex: '^@asisten:{re}$'\n          exclusive: true\n",
        old("as_token"),
        old("hs_token")
    );
    if fs::read_to_string(&reg).ok().as_deref() != Some(text.as_str()) {
        fs::write(&reg, text).ok()?;
    }
    if let Err(err) = puppet_token(asdir, server_name) {
        say!(
            "launcher",
            "the assistant cannot read the chats: double puppeting not set up ({err})"
        );
    }
    let door = random_token(32);
    let dir = mkdir(&e.data.join("asisten"));
    Some((
        Spec {
            name: "asisten".into(),
            label: "Asisten".into(),
            program,
            args: vec![
                "--asisten".into(),
                e.root.into(),
                e.data.into(),
                port.to_string().into(),
                hport.to_string().into(),
                e.cfg.port("SEARCH_INTERNAL_PORT", 9414).to_string().into(),
                engine.to_string().into(),
            ],
            env: {
                use crate::asisten::news;
                let mut l = vec![(crate::asisten::page::DOOR.into(), door.clone())];
                if rss(e, 0).is_some() {
                    l.push((
                        news::RSS.into(),
                        e.cfg.port("RSS_INTERNAL_PORT", 9422).to_string(),
                    ));
                    l.push((news::RSS_AUTH.into(), e.cfg.str("RSS_AUTH", "")));
                }
                if redlib(e).is_some() {
                    l.push((
                        news::REDDIT.into(),
                        e.cfg.port("REDLIB_INTERNAL_PORT", 9421).to_string(),
                    ));
                }
                l
            },
            cwd: dir,
            port,
            health: Some("/sehat".into()),
            start_timeout: Duration::from_secs(60),
            prepare: None,
            stop: None,
        },
        door,
    ))
}

/// the token with which a bridge acts as the person on this server (made once)
fn puppet_token(asdir: &Path, server_name: &str) -> Result<String, String> {
    let dp_reg = asdir.join("doublepuppet.yaml");
    if !dp_reg.exists() {
        let re = server_name.replace('.', "\\.");
        fs::write(
            &dp_reg,
            format!(
                "id: doublepuppet\nurl:\nas_token: {}\nhs_token: {}\nsender_localpart: {}\nrate_limited: false\nnamespaces:\n    users:\n        - regex: '@.*:{re}'\n          exclusive: false\n",
                random_token(32),
                random_token(32),
                random_token(12).to_lowercase().replace(['-', '_'], "x")
            ),
        )
        .map_err(|e| e.to_string())?;
    }
    crate::email::token(&dp_reg, "as_token").ok_or("no as_token".into())
}

fn double_puppet(asdir: &Path, wa_cfg: &Path, server_name: &str) -> Result<(), String> {
    let tok = puppet_token(asdir, server_name)?;
    let want = format!("as_token:{tok}");
    let text = fs::read_to_string(wa_cfg).map_err(|e| e.to_string())?;
    if text.contains(&want) {
        return Ok(());
    }
    let mut lines: Vec<String> = text.split('\n').map(|s| s.to_string()).collect();
    let start = lines
        .iter()
        .position(|l| l.trim_end() == "double_puppet:")
        .ok_or("no double_puppet section")?;
    let sec = (start + 1..lines.len())
        .find(|&i| lines[i].trim_end() == "    secrets:")
        .ok_or("no secrets")?;
    let mut end = sec + 1;
    while end < lines.len() && (lines[end].starts_with("        ") || lines[end].trim().is_empty())
    {
        end += 1;
    }
    lines.splice(
        sec + 1..end,
        [
            format!("        {}: {}", yaml_str(server_name), yaml_str(&want)),
            String::new(),
        ],
    );
    fs::write(wa_cfg, lines.join("\n")).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------------------------------- search
pub fn search(e: &Env) -> Option<Spec> {
    let bun = e.bin("bun");
    let app = e.root.join("apps/search");
    if !e.cfg.on("SEARCH_ENABLE") || !bun.exists() || !app.is_dir() {
        return None;
    }
    let port = e.cfg.port("SEARCH_INTERNAL_PORT", 9414);
    let sdir = mkdir(&e.data.join("search"));
    let pw = e
        .cfg
        .get("SEARCH_SETTINGS_PASSWORD")
        .map(|s| s.to_string())
        .unwrap_or_else(|| secret_file(&sdir.join("settings-password.txt"), 12));
    let mut env = e.base_env("search");
    for (k, v) in [
        ("DEGOOG_PORT", port.to_string()),
        ("DEGOOG_BIND_ADDRESS", "127.0.0.1".into()),
        ("DEGOOG_DATA_DIR", sdir.to_string_lossy().into()),
        ("DEGOOG_SETTINGS_PASSWORDS", pw.clone()),
        (
            "DEGOOG_DEFAULT_SEARCH_LANGUAGE",
            e.cfg.str("SEARCH_LANGUAGE", "id"),
        ),
        ("NODE_ENV", "production".into()),
        ("NO_COLOR", "1".into()),
        (
            "BUN_RUNTIME_TRANSPILER_CACHE_PATH",
            sdir.join("cache").to_string_lossy().into(),
        ),
    ] {
        env.push((k.into(), v));
    }
    for (k, v) in &e.cfg.map {
        if k.starts_with("DEGOOG_") {
            env.push((k.clone(), v.clone()));
        }
    }
    // HomeSuite's plugin (always the bundled one) and the engines for Google's results (once: then they are yours)
    let seed = app.join("homesuite-seed");
    if seed.is_dir() {
        if let Ok(rd) = fs::read_dir(seed.join("engines")) {
            for d in rd.flatten() {
                let to = sdir.join("engines").join(d.file_name());
                if !to.exists() {
                    let _ = copy_all(&d.path(), &to);
                }
            }
        }
        let plugin = sdir.join("plugins").join("homesuite");
        let _ = fs::remove_dir_all(&plugin);
        let _ = copy_all(&seed.join("plugins").join("homesuite"), &plugin);
        let tube = e.cfg.str("TUBEHAUS_SITE", ":8080");
        let tube_port: u16 = tube
            .rsplit(':')
            .next()
            .and_then(|p| p.trim_matches('/').parse().ok())
            .unwrap_or(8080);
        let config = serde_json::json!({
            "redirect": e.cfg.on("SEARCH_REDIRECT"),
            "youtube": e.cfg.str("SEARCH_YOUTUBE_URL", ""),
            "reddit": e.cfg.str("SEARCH_REDDIT_URL", ""),
            "manga": e.cfg.str("SEARCH_MANGA_URL", ""),
            "tubePort": tube_port,
            "redditPort": e.cfg.port("REDLIB_PORT", 8484),
            "mangaPort": e.cfg.port("MANGA_PORT", 4567),
        });
        let _ = fs::write(plugin.join("config.json"), config.to_string());
    }
    say!(
        "launcher",
        "search: settings page /settings, password: {pw}"
    );
    Some(Spec {
        name: "search".into(),
        label: "Cari".into(),
        program: bun,
        args: os(&["run", "src/server/index.ts"]),
        env,
        cwd: app,
        port,
        health: Some("/readyz".into()),
        start_timeout: Duration::from_secs(90),
        prepare: None,
        stop: None,
    })
}

// ------------------------------------------------------------------------------------------- tubehaus
/// upstream's .env names, mapped to what the TubeHaus server reads
const COMPOSE_MAP: &[(&str, &str)] = &[
    ("TUBEHAUS_PREFETCH", "HT_VID_PREFETCH"),
    ("TUBEHAUS_PUBLIC", "HT_PUBLIC_MODE"),
    ("TUBEHAUS_MAX_ACCOUNTS", "HT_MAX_ACCOUNTS"),
    ("TUBEHAUS_GUESTS", "HT_GUESTS"),
    ("TUBEHAUS_SAVED_MAX_GB", "HT_SAVED_MAX_GB"),
    ("TUBEHAUS_SUB_LANG", "HT_SUB_LANG"),
    ("TUBEHAUS_CAPTION_LANG", "HT_WHISPER_LANG"),
    ("TUBEHAUS_OIDC_ISSUER", "HT_OIDC_ISSUER"),
    ("TUBEHAUS_OIDC_CLIENT_ID", "HT_OIDC_CLIENT_ID"),
    ("TUBEHAUS_OIDC_CLIENT_SECRET", "HT_OIDC_CLIENT_SECRET"),
    ("TUBEHAUS_OIDC_NAME", "HT_OIDC_NAME"),
    ("TUBEHAUS_OIDC_ONLY", "HT_OIDC_ONLY"),
    ("TUBEHAUS_MAX_VIEWERS", "HT_MAX_VIEWERS"),
    ("TUBEHAUS_MAX_HEIGHT", "HT_MAX_HEIGHT"),
    ("TUBEHAUS_MAX_FPS", "HT_MAX_FPS"),
    ("TUBEHAUS_RATE_PER_MIN", "HT_RATE_PER_MIN"),
    ("TUBEHAUS_NAME", "HT_NAME"),
    ("TUBEHAUS_LINKS", "HT_LINKS"),
    ("TUBEHAUS_URL", "HT_PUBLIC_URL"),
];

pub fn python(e: &Env) -> PathBuf {
    e.root.join("python").join(format!("python{EXE}"))
}

/// the TubeHaus server (Python), behind the TubeHaus site
pub fn tubehaus(e: &Env, public_port: u16) -> Option<Spec> {
    let cfg = e.cfg;
    let script = e.root.join("tubehaus/server/tubehaus_server.py");
    let mut py = python(e);
    if !cfg.on("TUBEHAUS_ENABLE") || !script.exists() {
        return None;
    }
    if !py.exists() {
        py = PathBuf::from(if cfg!(windows) { "python" } else { "python3" });
    }
    let port = cfg.port("TUBEHAUS_SERVER_PORT", 3010);
    let state = mkdir(&e.data.join("tubehaus"));
    let mut env = e.base_env("tubehaus");
    for (k, v) in &cfg.map {
        if k.starts_with("HT_") {
            env.push((k.clone(), v.clone()));
        }
    }
    for (k, ht) in COMPOSE_MAP {
        if let (Some(v), None) = (cfg.get(k), cfg.get(ht)) {
            env.push((ht.to_string(), v.to_string()));
        }
    }
    env.push(("HT_SITE".into(), format!(":{public_port}")));
    if cfg.get("HT_WARP") == Some("1") {
        // Cloudflare WARP for Windows in proxy mode on port 40000
        env.push(("HT_YT_PROXY".into(), "127.0.0.1:40000".into()));
        env.push(("HT_WARP_ROTATE".into(), "1".into()));
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        let p = env[0].1.clone();
        env[0].1 = format!("{p};{pf}\\Cloudflare\\Cloudflare WARP");
    } else {
        env.push(("HT_YT_PROXY".into(), cfg.str("HT_PROXY", "")));
        env.push(("HT_WARP_ROTATE".into(), "0".into()));
    }
    let dl = cfg
        .get("HT_DOWNLOAD_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| state.join("dl"));
    mkdir(&dl);
    for (k, v) in [
        ("HT_BIND", "127.0.0.1".to_string()),
        ("HT_PORT", port.to_string()),
        ("HT_STATE", state.to_string_lossy().into()),
        ("HT_DOWNLOAD_DIR", dl.to_string_lossy().into()),
        ("PYTHONUTF8", "1".into()),
        ("PYTHONIOENCODING", "utf-8".into()),
        ("PYTHONUNBUFFERED", "1".into()),
    ] {
        env.push((k.into(), v));
    }
    // yt-dlp runs from this same Python (no second Python unpacked on every call); its JavaScript
    // challenges and the SABR helper run on bun (the search engine's runtime), so no deno is needed
    let bun = e.bin("bun");
    let deno = e.bin("deno");
    let js = if deno.exists() { deno } else { bun };
    if js.exists() {
        let js = js.to_string_lossy().to_string();
        if cfg.get("HT_DENO").is_none() {
            env.push(("HT_DENO".into(), js.clone()));
        }
        if cfg.get("HT_JS").is_none() {
            env.push(("HT_JS".into(), js.clone()));
        }
        if cfg.get("HT_YTDLP").is_none() && py.is_absolute() {
            let rt = if js.to_lowercase().contains("deno") {
                "deno"
            } else {
                "bun"
            };
            let cmd = serde_json::json!([
                py.to_string_lossy(),
                "-m",
                "yt_dlp",
                "--js-runtimes",
                format!("{rt}:{js}")
            ]);
            env.push(("HT_YTDLP".into(), py.to_string_lossy().into()));
            env.push(("HT_YTDLP_CMD".into(), cmd.to_string()));
        }
    }
    // the SABR helper makes its tokens by itself (240 MB), not in a hidden Chrome that stays open (630 MB)
    if cfg.get("HT_SABR_CHROME").is_none() {
        env.push(("HT_SABR_CHROME".into(), String::new()));
    }
    let wdir = e.root.join("bin/whisper");
    let (wbin, wmodel) = (
        wdir.join(format!("whisper-cli{EXE}")),
        wdir.join("ggml-base-q5_1.bin"),
    );
    if wbin.exists() && wmodel.exists() && cfg.get("HT_WHISPER_BIN").is_none() {
        env.push(("HT_WHISPER_BIN".into(), wbin.to_string_lossy().into()));
        env.push(("HT_WHISPER_MODEL".into(), wmodel.to_string_lossy().into()));
    }
    Some(Spec {
        name: "tubehaus".into(),
        label: "TubeHaus".into(),
        program: py,
        args: vec![script.into()],
        env,
        cwd: e.root.join("tubehaus"),
        port,
        health: Some("/api/p/health".into()),
        start_timeout: Duration::from_secs(90),
        prepare: None,
        stop: None,
    })
}

/// What gomuks writes down: at its own setting (debug) every request it makes, with the text of each message sent.
const QUIET_LOG: &str =
    "logging:\n    min_level: info\n    writers:\n        - type: stdout\n          format: pretty\n";

/// before 0.8.7 its log held those texts, in a file of its own and in HomeSuite's
fn quiet_log(conf: &Path, dir: &Path) {
    let Ok(s) = fs::read_to_string(conf) else {
        return;
    };
    let quiet = without_debug(&s);
    if quiet != s && fs::write(conf, quiet).is_ok() {
        let _ = fs::remove_dir_all(dir.join("logs"));
        forget_log();
    }
}

/// the settings with [`QUIET_LOG`] in place of a "logging" part that asks for debug
fn without_debug(conf: &str) -> String {
    let mut out = String::new();
    let mut part = String::new();
    let mut inside = false;
    let finish = |part: &mut String, out: &mut String| {
        out.push_str(if part.contains("min_level: debug") {
            QUIET_LOG
        } else {
            part.as_str()
        });
        part.clear();
    };
    for line in conf.split_inclusive('\n') {
        if !line.starts_with([' ', '\t', '\r', '\n']) {
            if inside {
                finish(&mut part, &mut out);
            }
            inside = line.trim_end() == "logging:";
        }
        if inside {
            part.push_str(line);
        } else {
            out.push_str(line);
        }
    }
    if inside {
        finish(&mut part, &mut out);
    }
    out
}

#[cfg(test)]
mod chat_logs {
    #[test]
    fn gomuks_writes_no_messages_down() {
        let before = "web:\n    username: a\nlogging:\n    writers:\n        - type: stdout\n        - type: file\n    \
                      min_level: debug\npush:\n    x: 1\n";
        let after = super::without_debug(before);
        assert_eq!(
            after,
            format!(
                "web:\n    username: a\n{}push:\n    x: 1\n",
                super::QUIET_LOG
            )
        );
        assert_eq!(super::without_debug(&after), after);
        // at the end of the file, and one that was chosen by hand
        assert!(super::without_debug("a: 1\nlogging:\n    min_level: debug")
            .ends_with(super::QUIET_LOG));
        let own = "logging:\n    min_level: warn\nb: 2\n";
        assert_eq!(super::without_debug(own), own);
    }
}

// ------------------------------------------------------------------------------------------- reddit, rss, files, manga
/// gomuks: the chat in the browser, with the work (sync, encryption, search) on this PC, so the
/// page stays light. One Matrix account.
pub fn gomuks(e: &Env) -> Option<Spec> {
    let exe = e.bin("gomuks");
    if !exe.exists() {
        return None;
    }
    let port = e.cfg.port("CHAT_CLIENT_INTERNAL_PORT", 9426);
    let dir = mkdir(&e.data.join("chat").join("gomuks"));
    let conf = mkdir(&dir.join("config")).join("config.yaml");
    if !conf.exists() {
        let user = e.cfg.str("CHAT_CLIENT_USER", "homesuite");
        let pass = e
            .cfg
            .get("CHAT_CLIENT_PASSWORD")
            .map(String::from)
            .unwrap_or_else(|| secret_file(&dir.join("web-password.txt"), 9));
        let hash = bcrypt::hash(&pass, 10).ok()?;
        let css = serde_json::to_string(include_str!("../../web/gomuks/whatsapp.css"))
            .unwrap_or_default();
        let _ = fs::write(
            &conf,
            format!(
                "web:\n    listen_address: 127.0.0.1:{port}\n    username: {}\n    password_hash: {}\n    origin_patterns: ['*']\n    \
                 default_preferences:\n        custom_css: {css}\n{QUIET_LOG}",
                yaml_str(&user),
                yaml_str(&hash)
            ),
        );
        say!(
            "launcher",
            "chat (gomuks): sign in to the page as {user}, password in data/chat/gomuks/web-password.txt (or CHAT_CLIENT_PASSWORD)"
        );
    }
    quiet_log(&conf, &dir);
    let mut env = e.base_env("chat");
    env.push(("GOMUKS_ROOT".into(), dir.to_string_lossy().into_owned()));
    Some(Spec {
        name: "chat-web".into(),
        label: "Chat (gomuks)".into(),
        program: exe,
        args: vec![],
        env,
        cwd: dir,
        port,
        health: None,
        start_timeout: Duration::from_secs(60),
        prepare: None,
        stop: None,
    })
}

pub fn redlib(e: &Env) -> Option<Spec> {
    let exe = e.bin("redlib");
    if !e.cfg.on("REDLIB_ENABLE") || !exe.exists() {
        return None;
    }
    let port = e.cfg.port("REDLIB_INTERNAL_PORT", 9421);
    let cwd = mkdir(&e.data.join("redlib")); // Redlib reads a .env from its working folder
    let mut env = e.base_env("reddit");
    for (k, v) in [
        ("REDLIB_ENABLE_RSS", "on"),
        ("REDLIB_ROBOTS_DISABLE_INDEXING", "on"),
        ("REDLIB_DEFAULT_THEME", "dark"),
        ("REDLIB_DEFAULT_USE_HLS", "on"),
        ("REDLIB_DEFAULT_HIDE_HLS_NOTIFICATION", "on"),
    ] {
        env.push((k.into(), v.into()));
    }
    for (k, v) in &e.cfg.map {
        if k.starts_with("REDLIB_")
            && !matches!(
                k.as_str(),
                "REDLIB_ENABLE" | "REDLIB_PORT" | "REDLIB_LAN" | "REDLIB_INTERNAL_PORT"
            )
        {
            env.push((k.clone(), v.clone()));
        }
    }
    Some(Spec {
        name: "reddit".into(),
        label: "Reddit".into(),
        program: exe,
        args: vec![
            "-a".into(),
            "127.0.0.1".into(),
            "-p".into(),
            port.to_string().into(),
        ],
        env,
        cwd,
        port,
        health: None,
        start_timeout: Duration::from_secs(60),
        prepare: None,
        stop: None,
    })
}

pub fn rss(e: &Env, reddit_port: u16) -> Option<Spec> {
    let exe = e.bin("yarr");
    if !e.cfg.on("RSS_ENABLE") || !exe.exists() {
        return None;
    }
    let port = e.cfg.port("RSS_INTERNAL_PORT", 9422);
    let dir = mkdir(&e.data.join("rss"));
    let mut env = e.base_env("rss");
    // the reader refuses local addresses, except these: Redlib on this PC, for full text and pictures
    let mut allow: Vec<String> = e
        .hosts
        .iter()
        .map(|h| format!("{h}:{reddit_port}"))
        .collect();
    if let Some(a) = e.cfg.get("RSS_ALLOW_LOCAL") {
        allow.push(a.to_string());
    }
    env.push(("YARR_ALLOW_LOCAL".into(), allow.join(",")));
    for k in ["RSS_IMG_MAX_WIDTH", "RSS_IMG_QUALITY"] {
        if let Some(v) = e.cfg.get(k) {
            env.push((format!("YARR_{}", &k[4..]), v.into()));
        }
    }
    if let Some(a) = e.cfg.get("RSS_AUTH") {
        env.push(("YARR_AUTH".into(), a.into()));
    }
    Some(Spec {
        name: "rss".into(),
        label: "RSS".into(),
        program: exe,
        args: vec![
            "-addr".into(),
            format!("127.0.0.1:{port}").into(),
            "-db".into(),
            dir.join("yarr.db").into(),
        ],
        env,
        cwd: dir,
        port,
        health: None,
        start_timeout: Duration::from_secs(60),
        prepare: None,
        stop: None,
    })
}

pub fn files(e: &Env) -> Option<(Spec, String, String)> {
    let exe = e.bin("filebrowser");
    if !e.cfg.on("FILES_ENABLE") || !exe.exists() {
        return None;
    }
    let port = e.cfg.port("FILES_INTERNAL_PORT", 9423);
    let dir = mkdir(&e.data.join("files"));
    mkdir(&dir.join("cache"));
    // a folder that is not there (a USB drive, or settings from another PC) would keep the app from starting
    let there = |p: &String| {
        let ok = Path::new(p).is_dir();
        if !ok {
            say!("launcher", "Files: {p} is not there and left out");
        }
        ok
    };
    let named: Vec<String> = match e.cfg.get("FILES_ROOT") {
        Some(r) => r
            .split(';')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .filter(there)
            .collect(),
        None => vec![],
    };
    let roots = if named.is_empty() {
        std::iter::once(home_dir().to_string_lossy().to_string())
            .chain(other_drives())
            .collect()
    } else {
        named
    };
    let sources: Vec<serde_json::Value> = roots
        .iter()
        .map(|p| {
            let t = p.trim_end_matches(['\\', '/']);
            let name = Path::new(t).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| t.replace(':', ""));
            serde_json::json!({"path": p, "name": if name.is_empty() { "files".into() } else { name }, "config": {"defaultEnabled": true}})
        })
        .collect();
    let user = e.cfg.str("FILES_USER", "admin");
    let password = e
        .cfg
        .get("FILES_PASSWORD")
        .map(|s| s.to_string())
        .unwrap_or_else(|| secret_file(&dir.join("admin-password.txt"), 9));
    let conf = serde_json::json!({
        "http": {"port": port, "listen": "127.0.0.1"},
        "server": {"sources": sources, "cacheDir": dir.join("cache"), "database": {"path": dir.join("filebrowser.sqlite")}, "disableUpdateCheck": true},
        "auth": {"methods": {"password": {"enabled": true, "adminUsername": user, "minLength": 5, "signup": false}}},
    });
    let confpath = dir.join("config.yaml"); // JSON is valid YAML
    let _ = fs::write(&confpath, serde_json::to_string_pretty(&conf).unwrap());
    let mut env = e.base_env("files");
    env.push((
        "FILEBROWSER_CONFIG".into(),
        confpath.to_string_lossy().into(),
    ));
    env.push(("FILEBROWSER_ADMIN_PASSWORD".into(), password.clone()));
    if e.bin("ffmpeg").exists() {
        env.push((
            "FILEBROWSER_FFMPEG_PATH".into(),
            e.root.join("bin").to_string_lossy().into(),
        ));
    }
    Some((
        Spec {
            name: "files".into(),
            label: "Files".into(),
            program: exe,
            args: vec!["-c".into(), confpath.into()],
            env,
            cwd: dir,
            port,
            health: None,
            start_timeout: Duration::from_secs(120),
            prepare: None,
            stop: None,
        },
        user,
        password,
    ))
}

/// Koma, the manga server in Rust: the page, the addresses and the settings of Suwayomi without Java, in a tenth of the
/// memory. Java only runs while a source that comes as an .apk is asked, and is fetched when the first one is installed.
fn koma(e: &Env, exe: PathBuf) -> Spec {
    let port = e.cfg.port("MANGA_INTERNAL_PORT", 9424);
    let dir = mkdir(&e.data.join("manga"));
    let prop = |k: &str, v: &str| format!("-Dsuwayomi.tachidesk.config.server.{k}={v}");
    let mut args = vec![
        prop("ip", "127.0.0.1"),
        prop("port", &port.to_string()),
        prop("rootDir", &dir.to_string_lossy()),
        prop("systemTrayEnabled", "false"),
        prop("initialOpenInBrowserEnabled", "false"),
        prop("webUIChannel", "BUNDLED"),
        prop("webUIUpdateCheckInterval", "0"),
        prop("maxSourcesInParallel", &e.cfg.str("MANGA_PARALLEL", "3")),
    ];
    if let Some((u, p)) = e.cfg.get("MANGA_AUTH").and_then(|a| a.split_once(':')) {
        args.extend([
            prop("authMode", "basic_auth"),
            prop("authUsername", u),
            prop("authPassword", p),
        ]);
    }
    Spec {
        name: "manga".into(),
        label: "Manga".into(),
        program: exe,
        args: args.into_iter().map(OsString::from).collect(),
        env: e.base_env("manga"),
        cwd: dir.clone(),
        port,
        health: Some("/".into()),
        start_timeout: Duration::from_secs(90),
        prepare: Some(Box::new(move || crate::moving::manga_from_java(&dir))),
        stop: Some(Box::new(crate::proc::ask_to_end)),
    }
}

pub fn manga(e: &Env) -> Option<Spec> {
    let small = e.bin("koma-server");
    if e.cfg.on("MANGA_ENABLE") && small.exists() {
        return Some(koma(e, small));
    }
    let sw = e.root.join("suwayomi");
    let jar = sw.join("bin/Suwayomi-Server.jar");
    let java = sw.join("jre/bin").join(format!("java{EXE}"));
    if !e.cfg.on("MANGA_ENABLE") || !jar.exists() || !java.exists() {
        return None;
    }
    let port = e.cfg.port("MANGA_INTERNAL_PORT", 9424);
    let dir = mkdir(&e.data.join("manga"));
    mkdir(&dir.join("tmp"));
    let prop = |k: &str, v: &str| format!("-Dsuwayomi.tachidesk.config.server.{k}={v}");
    // the simple collector takes memory only as needed and hands it back when idle; out of memory
    // ends Java at once so it is restarted instead of staying up but broken
    let mut args = vec![
        format!("-Xmx{}", e.cfg.str("MANGA_MAX_MEMORY", "1536m")),
        "-Xss1m".into(),
        "-XX:+UseSerialGC".into(),
        "-XX:MinHeapFreeRatio=10".into(),
        "-XX:MaxHeapFreeRatio=30".into(),
        "-XX:+ExitOnOutOfMemoryError".into(),
        "-XX:TieredStopAtLevel=1".into(),
        "-XX:+UseCompressedOops".into(),
        "-Xshare:auto".into(),
        "--enable-native-access=ALL-UNNAMED".into(),
        "-Dfile.encoding=UTF-8".into(),
        prop("ip", "127.0.0.1"),
        prop("port", &port.to_string()),
        prop("rootDir", &dir.to_string_lossy()),
        prop("systemTrayEnabled", "false"),
        prop("initialOpenInBrowserEnabled", "false"),
        // the built-in Chromium (KCEF) is a ~200 MB download that runs inside Java: off unless asked
        prop(
            "kcefEnabled",
            if e.cfg.get("MANGA_WEBVIEW") == Some("1") {
                "true"
            } else {
                "false"
            },
        ),
        prop("webUIChannel", "BUNDLED"),
        prop("webUIUpdateCheckInterval", "0"),
        prop("maxSourcesInParallel", &e.cfg.str("MANGA_PARALLEL", "3")),
        format!("-Djava.io.tmpdir={}", dir.join("tmp").display()),
        format!(
            "-Duser.home={}",
            e.data.join("home").join("manga").display()
        ),
        "-Djava.util.prefs.userRoot=.".into(),
    ];
    // smaller Java objects, so less memory (Java 25; an older Java ignores it)
    if e.cfg.get("MANGA_COMPACT_HEADERS") != Some("0") {
        args.extend([
            "-XX:+IgnoreUnrecognizedVMOptions".into(),
            "-XX:+UseCompactObjectHeaders".into(),
        ]);
    }
    if let Some((u, p)) = e.cfg.get("MANGA_AUTH").and_then(|a| a.split_once(':')) {
        args.extend([
            prop("authMode", "basic_auth"),
            prop("authUsername", u),
            prop("authPassword", p),
        ]);
    }
    args.extend(["-jar".into(), jar.to_string_lossy().to_string()]);
    Some(Spec {
        name: "manga".into(),
        label: "Manga".into(),
        program: java,
        args: args.into_iter().map(OsString::from).collect(),
        env: e.base_env("manga"),
        cwd: dir,
        port,
        health: Some("/".into()),
        start_timeout: Duration::from_secs(240),
        prepare: None,
        stop: Some(Box::new(crate::proc::ask_to_end)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_of_its_own() {
        let d = std::env::temp_dir().join(format!("hs-tautan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let py = Path::new(if cfg!(windows) { "python" } else { "python3" });
        let run = |s: &str| {
            let o = hidden_command(py)
                .args(["-c", s])
                .arg(d.join("whatsapp.db"))
                .output();
            o.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        let made = "import sqlite3,sys\nc=sqlite3.connect(sys.argv[1])\nc.executescript('CREATE TABLE whatsmeow_device(jid TEXT PRIMARY KEY);CREATE TABLE s(j TEXT REFERENCES whatsmeow_device(jid) ON DELETE CASCADE);CREATE TABLE portal(id TEXT);INSERT INTO whatsmeow_device VALUES(1);INSERT INTO s VALUES(1);INSERT INTO portal VALUES(1)')\nprint('ok')";
        if run(made).map_or(true, |o| o != "ok") {
            return; // no Python here
        }
        let count = "import sqlite3,sys\nc=sqlite3.connect(sys.argv[1])\nprint(*[c.execute('SELECT count(*) FROM '+t).fetchone()[0] for t in ('whatsmeow_device','s','portal')])";
        own_link(py, &d).unwrap();
        assert_eq!(run(count).unwrap(), "0 0 1");
        // linked since: left alone
        run("import sqlite3,sys\nc=sqlite3.connect(sys.argv[1])\nc.execute('INSERT INTO whatsmeow_device VALUES(2)')\nc.commit()").unwrap();
        own_link(py, &d).unwrap();
        assert_eq!(run(count).unwrap(), "1 0 1");
        // a file that cannot be read: the bridge must not start with it
        fs::remove_file(d.join("ringan.txt")).unwrap();
        fs::write(d.join("whatsapp.db"), "rusak ".repeat(500)).unwrap();
        assert!(own_link(py, &d).is_err() && !d.join("ringan.txt").exists());
        let _ = fs::remove_dir_all(&d);
    }
}
