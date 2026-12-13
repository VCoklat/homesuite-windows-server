//! Backups: the data folder (chats, manga library, TubeHaus, RSS,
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

/// left out: what is made again or fetched again by itself (caches, temp files, logs, the video cache, and
/// the VS Code server program that versions before 0.4 fetched)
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
        for (s, _) in was {
            s.resume();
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

fn newest_backup_day(dest: &Path) -> Option<i64> {
    fs::read_dir(dest)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let d = n.strip_prefix("HomeSuite-backup-")?.get(..8)?.to_string();
            n.ends_with(".zip").then(|| day_number(&d))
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
        // a backup made on Linux can hold names Windows refuses; Windows and Linux backups both use '/'
        let out = staging.join(portable_path(&rel.to_string_lossy()));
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
        // what a backup leaves out (logs, the old VS Code server program) is carried over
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
