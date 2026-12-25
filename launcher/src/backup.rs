//! Backups: the data folder (chats, manga library, TubeHaus, RSS, files settings, certificates, ...)
//! as a plain folder (`HomeSuite-backup-<date>_<time>`), daily at a set time and on request; and
//! restore, which moves such a folder into place. Files that are written once and never changed
//! (pictures, videos, archives, the chat database's tables) are hard-linked rather than copied, so
//! only databases and settings cost time; the apps are stopped just while those are copied, so no
//! database is caught half-written. `BACKUP_FORMAT=zip` makes one zip file instead, as before.
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::proc::{Phase, Service};
use crate::say;
use crate::util::*;

pub struct Backup {
    pub data: PathBuf,
    pub dest: PathBuf,
    pub keep: usize,
    pub zip: bool,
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

/// left out: what is made again or fetched again by itself (caches, temp files, logs, the video cache, and
/// the VS Code server program that versions before 0.4 fetched)
pub fn excluded(rel: &str) -> bool {
    let rel = rel.replace('\\', "/");
    let first2: Vec<&str> = rel.splitn(4, '/').collect();
    let top = first2.first().copied().unwrap_or("");
    let two = first2.get(1).copied().unwrap_or("");
    let three = first2.get(2).copied().unwrap_or("");
    matches!(top, "logs" | "player" | "backup-tmp" | "pictures")
        || (top == "home" && matches!(three, "Temp" | ".cache"))
        || (top == "tubehaus" && matches!(two, "dl" | "sabr" | "deno" | "tmp"))
        || (top == "files" && two == "cache")
        // gomuks' copy of pictures it fetched from the chat server, and its logs
        || (top == "chat" && two == "gomuks" && matches!(three, "cache" | "logs"))
        || (top == "manga" && (matches!(two, "tmp" | "cache" | "logs") || rel.starts_with("manga/appdata/cache/") || rel.starts_with("manga/appdata/logs/")))
        || (top == "search" && two == "cache")
        || (top == "code" && matches!(two, "cli" | "cli-data"))
        // the Android emulator of a 0.4 test build: gigabytes
        || top == "android"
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
            zip: cfg
                .str("BACKUP_FORMAT", "folder")
                .eq_ignore_ascii_case("zip"),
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
        // a folder backup: what never changes goes first, while the apps run
        let prepared = if self.zip {
            Ok(None)
        } else {
            say!("backup", "starting: the apps keep running for now");
            let (data, dest) = (self.data.clone(), self.dest.clone());
            tokio::task::spawn_blocking(move || {
                let snap = Snapshot::begin(&data, &dest)?;
                snap.copy_lasting();
                Ok::<_, String>(Some(snap))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
        };
        let r = match prepared {
            Err(e) => Err(e),
            Ok(snap) => self.copy_stopped(&services, snap).await,
        };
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

    /// stops the apps, copies what is left (databases, settings), and starts them again
    async fn copy_stopped(
        &self,
        services: &[Arc<Service>],
        snap: Option<Snapshot>,
    ) -> Result<(PathBuf, u64), String> {
        // an app still opening its database (or upgrading it) is not killed in the middle of it
        for _ in 0..1800 {
            if !services.iter().any(|s| s.phase() == Phase::Starting) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        say!("backup", "the apps pause for a moment");
        // nothing may start meanwhile (an opened page, the start-up sequence)
        crate::proc::hold(true);
        let was: Vec<Arc<Service>> = services.iter().filter(|s| s.wanted()).cloned().collect();
        for s in services {
            s.stop();
        }
        for _ in 0..120 {
            if services.iter().all(|s| s.phase() == Phase::Stopped) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let stopped = services.iter().all(|s| s.phase() == Phase::Stopped);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (data, dest, keep) = (self.data.clone(), self.dest.clone(), self.keep);
        let r = if stopped {
            tokio::task::spawn_blocking(move || match snap {
                Some(snap) => snap.finish(keep),
                None => write_zip(&data, &dest, keep),
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
        } else {
            Err("an app did not stop, so nothing was copied".into())
        };
        crate::proc::hold(false);
        for s in was {
            s.resume();
        }
        r
    }

    /// makes a backup now, with nothing running (`--backup` while HomeSuite is closed)
    pub fn make(&self) -> Result<(PathBuf, u64), String> {
        if self.zip {
            write_zip(&self.data, &self.dest, self.keep)
        } else {
            Snapshot::begin(&self.data, &self.dest)?.finish(self.keep)
        }
    }

    /// at BACKUP_TIME (local time) on the days BACKUP_SCHEDULE names; a backup missed while the PC
    /// was off is made up the next time HomeSuite runs that day or later
    pub fn schedule(self: Arc<Self>, services: Vec<Arc<Service>>, plan: Plan) {
        // the newest backup on disk tells when the last one was made, also across restarts
        let last = newest_backup_day(&self.dest);
        tokio::spawn(async move {
            let mut last_day = last;
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let today = local_day();
                let (h, m) = local_hm();
                if (h, m) < plan.at || last_day == Some(today) {
                    continue;
                }
                if plan.due(today, last_day) {
                    last_day = Some(today);
                    self.state.lock().unwrap().last_day = Some(today.to_string());
                    self.start(services.clone());
                }
            }
        });
    }
}

/// when automatic backups run (BACKUP_SCHEDULE and BACKUP_TIME)
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub at: (u32, u32),
    pub rule: Rule,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// every n days (1 = daily, 7 = weekly)
    Every(i64),
    /// on these weekdays (0 = Sunday)
    Weekdays(Vec<i64>),
    /// on these days of the month
    MonthDays(Vec<u32>),
}

impl Plan {
    /// "daily" / "harian", "weekly" / "mingguan", "monthly" / "bulanan", "every 3 days" / "3 hari",
    /// "mon,thu" / "senin,kamis", "1,15" (days of the month); None for "off" / "manual" or nonsense
    pub fn parse(schedule: &str, time: &str) -> Option<Plan> {
        let at = time
            .split_once(':')
            .and_then(|(h, m)| Some((h.trim().parse().ok()?, m.trim().parse().ok()?)))
            .filter(|&(h, m): &(u32, u32)| h < 24 && m < 60)
            .unwrap_or((3, 0));
        let s = schedule.trim().to_lowercase();
        let rule = match s.as_str() {
            "" | "daily" | "harian" | "setiap hari" | "tiap hari" => Rule::Every(1),
            "weekly" | "mingguan" | "seminggu sekali" => Rule::Every(7),
            "monthly" | "bulanan" | "sebulan sekali" => Rule::MonthDays(vec![1]),
            "off" | "manual" | "mati" | "0" | "no" | "tidak" => return None,
            _ => {
                let nums: Vec<i64> = s
                    .split(|c: char| !c.is_ascii_digit())
                    .filter_map(|n| n.parse().ok())
                    .collect();
                let words: Vec<&str> = s
                    .split(|c: char| !c.is_alphabetic())
                    .filter(|w| !w.is_empty())
                    .collect();
                let days: Vec<i64> = words.iter().filter_map(|w| weekday(w)).collect();
                if !days.is_empty() {
                    Rule::Weekdays(days)
                } else if nums.len() == 1
                    && words.iter().any(|w| {
                        matches!(*w, "day" | "days" | "hari" | "every" | "setiap" | "tiap")
                    })
                {
                    Rule::Every(nums[0].clamp(1, 365))
                } else if !nums.is_empty() && nums.iter().all(|&n| (1..=31).contains(&n)) {
                    Rule::MonthDays(nums.iter().map(|&n| n as u32).collect())
                } else {
                    return None;
                }
            }
        };
        Some(Plan { at, rule })
    }

    /// should a backup run on `today` (days since 1970), the last one having been on `last`?
    pub fn due(&self, today: i64, last: Option<i64>) -> bool {
        match &self.rule {
            Rule::Every(n) => last.map(|l| today - l >= *n).unwrap_or(true),
            Rule::Weekdays(d) => d.contains(&(today + 4).rem_euclid(7)),
            Rule::MonthDays(d) => d.contains(&day_of_month(today)),
        }
    }

    pub fn describe(&self) -> String {
        let t = format!("{:02}:{:02}", self.at.0, self.at.1);
        match &self.rule {
            Rule::Every(1) => format!("every day at {t}"),
            Rule::Every(7) => format!("once a week at {t}"),
            Rule::Every(n) => format!("every {n} days at {t}"),
            Rule::Weekdays(d) => {
                const N: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
                let names: Vec<&str> = d.iter().map(|&i| N[i as usize]).collect();
                format!("on {} at {t}", names.join(", "))
            }
            Rule::MonthDays(d) => {
                let n: Vec<String> = d.iter().map(|x| x.to_string()).collect();
                format!("on day {} of the month at {t}", n.join(", "))
            }
        }
    }
}

fn weekday(w: &str) -> Option<i64> {
    let w = w.to_lowercase();
    Some(match w.as_str() {
        "sun" | "sunday" | "min" | "minggu" | "ahad" => 0,
        "mon" | "monday" | "sen" | "senin" => 1,
        "tue" | "tuesday" | "sel" | "selasa" => 2,
        "wed" | "wednesday" | "rab" | "rabu" => 3,
        "thu" | "thursday" | "kam" | "kamis" => 4,
        "fri" | "friday" | "jum" | "jumat" => 5,
        "sat" | "saturday" | "sab" | "sabtu" => 6,
        _ => return None,
    })
}

/// today, local time, as days since 1970-01-01
fn local_day() -> i64 {
    let t = timestamp();
    day_number(&t[..10])
}

/// "2026-12-05" (or "20261205") as days since 1970-01-01
fn day_number(date: &str) -> i64 {
    let d: String = date.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() < 8 {
        return 0;
    }
    let (y, m, dd): (i64, i64, i64) = (
        d[0..4].parse().unwrap_or(1970),
        d[4..6].parse().unwrap_or(1),
        d[6..8].parse().unwrap_or(1),
    );
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn day_of_month(days: i64) -> u32 {
    let s = crate::util::date_of(days);
    s[8..10].parse().unwrap_or(1)
}

/// the finished backups in `dest`, folders and zips, oldest first
pub fn backups(dest: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(dest)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let n = p.file_name().unwrap_or_default().to_string_lossy();
                    n.starts_with("HomeSuite-backup-")
                        && !n.ends_with(".part")
                        && (p.is_dir() || n.ends_with(".zip"))
                })
                .collect()
        })
        .unwrap_or_default();
    all.sort();
    all
}

fn newest_backup_day(dest: &Path) -> Option<i64> {
    backups(dest)
        .iter()
        .filter_map(|p| {
            let n = p.file_name()?.to_string_lossy().to_string();
            Some(day_number(n.strip_prefix("HomeSuite-backup-")?.get(..8)?))
        })
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days() {
        assert_eq!(day_number("1970-01-01"), 0);
        assert_eq!(day_number("2026-12-05"), 20792);
        assert_eq!(crate::util::date_of(20792), "2026-12-05");
        // 2026-12-05 is a Saturday
        assert_eq!((20792 + 4i64).rem_euclid(7), 6);
        assert_eq!(day_of_month(20792), 5);
    }

    #[test]
    fn plans() {
        let p = |s: &str| Plan::parse(s, "03:00").map(|p| p.rule);
        assert_eq!(p("daily"), Some(Rule::Every(1)));
        assert_eq!(p(""), Some(Rule::Every(1)));
        assert_eq!(p("mingguan"), Some(Rule::Every(7)));
        assert_eq!(p("every 3 days"), Some(Rule::Every(3)));
        assert_eq!(p("3 hari"), Some(Rule::Every(3)));
        assert_eq!(p("senin,kamis"), Some(Rule::Weekdays(vec![1, 4])));
        assert_eq!(p("Mon Thu"), Some(Rule::Weekdays(vec![1, 4])));
        assert_eq!(p("1,15"), Some(Rule::MonthDays(vec![1, 15])));
        assert_eq!(p("bulanan"), Some(Rule::MonthDays(vec![1])));
        assert_eq!(p("off"), None);
        let plan = Plan::parse("every 3 days", "03:00").unwrap();
        assert!(plan.due(100, None));
        assert!(!plan.due(102, Some(100)));
        assert!(plan.due(103, Some(100)));
        let w = Plan::parse("sabtu", "03:00").unwrap();
        assert!(w.due(20792, None));
        assert!(!w.due(20793, None));
        assert_eq!(Plan::parse("daily", "21:30").unwrap().at, (21, 30));
    }
}

/// HomeSuite-backup-<date>_<time><ext>, with -2, -3… when that minute has one already
fn new_name(dest: &Path, ext: &str) -> String {
    let stamp = timestamp().replace([':', ' ', '-'], "");
    let base = format!("HomeSuite-backup-{}_{}", &stamp[..8], &stamp[8..12]);
    let mut name = format!("{base}{ext}");
    let mut n = 1;
    while dest.join(&name).exists() {
        n += 1;
        name = format!("{base}-{n}{ext}");
    }
    name
}

/// the newest `keep` stay
fn prune(dest: &Path, keep: usize) {
    let mut all = backups(dest);
    while all.len() > keep {
        let old = all.remove(0);
        if old.is_dir() {
            remove_tree(&old);
        } else {
            let _ = fs::remove_file(&old);
        }
    }
}

/// removes a folder, also when it holds read-only files (a git checkout's objects, on Windows)
fn remove_tree(p: &Path) {
    if fs::remove_dir_all(p).is_ok() {
        return;
    }
    fn writable(p: &Path) {
        let Ok(rd) = fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                writable(&e.path());
            } else if let Ok(m) = e.metadata() {
                let mut perm = m.permissions();
                if perm.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)]
                    perm.set_readonly(false);
                    let _ = fs::set_permissions(e.path(), perm);
                }
            }
        }
    }
    writable(p);
    let _ = fs::remove_dir_all(p);
}

