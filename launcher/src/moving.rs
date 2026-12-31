//! Moving to another folder, PC or system: finds other HomeSuite folders (also of an older version) and
//! backups on this PC, and adapts settings that came from another one.
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::say;
use crate::util::*;

/// what every data folder has something of
const APPS: [&str; 7] = [
    "chat", "caddy", "rss", "manga", "files", "search", "tubehaus",
];

pub fn is_data(d: &Path) -> bool {
    APPS.iter().any(|a| d.join(a).is_dir())
}

fn is_program(p: &Path) -> bool {
    p.join("homesuite.env.example").is_file()
        && (p.join("HomeSuite-Server.exe").is_file() || p.join("HomeSuite-Server").is_file())
}

/// where the HomeSuite folder `p` keeps its data (HOMESUITE_DATA may name another place)
fn data_of(p: &Path) -> Option<PathBuf> {
    let named = fs::read_to_string(p.join("homesuite.env"))
        .ok()
        .and_then(|t| {
            lines(&t)
                .filter(|(k, _)| *k == "HOMESUITE_DATA")
                .map(|(_, v)| p.join(v))
                .last()
        });
    [named, Some(p.join("data"))]
        .into_iter()
        .flatten()
        .find(|d| is_data(d))
}

/// `p` is a HomeSuite folder, or the data folder in one: its data and its settings
pub fn installation(p: &Path) -> Option<(PathBuf, PathBuf)> {
    let program = |p: &Path| {
        is_program(p)
            .then(|| data_of(p))
            .flatten()
            .map(|d| (d, p.join("homesuite.env")))
    };
    if let Some(found) = program(p) {
        return Some(found);
    }
    program(p.parent()?).filter(|(d, _)| same_place(d, p))
}

