//! Logging, settings (homesuite.env), small helpers shared by every part.
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

/// the file, and how large it is by now
static LOG: Mutex<Option<(File, u64)>> = Mutex::new(None);
static LOG_AT: OnceLock<PathBuf> = OnceLock::new();

pub fn open_log(path: &Path) {
    if let Some(d) = path.parent() {
        let _ = fs::create_dir_all(d);
    }
    let _ = LOG_AT.set(path.to_path_buf());
    *LOG.lock().unwrap() = begin_log(path);
}

/// empties the log and the one before it: something in them should not have been written down
pub fn forget_log() {
    if let Some(p) = LOG_AT.get() {
        // (the log is only open for adding to it, which on Windows does not allow emptying it)
        let _ = File::create(p);
        let _ = fs::remove_file(p.with_extension("log.old"));
    }
}

/// lets go of the log file (Windows cannot move a folder while a file in it is open)
pub fn close_log() {
    *LOG.lock().unwrap() = None;
}

/// The window with the log, written by a thread of its own: a window that takes nothing for a while (someone marks text in
/// it) then holds up nobody. What does not fit in the queue is left out of the window; the file has all of it.
fn shown() -> &'static (SyncSender<String>, AtomicUsize) {
    static SHOWN: OnceLock<(SyncSender<String>, AtomicUsize)> = OnceLock::new();
    SHOWN.get_or_init(|| {
        let (to, from) = sync_channel::<String>(2000);
        std::thread::spawn(move || {
            for line in from {
                let _ = writeln!(std::io::stdout(), "{line}");
                shown().1.fetch_sub(1, Ordering::SeqCst);
            }
        });
        (to, AtomicUsize::new(0))
    })
}

/// before the program ends: the last lines still reach the window, if it takes them
pub fn show_the_rest() {
    for _ in 0..50 {
        if shown().1.load(Ordering::SeqCst) == 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A click into the window marks text there, and as long as something is marked, Windows lets no program write to it.
/// Off: with Edit > Mark in the window's menu it still goes, on purpose.
pub fn no_marking_by_accident() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_EXTENDED_FLAGS,
            ENABLE_QUICK_EDIT_MODE, STD_INPUT_HANDLE,
        };
        let h = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = 0;
        if GetConsoleMode(h, &mut mode) != 0 {
            SetConsoleMode(h, (mode | ENABLE_EXTENDED_FLAGS) & !ENABLE_QUICK_EDIT_MODE);
        }
    }
}

const LOG_MOST: u64 = 20 << 20;

pub fn say(tag: &str, msg: &str) {
    let line = format!("[{tag}] {msg}");
    {
        let mut log = LOG.lock().unwrap();
        if let Some((f, size)) = log.as_mut() {
            let whole = format!("{} {line}\n", timestamp());
            let _ = f.write_all(whole.as_bytes());
            *size += whole.len() as u64;
            if *size > LOG_MOST {
                // (closed first: Windows does not rename an open file)
                *log = None;
                if let Some(p) = LOG_AT.get() {
                    *log = begin_log(p);
                }
            }
        }
    }
    let (to, waiting) = shown();
    waiting.fetch_add(1, Ordering::SeqCst);
    if to.try_send(line).is_err() {
        waiting.fetch_sub(1, Ordering::SeqCst);
    }
}

/// a log over 20 MB starts again (the previous one is kept as .old)
fn begin_log(path: &Path) -> Option<(File, u64)> {
    let size = || fs::metadata(path).map_or(0, |m| m.len());
    if size() > LOG_MOST {
        let _ = fs::rename(path, path.with_extension("log.old"));
    }
    // (if it could not be renamed: not again for every line)
    let from = size();
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()?;
    Some((f, if from > LOG_MOST { 0 } else { from }))
}

#[macro_export]
macro_rules! say {
    ($tag:expr, $($a:tt)*) => { $crate::util::say($tag, &format!($($a)*)) };
}

/// does this PC run on its battery now?
pub fn on_battery() -> bool {
    #[cfg(windows)]
    unsafe {
        let mut s = std::mem::zeroed();
        // 0: not plugged in, 1: plugged in, 255: not known
        return windows_sys::Win32::System::Power::GetSystemPowerStatus(&mut s) != 0
            && s.ACLineStatus == 0;
    }
    #[cfg(unix)]
    {
        let read = |p: PathBuf, f: &str| {
            fs::read_to_string(p.join(f)).map_or(String::new(), |s| s.trim().to_string())
        };
        let mut without = false;
        for d in fs::read_dir("/sys/class/power_supply")
            .into_iter()
            .flatten()
            .flatten()
        {
            match read(d.path(), "type").as_str() {
                "Mains" | "USB" if read(d.path(), "online") == "1" => return false,
                // of a mouse or a pen it says "Device"
                "Battery" if read(d.path(), "scope") != "Device" => {
                    without |= read(d.path(), "status") == "Discharging"
                }
                _ => {}
            }
        }
        without
    }
}

