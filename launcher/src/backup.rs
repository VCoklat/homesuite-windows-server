//! Backups: the data folder (chats, manga library, VS Code settings and extensions, TubeHaus, RSS,
//! files settings, certificates, ...) as one zip, daily at a set time and on request; and restore.
//! The apps are stopped while their files are copied, so no database is caught half-written.
use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::proc::{Phase, Service};
use crate::say;
use crate::util::*;

pub struct Backup {
    pub data: PathBuf,
    pub dest: PathBuf,
    pub keep: usize,
    state: Mutex<State>,
}

#[derive(Default, Clone)]
struct State {
    running: bool,
    last_file: Option<String>,
    last_at: Option<String>,
    last_size: u64,
    error: Option<String>,
    last_day: Option<String>,
}

/// left out: what is made again or fetched again by itself (caches, temp files, logs, VS Code's
/// server program, the video cache)
pub fn excluded(rel: &str) -> bool {
    let rel = rel.replace('\\', "/");
    let first2: Vec<&str> = rel.splitn(4, '/').collect();
    let top = first2.first().copied().unwrap_or("");
    let two = first2.get(1).copied().unwrap_or("");
    let three = first2.get(2).copied().unwrap_or("");
    matches!(top, "logs" | "player" | "backup-tmp")
        || (top == "home" && matches!(three, "Temp" | ".cache"))
        || (top == "tubehaus" && matches!(two, "dl" | "sabr" | "deno" | "tmp"))
        || (top == "files" && two == "cache")
        || (top == "manga" && matches!(two, "tmp" | "cache" | "logs"))
        || (top == "search" && two == "cache")
        || (top == "code" && matches!(two, "cli" | "cli-data"))
        || (top == "caddy" && matches!(two, "locks" | "certificates" | "acme"))
}

impl Backup {
    pub fn new(data: PathBuf, cfg: &Cfg, root: &Path) -> Backup {
        let dest = cfg
            .get("BACKUP_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("backups"));
        let keep = cfg.num("BACKUP_KEEP", 7).max(1) as usize;
        Backup {
            data,
            dest,
            keep,
            state: Mutex::new(State::default()),
        }
    }

    pub fn status(&self) -> serde_json::Value {
        let s = self.state.lock().unwrap().clone();
        serde_json::json!({
            "running": s.running, "file": s.last_file, "at": s.last_at, "size": s.last_size, "error": s.error,
            "dir": self.dest.to_string_lossy(),
        })
    }

    /// starts a backup in the background; false when one is already running
    pub fn start(self: &Arc<Self>, services: Vec<Arc<Service>>) -> bool {
        {
            let mut s = self.state.lock().unwrap();
            if s.running {
                return false;
            }
            s.running = true;
        }
        let me = self.clone();
        tokio::spawn(async move { me.run(services).await });
        true
    }

    async fn run(self: Arc<Self>, services: Vec<Arc<Service>>) {
        say!("backup", "starting: the apps pause for a moment");
        // stop every app, remembering which ran, and wait until they are gone
        let was: Vec<(Arc<Service>, bool)> = services
            .iter()
            .map(|s| (s.clone(), s.phase() != Phase::Stopped))
            .collect();
        for s in &services {
            s.stop();
        }
        for _ in 0..120 {
            if services.iter().all(|s| s.phase() == Phase::Stopped) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (data, dest, keep) = (self.data.clone(), self.dest.clone(), self.keep);
        let r = tokio::task::spawn_blocking(move || write_zip(&data, &dest, keep))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        for (s, ran) in was {
            if ran || !s.is_on_demand() {
                s.resume();
            }
        }
        let mut st = self.state.lock().unwrap();
        st.running = false;
        match r {
            Ok((p, size)) => {
                say!("backup", "done: {} ({} MB)", p.display(), size >> 20);
                st.last_file = Some(p.to_string_lossy().to_string());
                st.last_at = Some(timestamp());
                st.last_size = size;
                st.error = None;
            }
            Err(e) => {
                say!("backup", "FAILED: {e}");
                st.error = Some(e);
            }
        }
    }

    /// once a day at BACKUP_TIME (default 03:00, local time)
    pub fn schedule(self: Arc<Self>, services: Vec<Arc<Service>>, at: (u32, u32)) {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let now = timestamp();
                let day = now[..10].to_string();
                let (h, m) = local_hm();
                let due = (h, m) >= at && (h, m) < (at.0, at.1 + 10);
                let done_today =
                    self.state.lock().unwrap().last_day.as_deref() == Some(day.as_str());
                if due && !done_today {
                    self.state.lock().unwrap().last_day = Some(day);
                    self.start(services.clone());
                }
            }
        });
    }
}