fn same_place(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// the settings that are on, "KEY=value"
fn lines(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines().filter_map(|l| {
        let l = l.trim();
        let (k, v) = l.split_once('=')?;
        (!l.starts_with('#')).then(|| (k.trim(), v.trim().trim_matches('"')))
    })
}

pub struct Found {
    pub path: PathBuf,
    /// of a HomeSuite folder; a backup has none
    pub version: Option<String>,
    /// seconds since 1970: last used, or made
    pub used: u64,
}

fn changed(p: &Path) -> u64 {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn folder(p: &Path) -> Option<Found> {
    let (data, _) = installation(p).filter(|_| is_program(p))?;
    let version = fs::read_to_string(p.join("VERSIONS.txt"))
        .ok()
        .and_then(|t| {
            t.lines()
                .next()?
                .split_whitespace()
                .last()
                .map(String::from)
        });
    Some(Found {
        path: p.to_path_buf(),
        version: Some(version.unwrap_or_else(|| "?".into())),
        used: changed(&data.join("logs/homesuite.log")).max(changed(&data)),
    })
}

/// a backup's name tells when it was made; its files keep older dates
fn backup(p: &Path) -> Option<Found> {
    let name = p.file_name()?.to_str()?;
    let stamp: String = name
        .strip_prefix("HomeSuite-backup-")?
        .chars()
        .filter(char::is_ascii_digit)
        .take(12)
        .collect();
    let made =
        stamp.len() == 12 && (p.is_dir() || name.ends_with(".zip")) && !name.ends_with(".part");
    made.then(|| Found {
        path: p.to_path_buf(),
        version: None,
        used: local_time(&stamp),
    })
}

/// "202612250300", local time, as seconds since 1970
fn local_time(s: &str) -> u64 {
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap_or(0);
    let secs = crate::backup::day_number(&s[..8]) * 86_400 + n(8, 10) * 3600 + n(10, 12) * 60;
    (secs - local_offset() * 60).max(0) as u64
}

fn children(p: &Path) -> Vec<PathBuf> {
    fs::read_dir(p)
        .map(|rd| rd.flatten().take(3000).map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn folders(p: &Path) -> Vec<PathBuf> {
    let folder = |e: &fs::DirEntry| e.file_type().is_ok_and(|t| t.is_dir());
    fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .take(3000)
                .filter(folder)
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default()
}

/// where people put such folders
fn places(root: &Path) -> Vec<PathBuf> {
    let home = home_dir();
    let mut v: Vec<PathBuf> = root.parent().map(Path::to_path_buf).into_iter().collect();
    v.extend(root.parent().and_then(Path::parent).map(Path::to_path_buf));
    v.extend(
        [
            "",
            "Desktop",
            "Downloads",
            "Documents",
            "OneDrive/Desktop",
            "OneDrive/Documents",
        ]
        .map(|d| {
            if d.is_empty() {
                home.clone()
            } else {
                home.join(d)
            }
        }),
    );
    #[cfg(windows)]
    v.extend(
        ('A'..='Z')
            .skip(2)
            .map(|l| PathBuf::from(format!("{l}:\\"))),
    );
    #[cfg(not(windows))]
    for d in ["/opt", "/srv", "/mnt", "/media", "/run/media"] {
        // a drive is one or two folders further: /mnt/usb, /media/<name>/<drive>
        v.push(d.into());
        for c in folders(Path::new(d)) {
            v.extend(folders(&c).into_iter().take(20));
            v.push(c);
        }
    }
    v
}

/// the other HomeSuite folders on this PC and the backups, last used first
pub fn find(root: &Path, dest: &Path) -> Vec<Found> {
    let mut all: Vec<Found> = vec![];
    let mut backups = vec![dest.to_path_buf()];
    let mut look = |p: &Path, backups: &mut Vec<PathBuf>| {
        if same_place(p, root) {
            return;
        }
        if let Some(f) = folder(p) {
            backups.push(p.join("backups"));
            all.push(f);
        }
    };
    for place in places(root) {
        backups.push(place.clone());
        for c in folders(&place) {
            look(&c, &mut backups);
            // D:\Server\HomeSuite-Server, or unpacked by Explorer: HomeSuite-Server-win64\HomeSuite-Server
            for cc in folders(&c) {
                look(&cc, &mut backups);
            }
            let name = c.file_name().unwrap_or_default().to_string_lossy();
            if name.to_lowercase().contains("homesuite") {
                backups.push(c);
            }
        }
    }
    for d in backups {
        all.extend(children(&d).iter().filter_map(|p| backup(p)));
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|f| seen.insert(fs::canonicalize(&f.path).unwrap_or_else(|_| f.path.clone())));
    all.sort_by_key(|f| std::cmp::Reverse(f.used));
    all
}

fn when(secs: u64) -> String {
    let t = secs as i64 + local_offset() * 60;
    let (d, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    format!("{} {:02}:{:02}", date_of(d), s / 3600, s % 3600 / 60)
}

/// asks which one to use (Enter: the first)
pub fn pick(root: &Path, dest: &Path) -> Result<PathBuf, String> {
    println!("Mencari backup dan folder HomeSuite lain di komputer ini...");
    let all = find(root, dest);
    if all.is_empty() {
        return Err(format!(
            "Tidak ada backup di {} dan tidak ada folder HomeSuite lain. Seret folder atau backup-nya ke Restore.cmd, atau tulis tempatnya di belakang --restore",
            dest.display()
        ));
    }
    for (i, f) in all.iter().take(30).enumerate() {
        match &f.version {
            Some(v) => println!(
                "  {}. Folder HomeSuite versi {v}, terakhir dipakai {}: {}",
                i + 1,
                when(f.used),
                f.path.display()
            ),
            None => println!("  {}. Backup {}: {}", i + 1, when(f.used), f.path.display()),
        }
    }
    println!("Folder HomeSuite lama dan isinya tidak diubah; backup di drive yang sama dipindahkan ke tempatnya.");
    eprint!("Nomor (Enter = 1, 0 = batal): ");
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let n: usize = match line.trim() {
        "" => 1,
        t => t.parse().map_err(|_| "bukan nomor".to_string())?,
    };
    n.checked_sub(1)
        .and_then(|i| all.into_iter().nth(i))
        .map(|f| f.path)
        .ok_or_else(|| "tidak ada yang dikembalikan".into())
}

/// a new folder, started for the first time by a person: is there an older one whose data is wanted here?
pub fn offer(root: &Path, data: &Path) -> Option<PathBuf> {
    if is_data(data) || !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return None;
    }
    let old = find(root, &root.join("backups"))
        .into_iter()
        .find(|f| f.version.is_some())?;
    println!("\nFolder ini masih kosong. Ada folder HomeSuite lain di komputer ini:");
    println!(
        "  {} (versi {}, terakhir dipakai {})",
        old.path.display(),
        old.version.as_deref().unwrap_or("?"),
        when(old.used)
    );
    println!("Pakai chat, manga, dan semua data dari sana di sini? Folder lamanya tidak diubah.");
    eprint!("Tutup HomeSuite yang lama dulu. Ketik y lalu Enter = ya, Enter = mulai kosong (60 detik): ");
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        let _ = tell.send(line);
    });
    let answer = told
        .recv_timeout(Duration::from_secs(60))
        .unwrap_or_default();
    println!();
    matches!(answer.trim().to_lowercase().as_str(), "y" | "ya" | "yes").then_some(old.path)
}

/// a path of the other kind of system
fn foreign(key: &str, value: &str) -> bool {
    let b = value.as_bytes();
    if cfg!(windows) {
        // elsewhere a value may well begin with / (a part of an address)
        let path = ["_DIR", "_ROOT", "_DATA", "_FROM", "_BIN", "_PATH"]
            .iter()
            .any(|e| key.ends_with(e));
        path && value.starts_with('/')
    } else {
        value.starts_with(r"\\")
            || b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
    }
}

/// settings from another folder: what can only be true there is turned off
fn adapted(text: &str) -> String {
    let mut out: Vec<String> = vec![];
    for l in text.lines() {
        match lines(l).next() {
            Some((k, v)) if k == "HOMESUITE_DATA" || foreign(k, v) => {
                out.push(format!("# (dari komputer lain) {l}"))
            }
            _ => out.push(l.to_string()),
        }
    }
    out.join("\n") + "\n"
}

/// the settings `from` came with the data; this folder takes them unless it has some of its own
pub fn settings(from: &Path, root: &Path) {
    let Ok(text) = fs::read_to_string(from) else {
        return;
    };
    let own = root.join("homesuite.env");
    let now = fs::read_to_string(&own).unwrap_or_default();
    let on = |t: &str| {
        lines(t)
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
    };
    let text = adapted(&text);
    if on(&text).is_empty() || on(&text) == on(&now) {
        return;
    }
    let to = if on(&now).is_empty() {
        own
    } else {
        root.join("homesuite.env.dari-backup")
    };
    match fs::write(&to, text) {
        Ok(()) if to.ends_with("homesuite.env") => {
            say!("backup", "the settings came along: {}", to.display())
        }
        Ok(()) => say!(
            "backup",
            "this folder has settings of its own; those that came with the data are in {}",
            to.display()
        ),
        Err(e) => say!("backup", "{}: {e}", to.display()),
    }
}

fn ask_manga(port: u16, sign_in: Option<&str>, query: &str) -> Option<serde_json::Value> {
    let mut req = ureq::post(&format!("http://127.0.0.1:{port}/api/graphql"))
        .timeout(Duration::from_secs(60))
        .set("Content-Type", "application/json");
    if let Some(s) = sign_in {
        use base64::Engine;
        let s = base64::engine::general_purpose::STANDARD.encode(s);
        req = req.set("Authorization", &format!("Basic {s}"));
    }
    let got = req
        .send_string(&serde_json::json!({ "query": query }).to_string())
        .ok()?;
    serde_json::from_str(&got.into_string().ok()?).ok()
}

/// where the library of the manga server in Java is put aside
const JAVA_LIBRARY: &str = "suwayomi-lama";

/// The library that the manga server in Java left: Koma cannot open it without Java, and would not start beside it. It is
/// put aside, never deleted; [manga_library] then brings what is in it back from Suwayomi's own daily backup.
pub fn manga_from_java(dir: &Path) -> Result<(), String> {
    let old = dir.join("database.mv.db");
    if !old.exists() || dir.join("database.turso.db").exists() {
        return Ok(());
    }
    let aside = dir.join(JAVA_LIBRARY);
    fs::create_dir_all(&aside).map_err(|e| e.to_string())?;
    fs::rename(&old, aside.join("database.mv.db")).map_err(|e| e.to_string())
}

/// Koma's own backups lie in the same folder, and it makes the first, empty one as soon as it starts
fn of_koma(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("koma"))
}

/// the newest backup that Suwayomi made of its library
fn newest_manga_backup(dir: &Path) -> Option<std::path::PathBuf> {
    let day = regex_lite::Regex::new(r"\d{4}-\d\d-\d\d_\d\d-\d\d").unwrap();
    let mut l: Vec<_> = fs::read_dir(dir.join("backups"))
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "tachibk") && !of_koma(&e.path()))
        // (the day and time in its name: copied to another place, all files are as young as the copy)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let when = day
                .find(&name)
                .map_or(String::new(), |m| m.as_str().to_string());
            Some((when, e.metadata().ok()?.modified().ok()?, e.path()))
        })
        .collect();
    l.sort();
    l.pop().map(|(_, _, p)| p)
}