/// local time on Windows, UTC elsewhere: "2026-12-05 08:01:02"
pub fn timestamp() -> String {
    #[cfg(windows)]
    unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        return format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
    }
    #[allow(unreachable_code)]
    {
        let s = now_secs() as i64;
        let (y, m, d) = civil(s.div_euclid(86400));
        let r = s.rem_euclid(86400);
        format!(
            "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
            r / 3600,
            r / 60 % 60,
            r % 60
        )
    }
}

/// (hour, minute) now, local time on Windows
pub fn local_hm() -> (u32, u32) {
    let t = timestamp();
    (
        t[11..13].parse().unwrap_or(0),
        t[14..16].parse().unwrap_or(0),
    )
}

/// minutes this PC's clock is ahead of UTC
pub fn local_offset() -> i64 {
    #[cfg(windows)]
    {
        let t = timestamp();
        let n = |r: std::ops::Range<usize>| t[r].parse::<i64>().unwrap_or(0);
        let day = (now_secs() as i64).div_euclid(86400);
        let days = (day - 1..=day + 1)
            .find(|&d| date_of(d) == t[..10])
            .unwrap_or(day);
        let local = days * 1440 + n(11..13) * 60 + n(14..16);
        // time zones go by quarters of an hour
        let diff = local - (now_secs() as i64).div_euclid(60);
        return (diff as f64 / 15.0).round() as i64 * 15;
    }
    #[cfg(unix)]
    unsafe {
        let now = now_secs() as libc::time_t;
        let mut t = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        return t.tm_gmtoff as i64 / 60;
    }
}

/// days since 1970-01-01 as "YYYY-MM-DD"
pub fn date_of(days: i64) -> String {
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// how many bytes are free on the disk of this folder
pub fn free_disk(dir: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let d: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut n = 0u64;
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                d.as_ptr(),
                &mut n,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(n)
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let d = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        (unsafe { libc::statvfs(d.as_ptr(), &mut s) } == 0)
            .then(|| s.f_bavail as u64 * s.f_frsize as u64)
    }
}