/// writes HomeSuite-backup-<date>_<time>.zip into `dest`, keeping the newest `keep`
pub fn write_zip(data: &Path, dest: &Path, keep: usize) -> Result<(PathBuf, u64), String> {
    fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let stamp = timestamp().replace([':', ' '], "").replace('-', "");
    let name = format!("HomeSuite-backup-{}_{}.zip", &stamp[..8], &stamp[8..12]);
    let tmp = dest.join(format!("{name}.part"));
    let file = File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let mut z = zip::ZipWriter::new(BufWriter::with_capacity(1 << 20, file));
    let mut skipped = 0;
    walk(data, data, &mut z, &mut skipped).map_err(|e| e.to_string())?;
    z.finish().map_err(|e| e.to_string())?;
    let out = dest.join(&name);
    fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
    if skipped > 0 {
        say!(
            "backup",
            "{skipped} files could not be read and were left out"
        );
    }
    // the newest `keep` stay
    let mut all: Vec<PathBuf> = fs::read_dir(dest)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .map(|n| {
                            n.to_string_lossy().starts_with("HomeSuite-backup-")
                                && n.to_string_lossy().ends_with(".zip")
                        })
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    all.sort();
    while all.len() > keep {
        let old = all.remove(0);
        let _ = fs::remove_file(&old);
    }
    let size = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    Ok((out, size))
}

fn walk(
    base: &Path,
    dir: &Path,
    z: &mut zip::ZipWriter<BufWriter<File>>,
    skipped: &mut usize,
) -> zip::result::ZipResult<()> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Ok(());
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let rel = p
            .strip_prefix(base)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if excluded(&rel) {
            continue;
        }
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            walk(base, &p, z, skipped)?;
        } else if t.is_file() {
            let Ok(mut f) = File::open(&p) else {
                *skipped += 1;
                continue;
            };
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            // pictures, videos and archives are compressed already: stored as they are
            let packed = matches!(
                p.extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.to_ascii_lowercase())
                    .as_deref(),
                Some(
                    "jpg"
                        | "jpeg"
                        | "png"
                        | "webp"
                        | "gif"
                        | "avif"
                        | "mp4"
                        | "mkv"
                        | "webm"
                        | "mp3"
                        | "m4a"
                        | "zip"
                        | "cbz"
                        | "gz"
                        | "br"
                        | "zst"
                        | "7z"
                        | "vsix"
                )
            );
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(if packed {
                    zip::CompressionMethod::Stored
                } else {
                    zip::CompressionMethod::Deflated
                })
                .compression_level(if packed { None } else { Some(6) })
                .large_file(len >= 0xffff_0000);
            z.start_file(rel, opts)?;
            if io::copy(&mut f, z).is_err() {
                *skipped += 1;
            }
        }
    }
    Ok(())
}

/// puts a backup back: the current data folder is kept beside it as data.before-restore-<time>
pub fn restore(zip_path: &Path, data: &Path) -> Result<PathBuf, String> {
    let f = File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("not a HomeSuite backup: {e}"))?;
    let stamp = timestamp().replace([':', ' ', '-'], "");
    let staging = data.with_file_name(format!(
        "{}.restoring",
        data.file_name().unwrap().to_string_lossy()
    ));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = e.enclosed_name() else {
            continue;
        };
        let out = staging.join(rel);
        if e.is_dir() {
            let _ = fs::create_dir_all(&out);
            continue;
        }
        if let Some(d) = out.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let mut o = File::create(&out).map_err(|e| e.to_string())?;
        io::copy(&mut e, &mut o).map_err(|e| e.to_string())?;
    }
    let keep = data.with_file_name(format!(
        "{}.before-restore-{}",
        data.file_name().unwrap().to_string_lossy(),
        &stamp[..12]
    ));
    if data.exists() {
        // this program's own log is in data\logs; a virus scanner may hold a file for a moment too
        crate::util::close_log();
        let mut moved = fs::rename(data, &keep);
        for _ in 0..10 {
            if moved.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
            moved = fs::rename(data, &keep);
        }
        let reopen = || crate::util::open_log(&data.join("logs").join("homesuite.log"));
        if let Err(e) = moved {
            reopen();
            return Err(format!(
                "could not move the current data folder aside (is HomeSuite still running?): {e}"
            ));
        }
        // what a backup leaves out (logs, VS Code's server program) is carried over
        for rel in ["logs", "code/cli", "code/cli-data"] {
            let (from, to) = (keep.join(rel), staging.join(rel));
            if from.exists() && !to.exists() {
                let _ = fs::create_dir_all(to.parent().unwrap());
                let _ = fs::rename(&from, &to);
            }
        }
    }
    let done = fs::rename(&staging, data).map_err(|e| e.to_string());
    crate::util::open_log(&data.join("logs").join("homesuite.log"));
    done?;
    Ok(keep)
}