/// once: the manga, chapters read and categories of the server in Java
pub fn manga_library(port: u16, sign_in: Option<&str>, dir: &Path) {
    let aside = dir.join(JAVA_LIBRARY);
    let done = aside.join("dipindahkan.txt");
    // (0.14.0 took Koma's own empty backup for the old library: then it is done now)
    let brought =
        fs::read_to_string(&done).is_ok_and(|from| !of_koma(Path::new(&from.replace('\\', "/"))));
    if !aside.join("database.mv.db").exists() || brought {
        return;
    }
    let Some(from) = newest_manga_backup(dir) else {
        say!("manga", "no backup of the old library in manga\\backups: make one in Suwayomi (Settings, Backup) and put it there");
        return;
    };
    let Ok(what) = fs::read(&from) else {
        return;
    };
    // a file goes to it the way its own page sends one
    const LINE: &str = "hs-koleksi-manga-7f3a";
    let mut body = vec![];
    for (name, words) in [
        (
            "operations",
            r#"{"query":"mutation($b:Upload!){restoreBackup(input:{backup:$b}){id}}","variables":{"b":null}}"#,
        ),
        ("map", r#"{"0":["variables.b"]}"#),
    ] {
        body.extend(
            format!(
                "--{LINE}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{words}\r\n"
            )
            .bytes(),
        );
    }
    body.extend(format!("--{LINE}\r\nContent-Disposition: form-data; name=\"0\"; filename=\"lama.tachibk\"\r\nContent-Type: application/octet-stream\r\n\r\n").bytes());
    body.extend(what);
    body.extend(format!("\r\n--{LINE}--\r\n").bytes());
    let mut req = ureq::post(&format!("http://127.0.0.1:{port}/api/graphql"))
        .timeout(Duration::from_secs(600))
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={LINE}"),
        );
    if let Some(s) = sign_in {
        use base64::Engine;
        let s = base64::engine::general_purpose::STANDARD.encode(s);
        req = req.set("Authorization", &format!("Basic {s}"));
    }
    let said = req
        .send_bytes(&body)
        .map_err(|e| e.to_string())
        .and_then(|r| r.into_string().map_err(|e| e.to_string()));
    match said {
        Ok(t) if t.contains("\"id\"") && !t.contains("\"errors\"") => {
            say!(
                "manga",
                "the old library is brought in from {}",
                from.display()
            );
            let _ = fs::write(done, from.to_string_lossy().as_bytes());
        }
        // the next start tries it again
        Ok(t) => say!("manga", "the old library was not brought in: {:.200}", t),
        Err(e) => say!("manga", "the old library was not brought in: {e}"),
    }
}