/// all the memory of this PC, in bytes
pub fn memory() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m.ullTotalPhys)
    }
    #[cfg(unix)]
    {
        fs::read_to_string("/proc/meminfo")
            .ok()?
            .lines()
            .find_map(|l| l.strip_prefix("MemTotal:"))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
            .map(|k| k * 1024)
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// homesuite.env (and the real environment, which wins)
#[derive(Clone, Default)]
pub struct Cfg {
    pub map: BTreeMap<String, String>,
}

impl Cfg {
    pub fn load(files: &[PathBuf]) -> Cfg {
        let mut map = BTreeMap::new();
        for p in files {
            if let Ok(text) = fs::read_to_string(p) {
                for raw in text.trim_start_matches('\u{feff}').lines() {
                    let line = raw.trim();
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    let Some((k, v)) = line.split_once('=') else {
                        continue;
                    };
                    let mut k = k.trim();
                    if k.len() > 4 && k[..4].eq_ignore_ascii_case("set ") {
                        k = k[4..].trim();
                    }
                    let mut v = v.trim();
                    if v.len() >= 2
                        && (v.starts_with('"') && v.ends_with('"')
                            || v.starts_with('\'') && v.ends_with('\''))
                    {
                        v = &v[1..v.len() - 1];
                    } else if let Some(i) = v.find(" #") {
                        v = v[..i].trim_end();
                    }
                    map.insert(k.to_string(), v.to_string());
                }
            }
        }
        const PREFIXES: &[&str] = &[
            "HOMESUITE_",
            "PORTAL_",
            "CHAT_",
            "OFFICE_",
            "PDF_",
            "SEARCH_",
            "DEGOOG_",
            "BACKUP_",
            "HOTSPOT_",
            "TUBEHAUS_",
            "HT_",
            "REDLIB_",
            "RSS_",
            "FILES_",
            "MANGA_",
            "PLAYER_",
            "GAME_",
            "GAMES_",
            "ASISTEN_",
        ];
        for (k, v) in std::env::vars() {
            if map.contains_key(&k) || PREFIXES.iter().any(|p| k.starts_with(p)) {
                map.insert(k, v);
            }
        }
        Cfg { map }
    }

    pub fn get(&self, k: &str) -> Option<&str> {
        self.map
            .get(k)
            .map(|s| s.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn str(&self, k: &str, default: &str) -> String {
        self.get(k).unwrap_or(default).to_string()
    }

    pub fn on(&self, k: &str) -> bool {
        self.on_or(k, true)
    }

    pub fn on_or(&self, k: &str, default: bool) -> bool {
        match self.map.get(k) {
            None => default,
            Some(v) => !matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "0" | "off" | "false" | "no" | ""
            ),
        }
    }

    pub fn num(&self, k: &str, default: u64) -> u64 {
        self.get(k)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(default)
    }

    pub fn port(&self, k: &str, default: u16) -> u16 {
        self.get(k)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(default)
    }
}

/// of this release
pub const VERSION: &str = match option_env!("HOMESUITE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// does something listen on this port of the PC?
pub fn port_busy(port: u16) -> bool {
    // Windows asks a port where nobody listens again and again before it says so: each took the whole 400 ms at every
    // start. One that can be had is free, and that is known at once. (Both: Windows gives one of them away while
    // somebody has the other. The second does not listen: Windows would ask the person whether it may.)
    #[cfg(windows)]
    if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() && free_everywhere(port) {
        return false;
    }
    TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(400),
    )
    .is_ok()
}

#[cfg(windows)]
fn free_everywhere(port: u16) -> bool {
    use socket2::{Domain, Socket, Type};
    Socket::new(Domain::IPV4, Type::STREAM, None)
        .and_then(|s| s.bind(&SocketAddr::from(([0, 0, 0, 0], port)).into()))
        .is_ok()
}

pub fn random_token(bytes: usize) -> String {
    use base64::Engine;
    use rand::RngCore;
    let mut b = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// the secret in `file`; made (random) on first use
pub fn secret_file(file: &Path, bytes: usize) -> String {
    if let Ok(s) = fs::read_to_string(file) {
        let s = s.trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    let s = random_token(bytes);
    if let Some(d) = file.parent() {
        let _ = fs::create_dir_all(d);
    }
    let _ = fs::write(file, format!("{s}\n"));
    s
}

/// this PC's name and IPv4 addresses (LAN, Tailscale, ...), for the https certificate and the start page
pub fn local_addresses() -> Vec<String> {
    let mut names: Vec<String> = vec!["localhost".into(), "127.0.0.1".into()];
    let host = hostname();
    if !host.is_empty() {
        names.push(host.to_lowercase());
    }
    if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
        if s.connect("10.255.255.255:1").is_ok() {
            if let Ok(a) = s.local_addr() {
                names.push(a.ip().to_string());
            }
        }
    }
    #[cfg(windows)]
    if let Ok(out) = hidden_command("ipconfig").output() {
        let text = String::from_utf8_lossy(&out.stdout);
        let re = regex_lite::Regex::new(r"IPv4[^:\r\n]*:\s*([0-9.]+)").unwrap();
        for c in re.captures_iter(&text) {
            names.push(c[1].to_string());
        }
    }
    #[cfg(unix)]
    if let Ok(out) = std::process::Command::new("hostname").arg("-I").output() {
        for ip in String::from_utf8_lossy(&out.stdout).split_whitespace() {
            if ip.contains('.') {
                names.push(ip.to_string());
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    names.retain(|n| !n.is_empty() && !n.starts_with("169.254.") && seen.insert(n.clone()));
    names
}

pub fn lan_ip(hosts: &[String]) -> Option<String> {
    hosts
        .iter()
        .find(|h| is_ipv4(h) && *h != "127.0.0.1")
        .cloned()
}

pub fn is_ipv4(s: &str) -> bool {
    s.parse::<std::net::Ipv4Addr>().is_ok()
}

pub fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()))
        .unwrap_or_default()
}

/// a command that opens no console window on Windows
pub fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// the same for work that nobody waits for: everything else on the PC goes before it
pub fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = hidden_command(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000 | 0x0000_4000); // CREATE_NO_WINDOW, BELOW_NORMAL_PRIORITY_CLASS
    }
    c
}

pub fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn yaml_str(s: &str) -> String {
    toml_str(s)
}

/// the fixed (local) drives other than the Windows drive, like ["D:\\", "E:\\"]
pub fn other_drives() -> Vec<String> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
        let mask = GetLogicalDrives();
        let system = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".into())
            .to_uppercase();
        let mut out = vec![];
        for (i, letter) in ('A'..='Z').enumerate() {
            let d = format!("{letter}:");
            if mask >> i & 1 == 1 && d != system {
                let w: Vec<u16> = format!("{d}\\").encode_utf16().chain(Some(0)).collect();
                if GetDriveTypeW(w.as_ptr()) == 3 {
                    out.push(format!("{d}\\"));
                }
            }
        }
        return out;
    }
    #[cfg(not(windows))]
    vec![]
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// lowers this thread's priority (background work that must not slow the apps down)
pub fn background_thread() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_IDLE,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_IDLE);
    }
    #[cfg(unix)]
    unsafe {
        libc::nice(10);
    }
}

/// copies a file or a whole folder (made as needed)
pub fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        // a file at the top (TubeHaus' config.json) goes into a folder that may not exist yet
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(from, to).map(|_| ())
    }
}

/// \\?\C:\... (what canonicalize gives on Windows) as plain C:\...
pub fn strip_unc(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

#[cfg(test)]
mod port_tests {
    use super::*;

    #[test]
    fn who_listens() {
        for at in ["127.0.0.1", "0.0.0.0"] {
            let l = std::net::TcpListener::bind((at, 0)).unwrap();
            let p = l.local_addr().unwrap().port();
            assert!(port_busy(p), "{at}");
            drop(l);
            let t = std::time::Instant::now();
            assert!(!port_busy(p), "{at}");
            assert!(
                t.elapsed() < Duration::from_millis(200),
                "{:?}",
                t.elapsed()
            );
        }
    }
}