/// written once by the app that owns it and never changed afterwards: safe to share between the
/// data folder and its backups as a hard link
fn write_once(rel: &str) -> bool {
    // the chat server's pictures and files, its database's tables, and downloaded manga
    rel.starts_with("chat/homeserver/media/")
        || (rel.starts_with("chat/homeserver/")
            && (rel.ends_with(".sst") || rel.ends_with(".blob")))
        || rel.starts_with("manga/downloads/")
}

/// seldom changed (pictures, videos, archives): an unchanged one is shared with the last backup.
/// Not with the data folder, where it could be edited in place. Databases are never shared.
fn lasting(rel: &str) -> bool {
    let ext = rel
        .rsplit('/')
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    write_once(rel)
        || matches!(
            ext.as_str(),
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
                | "ogg"
                | "opus"
                | "flac"
                | "cbz"
                | "cbr"
                | "zip"
                | "7z"
                | "jar"
                | "apk"
                | "pdf"
        )
}

/// every folder and file under `base` that a backup keeps, as "a/b/c"
fn list(base: &Path, skip: fn(&str) -> bool) -> (Vec<String>, Vec<String>) {
    fn walk(
        dir: &Path,
        rel: &str,
        skip: fn(&str) -> bool,
        d: &mut Vec<String>,
        f: &mut Vec<String>,
    ) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            let r = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if skip(&r) {
                continue;
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                d.push(r.clone());
                walk(&e.path(), &r, skip, d, f);
            } else if t.is_file() {
                f.push(r);
            }
        }
    }
    let (mut d, mut f) = (vec![], vec![]);
    walk(base, "", skip, &mut d, &mut f);
    (d, f)
}