/// How the manga reader shows its pages until the person chooses otherwise: one below the other without gaps (webtoon),
/// as wide as the screen. Done once; what was chosen before stays, and so does what is chosen later.
pub fn reader_defaults(port: u16, sign_in: Option<&str>, dir: &Path) {
    // the reader's own names for them: its reading modes are numbered, and each has a scale
    const WANTED: [(&str, &str); 2] = [("webUI_readingMode", "4"), ("webUI_4_pageScaleMode", "0")];
    // where nothing was ever set, the page brings its settings up to date when it is first opened, and drops these
    const UP_TO_DATE: (&str, &str) = ("webUI_migration", "9");
    let mark = dir.join("reader.txt");
    if mark.exists() {
        return;
    }
    let Some(v) = ask_manga(port, sign_in, "{metas{nodes{key}}}") else {
        return;
    };
    let Some(there) = v["data"]["metas"]["nodes"].as_array() else {
        return;
    };
    for (key, value) in std::iter::once(UP_TO_DATE).chain(WANTED) {
        if there.iter().any(|m| m["key"] == key) {
            continue;
        }
        let q = format!("mutation{{setGlobalMeta(input:{{meta:{{key:\"{key}\",value:\"{value}\"}}}}){{meta{{key}}}}}}");
        match ask_manga(port, sign_in, &q) {
            Some(r) if r["data"]["setGlobalMeta"]["meta"]["key"] == key => {}
            // the next start tries it again
            _ => return,
        }
    }
    let _ = fs::write(mark, "webtoon, fit width");
}