/// runs `work` for every item, a few at a time (many small files spend their time waiting)
fn in_parallel<T: Sync>(items: &[T], work: impl Fn(&T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4.min(items.len()) {
            s.spawn(|| {
                while let Some(item) = items.get(next.fetch_add(1, Ordering::SeqCst)) {
                    work(item);
                }
            });
        }
    });
}

/// same size and time of last change
fn same(a: &Path, b: &Path) -> bool {
    let (Ok(a), Ok(b)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    let (Ok(x), Ok(y)) = (a.modified(), b.modified()) else {
        return false;
    };
    let apart = x
        .duration_since(y)
        .or_else(|_| y.duration_since(x))
        .unwrap_or_default();
    // FAT keeps the time to two seconds
    a.len() == b.len() && apart <= Duration::from_secs(2)
}

/// a copy with the original's time of last change (Windows keeps it by itself)
fn copy_file(from: &Path, to: &Path) -> io::Result<u64> {
    #[cfg(not(windows))]
    let changed = fs::metadata(from)?.modified()?;
    let n = fs::copy(from, to)?;
    #[cfg(not(windows))]
    fs::OpenOptions::new()
        .write(true)
        .open(to)?
        .set_modified(changed)?;
    Ok(n)
}

/// a folder backup in the making: `<name>.part` until it is complete
pub struct Snapshot {
    data: PathBuf,
    dest: PathBuf,
    part: PathBuf,
    previous: Option<PathBuf>,
    linked: AtomicUsize,
    copied: AtomicUsize,
}

impl Snapshot {
    pub fn begin(data: &Path, dest: &Path) -> Result<Snapshot, String> {
        fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        // what an interrupted backup left
        for e in fs::read_dir(dest).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with("HomeSuite-backup-") && n.ends_with(".part") {
                if e.path().is_dir() {
                    remove_tree(&e.path());
                } else {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        let previous = backups(dest).into_iter().rfind(|p| p.is_dir());
        let part = dest.join(format!("{}.part", new_name(dest, "")));
        fs::create_dir_all(&part).map_err(|e| format!("{}: {e}", part.display()))?;
        Ok(Snapshot {
            data: data.to_path_buf(),
            dest: dest.to_path_buf(),
            part,
            previous,
            linked: AtomicUsize::new(0),
            copied: AtomicUsize::new(0),
        })
    }

    /// puts one file into the backup; false when it could not be read
    fn put(&self, rel: &str) -> bool {
        let (from, to) = (self.data.join(rel), self.part.join(rel));
        if lasting(rel) {
            // the data folder's own file (same drive), or the last backup's unchanged copy
            let linked = (write_once(rel) && fs::hard_link(&from, &to).is_ok())
                || self.previous.as_ref().is_some_and(|p| {
                    let old = p.join(rel);
                    same(&from, &old) && fs::hard_link(&old, &to).is_ok()
                });
            if linked {
                self.linked.fetch_add(1, Ordering::Relaxed);
                return true;
            }
        }
        let ok = copy_file(&from, &to).is_ok();
        if ok {
            self.copied.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// the files that never change, which is safe while the apps run
    pub fn copy_lasting(&self) {
        let (dirs, files) = list(&self.data, excluded);
        for d in &dirs {
            let _ = fs::create_dir_all(self.part.join(d));
        }
        let lasting: Vec<String> = files.into_iter().filter(|f| lasting(f)).collect();
        in_parallel(&lasting, |f| {
            self.put(f);
        });
    }

    /// everything else, and what changed meanwhile; only with the apps stopped
    pub fn finish(self, keep: usize) -> Result<(PathBuf, u64), String> {
        let (dirs, files) = list(&self.data, excluded);
        for d in &dirs {
            fs::create_dir_all(self.part.join(d)).map_err(|e| e.to_string())?;
        }
        // what was removed or renamed since the first pass must not be in the backup
        let (now, have) = (
            files.iter().collect::<HashSet<_>>(),
            list(&self.part, |_| false).1,
        );
        for f in have.iter().filter(|f| !now.contains(f)) {
            let _ = fs::remove_file(self.part.join(f));
        }
        let skipped = AtomicUsize::new(0);
        in_parallel(&files, |f| {
            let to = self.part.join(f);
            if to.exists() {
                if same(&self.data.join(f), &to) {
                    return;
                }
                // never written into: it may be shared with the data folder or the last backup
                let _ = fs::remove_file(&to);
            }
            if !self.put(f) {
                skipped.fetch_add(1, Ordering::Relaxed);
            }
        });
        let skipped = skipped.into_inner();
        if skipped > 0 {
            say!(
                "backup",
                "{skipped} files could not be read and were left out"
            );
        }
        say!(
            "backup",
            "{} files linked (no copy needed), {} copied",
            self.linked.load(Ordering::Relaxed),
            self.copied.load(Ordering::Relaxed)
        );
        let size = list(&self.part, |_| false)
            .1
            .iter()
            .filter_map(|f| fs::metadata(self.part.join(f)).ok())
            .map(|m| m.len())
            .sum();
        let name = self.part.file_name().unwrap().to_string_lossy();
        let out = self.dest.join(name.trim_end_matches(".part"));
        fs::rename(&self.part, &out).map_err(|e| e.to_string())?;
        prune(&self.dest, keep);
        Ok((out, size))
    }
}

/// writes HomeSuite-backup-<date>_<time>.zip into `dest`, keeping the newest `keep`
pub fn write_zip(data: &Path, dest: &Path, keep: usize) -> Result<(PathBuf, u64), String> {
    fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let name = new_name(dest, ".zip");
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
    prune(dest, keep);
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
                .compression_level(if packed { None } else { Some(1) })
                .large_file(len >= 0xffff_0000);
            z.start_file(rel, opts)?;
            if io::copy(&mut f, z).is_err() {
                *skipped += 1;
            }
        }
    }
    Ok(())
}

/// a zip path made safe for this system: on Windows, characters and names it refuses are replaced
fn portable_path(rel: &str) -> PathBuf {
    rel.split(['/', '\\'])
        .filter(|c| !c.is_empty() && *c != "." && *c != "..")
        .map(|c| {
            if cfg!(windows) {
                windows_name(c)
            } else {
                c.to_string()
            }
        })
        .collect()
}

fn windows_name(c: &str) -> String {
    let mut n: String = c
        .chars()
        .map(|ch| {
            if "<>:\"|?*".contains(ch) || (ch as u32) < 32 {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let kept = n.trim_end_matches(['.', ' ']).len();
    let cut = n.len() - kept;
    n.truncate(kept);
    n.push_str(&"_".repeat(cut));
    let stem = n.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        n.insert(0, '_');
    }
    n
}

#[cfg(test)]
mod portable {
    #[test]
    fn names() {
        assert_eq!(super::windows_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(super::windows_name("con.txt"), "_con.txt");
        assert_eq!(super::windows_name("x. "), "x__");
        assert_eq!(super::windows_name("normal.db"), "normal.db");
    }
}

/// the data folder's name with something after it, beside it
fn beside(data: &Path, what: &str) -> PathBuf {
    data.with_file_name(format!(
        "{}.{what}",
        data.file_name().unwrap().to_string_lossy()
    ))
}

/// moves the current data folder aside; `keep` is where to
fn move_aside(data: &Path, keep: &Path) -> Result<(), String> {
    // this program's own log is in data\logs; a virus scanner may hold a file for a moment too
    crate::util::close_log();
    let mut moved = fs::rename(data, keep);
    for _ in 0..10 {
        if moved.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        moved = fs::rename(data, keep);
    }
    moved.map_err(|e| {
        crate::util::open_log(&data.join("logs").join("homesuite.log"));
        format!("could not move the current data folder aside (is HomeSuite still running?): {e}")
    })
}

/// makes `new` the data folder; the current one is kept beside it as data.before-restore-<time>
fn swap(new: &Path, data: &Path) -> Result<PathBuf, String> {
    let stamp = timestamp().replace([':', ' ', '-'], "");
    let mut keep = beside(data, &format!("before-restore-{stamp}"));
    let mut n = 1;
    while keep.exists() {
        n += 1;
        keep = beside(data, &format!("before-restore-{stamp}-{n}"));
    }
    let had = data.exists();
    if had {
        move_aside(data, &keep)?;
    }
    if let Err(e) = fs::rename(new, data) {
        if had {
            let _ = fs::rename(&keep, data);
        }
        crate::util::open_log(&data.join("logs").join("homesuite.log"));
        return Err(format!("could not move {} into place: {e}", new.display()));
    }
    // what a backup leaves out (logs, the old VS Code server program) is carried over
    for rel in ["logs", "code/cli", "code/cli-data"] {
        let (from, to) = (keep.join(rel), data.join(rel));
        if from.exists() && !to.exists() {
            let _ = fs::create_dir_all(to.parent().unwrap());
            let _ = fs::rename(&from, &to);
        }
    }
    crate::util::open_log(&data.join("logs").join("homesuite.log"));
    Ok(keep)
}

/// puts a backup back, a folder or a zip
pub fn restore(from: &Path, data: &Path) -> Result<PathBuf, String> {
    if from.is_dir() {
        restore_folder(from, data)
    } else {
        restore_zip(from, data)
    }
}

/// a folder backup is moved into place (it is then the data folder, no longer a backup); from
/// another drive it is copied, and stays
fn restore_folder(from: &Path, data: &Path) -> Result<PathBuf, String> {
    let from = fs::canonicalize(from).map_err(|e| format!("{}: {e}", from.display()))?;
    if ![
        "chat", "caddy", "rss", "manga", "files", "search", "tubehaus",
    ]
    .iter()
    .any(|d| from.join(d).is_dir())
    {
        return Err(format!("{} is not a HomeSuite backup", from.display()));
    }
    if let Ok(d) = fs::canonicalize(data) {
        if d.starts_with(&from) || from.starts_with(&d) {
            return Err("that folder is the data folder itself, or inside it".into());
        }
    }
    // a rename tells whether it is on the same drive, and costs nothing
    let staging = beside(data, "restoring");
    if staging.exists() {
        remove_tree(&staging);
    }
    if fs::rename(&from, &staging).is_ok() {
        return swap(&staging, data).inspect_err(|_| {
            let _ = fs::rename(&staging, &from);
        });
    }
    let (dirs, files) = list(&from, |_| false);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    for d in &dirs {
        fs::create_dir_all(staging.join(d)).map_err(|e| e.to_string())?;
    }
    let failed = Mutex::new(None);
    in_parallel(&files, |f| {
        if let Err(e) = copy_file(&from.join(f), &staging.join(f)) {
            *failed.lock().unwrap() = Some(format!("{f}: {e}"));
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(format!(
            "restore stopped, the current data is untouched: {e}"
        ));
    }
    swap(&staging, data)
}

fn restore_zip(zip_path: &Path, data: &Path) -> Result<PathBuf, String> {
    let open = || -> Result<zip::ZipArchive<BufReader<File>>, String> {
        let f = File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
        zip::ZipArchive::new(BufReader::with_capacity(1 << 16, f))
            .map_err(|e| format!("not a HomeSuite backup: {e}"))
    };
    let count = open()?.len();
    let staging = beside(data, "restoring");
    if staging.exists() {
        remove_tree(&staging);
    }
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    // several readers, each with its own place in the file
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(None);
    let unpack = || -> Result<(), String> {
        let mut z = open()?;
        loop {
            let i = next.fetch_add(1, Ordering::SeqCst);
            if i >= count || failed.lock().unwrap().is_some() {
                return Ok(());
            }
            let mut e = z.by_index(i).map_err(|e| e.to_string())?;
            let Some(rel) = e.enclosed_name() else {
                continue;
            };
            // a backup made on Linux can hold names Windows refuses; Windows and Linux backups both use '/'
            let out = staging.join(portable_path(&rel.to_string_lossy()));
            if e.is_dir() {
                let _ = fs::create_dir_all(&out);
                continue;
            }
            if let Some(d) = out.parent() {
                fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            let o = File::create(&out).map_err(|e| e.to_string())?;
            let mut o = BufWriter::with_capacity(1 << 18, o);
            io::copy(&mut e, &mut o).map_err(|e| e.to_string())?;
            io::Write::flush(&mut o).map_err(|e| e.to_string())?;
        }
    };
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                if let Err(e) = unpack() {
                    *failed.lock().unwrap() = Some(e);
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(format!(
            "restore stopped, the current data is untouched: {e}"
        ));
    }
    swap(&staging, data)
}

#[cfg(test)]
mod snapshots {
    use super::*;

    fn write(p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    #[test]
    fn backup_and_restore() {
        let root = std::env::temp_dir().join(format!("hs-snap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (data, dest) = (root.join("data"), root.join("backups"));
        write(&data.join("chat/homeserver/000001.sst"), "table");
        write(&data.join("chat/whatsapp/whatsapp.db"), "one");
        write(&data.join("manga/downloads/a.jpg"), "picture");
        write(&data.join("logs/homesuite.log"), "log");
        write(&data.join("chat/gomuks/cache/x.jpg"), "cache");
        write(&data.join("files/doc.pdf"), "draft");

        let first = Snapshot::begin(&data, &dest).unwrap();
        first.copy_lasting();
        // made and removed between the two passes
        fs::remove_file(data.join("manga/downloads/a.jpg")).unwrap();
        write(&data.join("manga/downloads/b.jpg"), "another");
        let (first, size) = first.finish(3).unwrap();
        assert_eq!(size, "table".len() as u64 + 3 + 7 + 5);
        assert!(first.join("manga/downloads/b.jpg").exists());
        assert!(!first.join("manga/downloads/a.jpg").exists());
        assert!(!first.join("logs").exists() && !first.join("chat/gomuks/cache").exists());

        // a database or a document written again must not change the earlier backup
        write(&data.join("chat/whatsapp/whatsapp.db"), "two!");
        write(&data.join("files/doc.pdf"), "final");
        let (second, _) = Snapshot::begin(&data, &dest).unwrap().finish(3).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            fs::read_to_string(first.join("chat/whatsapp/whatsapp.db")).unwrap(),
            "one"
        );

        assert_eq!(
            fs::read_to_string(first.join("files/doc.pdf")).unwrap(),
            "draft"
        );

        write(&data.join("chat/whatsapp/whatsapp.db"), "three");
        let kept = restore(&second, &data).unwrap();
        assert!(!second.exists());
        assert_eq!(
            fs::read_to_string(data.join("chat/whatsapp/whatsapp.db")).unwrap(),
            "two!"
        );
        assert_eq!(
            fs::read_to_string(kept.join("chat/whatsapp/whatsapp.db")).unwrap(),
            "three"
        );
        assert_eq!(
            fs::read_to_string(data.join("logs/homesuite.log"))
                .unwrap()
                .lines()
                .next(),
            Some("log")
        );

        // and the zip way
        let (z, _) = write_zip(&data, &dest, 3).unwrap();
        write(&data.join("chat/whatsapp/whatsapp.db"), "four");
        restore(&z, &data).unwrap();
        assert_eq!(
            fs::read_to_string(data.join("chat/whatsapp/whatsapp.db")).unwrap(),
            "two!"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