/// The manga server writes down where the cover of a local manga is, with the whole path: in another folder it has
/// to look again. `dir` is its data folder, `sign_in` "user:password"
pub fn find_covers(port: u16, sign_in: Option<&str>, dir: &Path) {
    let (mark, here) = (dir.join("folder.txt"), dir.to_string_lossy().to_string());
    if fs::read_to_string(&mark).is_ok_and(|t| t == here) {
        return;
    }
    let ask = |query: String| ask_manga(port, sign_in, &query);
    let Some(list) = ask("{mangas(condition:{sourceId:\"0\"}){nodes{id}}}".into()) else {
        return;
    };
    let Some(all) = list["data"]["mangas"]["nodes"].as_array() else {
        return;
    };
    for m in all {
        ask(format!(
            "mutation{{fetchManga(input:{{id:{}}}){{manga{{id}}}}}}",
            m["id"]
        ));
    }
    if !all.is_empty() {
        say!(
            "manga",
            "covers of {} local manga looked up in this folder",
            all.len()
        );
    }
    let _ = fs::write(mark, here);
}

/// tells every few seconds how far a long copy is
pub struct Progress {
    total: u64,
    start: SystemTime,
    state: std::sync::Mutex<(u64, u64)>,
}

impl Progress {
    pub fn new(total: u64) -> Progress {
        Progress {
            total: total.max(1),
            start: SystemTime::now(),
            state: Default::default(),
        }
    }

    pub fn add(&self, bytes: u64) {
        let secs = self.start.elapsed().map_or(0, |d| d.as_secs());
        let mut s = self.state.lock().unwrap();
        s.0 += bytes;
        if secs < s.1 + 5 {
            return;
        }
        s.1 = secs;
        let left =
            (secs as f64 * (self.total.saturating_sub(s.0)) as f64 / s.0.max(1) as f64) as u64;
        say!(
            "backup",
            "{} of {} MB copied, about {} left",
            s.0 >> 20,
            self.total >> 20,
            if left < 90 {
                format!("{left} s")
            } else {
                format!("{} minutes", left / 60 + 1)
            }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: PathBuf, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    #[test]
    fn finds_folders_and_backups() {
        let t = std::env::temp_dir().join(format!("hs-find-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let make = |p: &str, version: &str| {
            write(t.join(p).join("homesuite.env.example"), "");
            write(t.join(p).join("HomeSuite-Server.exe"), "");
            write(
                t.join(p).join("VERSIONS.txt"),
                &format!("HomeSuite Server {version}\nbun: 1\n"),
            );
        };
        make("baru/HomeSuite-Server", "0.8.9");
        make("HomeSuite-Server-win64/HomeSuite-Server", "0.8.1");
        // a folder that was never started has nothing to give
        make("HomeSuite kosong", "0.8.0");
        let old = t.join("HomeSuite-Server-win64/HomeSuite-Server");
        write(old.join("data/chat/server_name.txt"), "home.lan");
        write(
            old.join("backups/HomeSuite-backup-20250102_0300/chat/x"),
            "",
        );
        write(
            t.join("baru/HomeSuite-Server/backups/HomeSuite-backup-20250101_0300.zip"),
            "",
        );
        write(
            t.join("baru/HomeSuite-Server/backups/HomeSuite-backup-20250103_0300.part/chat/x"),
            "",
        );
        let root = t.join("baru/HomeSuite-Server");
        let found = find(&root, &root.join("backups"));
        let here: Vec<_> = found.iter().filter(|f| f.path.starts_with(&t)).collect();
        assert_eq!(
            here.len(),
            3,
            "{:?}",
            here.iter().map(|f| &f.path).collect::<Vec<_>>()
        );
        assert_eq!(
            (here[0].version.as_deref(), &here[0].path),
            (Some("0.8.1"), &old)
        );
        assert!(
            here[1].path.ends_with("HomeSuite-backup-20250102_0300") && here[1].version.is_none()
        );
        assert_eq!(when(here[1].used), "2025-01-02 03:00");
        // the folder, or the data in it
        assert_eq!(
            installation(&old),
            Some((old.join("data"), old.join("homesuite.env")))
        );
        assert_eq!(
            installation(&old.join("data")),
            Some((old.join("data"), old.join("homesuite.env")))
        );
        assert_eq!(
            installation(&old.join("backups/HomeSuite-backup-20250102_0300")),
            None
        );
        // its data somewhere else
        write(t.join("tempat lain/rss/yarr.db"), "");
        write(
            old.join("homesuite.env"),
            &format!("# x\nHOMESUITE_DATA={}\n", t.join("tempat lain").display()),
        );
        assert_eq!(installation(&old).unwrap().0, t.join("tempat lain"));
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn settings_from_another_pc() {
        let t = std::env::temp_dir().join(format!("hs-env-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let there = "# note\nMANGA_PORT=4568\nBACKUP_DIR=D:\\HomeSuite-backup\nHOMESUITE_DATA=E:\\data\nFILES_ROOT=/home/dedy\nSEARCH_LANGUAGE=id\n";
        let text = adapted(there);
        assert!(
            text.contains("\nMANGA_PORT=4568\n")
                && text.contains("# (dari komputer lain) HOMESUITE_DATA")
        );
        let off = |k: &str| text.contains(&format!("# (dari komputer lain) {k}"));
        assert_eq!(
            (off("BACKUP_DIR"), off("FILES_ROOT")),
            if cfg!(windows) {
                (false, true)
            } else {
                (true, false)
            }
        );
        let (from, root) = (t.join("backup/homesuite.env"), t.join("hs"));
        write(from.clone(), there);
        // a folder whose settings nobody touched takes them
        write(root.join("homesuite.env"), "# MANGA_PORT=4567\n");
        settings(&from, &root);
        assert!(fs::read_to_string(root.join("homesuite.env"))
            .unwrap()
            .contains("\nMANGA_PORT=4568\n"));
        assert!(!root.join("homesuite.env.dari-backup").exists());
        // the same once more changes nothing; other ones are put beside
        settings(&from, &root);
        assert!(!root.join("homesuite.env.dari-backup").exists());
        write(root.join("homesuite.env"), "MANGA_PORT=1\n");
        settings(&from, &root);
        assert_eq!(
            fs::read_to_string(root.join("homesuite.env")).unwrap(),
            "MANGA_PORT=1\n"
        );
        assert!(root.join("homesuite.env.dari-backup").exists());
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn the_java_library_is_put_aside() {
        let d = std::env::temp_dir().join(format!("hs-manga-{}", std::process::id()));
        fs::create_dir_all(d.join("backups")).unwrap();
        assert!(manga_from_java(&d).is_ok()); // nothing there
        fs::write(d.join("database.mv.db"), "h2").unwrap();
        fs::write(d.join("backups/a.tachibk"), "old").unwrap();
        fs::write(d.join("backups/x.txt"), "no").unwrap();
        manga_from_java(&d).unwrap();
        assert!(!d.join("database.mv.db").exists());
        assert_eq!(
            fs::read_to_string(d.join(JAVA_LIBRARY).join("database.mv.db")).unwrap(),
            "h2"
        );
        assert!(newest_manga_backup(&d).unwrap().ends_with("a.tachibk"));
        // with a library of its own, an old one that turns up again is left alone
        fs::write(d.join("database.turso.db"), "").unwrap();
        fs::write(d.join("database.mv.db"), "again").unwrap();
        manga_from_java(&d).unwrap();
        assert!(d.join("database.mv.db").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_backup_of_the_old_library() {
        let d = std::env::temp_dir().join(format!("hs-tachibk-{}", std::process::id()));
        let b = d.join("backups");
        fs::create_dir_all(&b).unwrap();
        let old = b.join("org.suwayomi.tachidesk.auto_2026-12-30_15-20.tachibk");
        fs::write(&old, "a library").unwrap();
        // an older one, copied here later
        fs::write(
            b.join("org.suwayomi.tachidesk.auto_2026-12-29_00-00.tachibk"),
            "",
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(30));
        // Koma's own, newer and empty
        fs::write(b.join("koma-server.auto.1_2026-12-31_00-00.tachibk"), "").unwrap();
        assert_eq!(newest_manga_backup(&d), Some(old));
        let _ = fs::remove_dir_all(&d);
    }
}
