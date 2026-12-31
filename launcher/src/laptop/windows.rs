//! Windows: processes, services, what starts with it, planned tasks. Read with the ways that need no administrator;
//! only a change to a service or to something of every user asks for one.
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::parse::{health, noted, tasks};
use super::{Battery, Facts, Job, Proc, Service, Start, Starter};
use crate::util::hidden_command;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

unsafe fn text(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// what a program of Windows says
fn said(exe: &str, args: &[&str]) -> String {
    hidden_command(exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_or(String::new(), |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        })
}

// ------------------------------------------------------------------------------------------- processes
#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(class: u32, to: *mut c_void, len: u32, need: *mut u32) -> i32;
}

/// one process as the kernel tells it (SYSTEM_PROCESS_INFORMATION, 64 bit)
#[repr(C)]
struct Raw {
    next: u32,
    threads: u32,
    private_set: i64,
    _faults: [u32; 2],
    _cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name_len: u16,
    _name_max: u16,
    name: *const u16,
    _priority: i32,
    pid: usize,
    _parent: usize,
    _handles: u32,
    session: u32,
    _key: usize,
    _virtual: [usize; 2],
    _page_faults: u32,
    _sets: [usize; 2],
    _quotas: [usize; 4],
    _pagefile: [usize; 2],
    _private: usize,
    _operations: [i64; 3],
    read: i64,
    written: i64,
    _other: i64,
}

pub fn processes() -> Vec<Proc> {
    let mut buf: Vec<u64> = vec![0; 1 << 16];
    let mut need = 0u32;
    loop {
        let len = (buf.len() * 8) as u32;
        // 5: SystemProcessInformation
        let r = unsafe { NtQuerySystemInformation(5, buf.as_mut_ptr().cast(), len, &mut need) };
        if r == 0 {
            break;
        }
        // STATUS_INFO_LENGTH_MISMATCH
        if r as u32 != 0xC000_0004 || buf.len() > 1 << 23 {
            return vec![];
        }
        buf = vec![0; (need as usize / 8 + 8192).max(buf.len() * 2)];
    }
    let mut l = vec![];
    let mut at = buf.as_ptr().cast::<u8>();
    loop {
        let p = unsafe { &*at.cast::<Raw>() };
        // 0 is what is left over, 4 the system itself
        if p.pid > 4 && !p.name.is_null() {
            let name = unsafe { std::slice::from_raw_parts(p.name, usize::from(p.name_len) / 2) };
            l.push(Proc {
                pid: p.pid as u32,
                born: p.created as u64,
                name: String::from_utf16_lossy(name),
                path: String::new(),
                cpu_ms: ((p.user + p.kernel) / 10_000) as u64,
                ram: p.private_set.max(0) as u64,
                disk: (p.read + p.written).max(0) as u64,
                units: vec![],
            });
        }
        if p.next == 0 {
            break;
        }
        at = unsafe { at.add(p.next as usize) };
    }
    l
}

pub fn path_of(pid: u32) -> String {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return String::new();
        }
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n);
        CloseHandle(h);
        if ok == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&b[..n as usize])
        }
    }
}

// -------------------------------------------------------------------------------------------- services
struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn manager(rights: u32) -> Option<Handle> {
    let h = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), rights) };
    (!h.is_null()).then_some(Handle(h))
}

/// all of them, without how they start
fn listed() -> Vec<Service> {
    let Some(m) = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE) else {
        return vec![];
    };
    let mut out = vec![];
    let mut buf: Vec<u64> = vec![0; 1 << 15];
    let mut go_on = 0u32;
    loop {
        let (mut need, mut n) = (0u32, 0u32);
        let ok = unsafe {
            EnumServicesStatusExW(
                m.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut need,
                &mut n,
                &mut go_on,
                std::ptr::null(),
            )
        };
        let more = ok == 0 && unsafe { GetLastError() } == ERROR_MORE_DATA;
        if ok == 0 && !more {
            return out;
        }
        let l = unsafe {
            std::slice::from_raw_parts(
                buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                n as usize,
            )
        };
        for s in l {
            let st = &s.ServiceStatusProcess;
            out.push(Service {
                id: unsafe { text(s.lpServiceName) },
                title: unsafe { text(s.lpDisplayName) },
                running: st.dwCurrentState == SERVICE_RUNNING,
                pid: st.dwProcessId,
                ..Service::default()
            });
        }
        if !more || n == 0 {
            return out;
        }
    }
}

/// how it starts, and its program
fn config(m: &Handle, s: &mut Service) {
    unsafe {
        let h = OpenServiceW(m.0, wide(&s.id).as_ptr(), SERVICE_QUERY_CONFIG);
        if h.is_null() {
            return;
        }
        let h = Handle(h);
        let mut buf = vec![0u64; 1024];
        let mut need = 0u32;
        if QueryServiceConfigW(
            h.0,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut need,
        ) == 0
        {
            return;
        }
        let c = &*buf.as_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        s.path = text(c.lpBinaryPathName);
        s.start = match c.dwStartType {
            SERVICE_AUTO_START => Start::Auto,
            SERVICE_DEMAND_START => Start::Manual,
            SERVICE_DISABLED => Start::Off,
            _ => Start::Auto,
        };
        let mut b = vec![0u64; 1024];
        if QueryServiceConfig2W(
            h.0,
            SERVICE_CONFIG_DESCRIPTION,
            b.as_mut_ptr().cast(),
            (b.len() * 8) as u32,
            &mut need,
        ) != 0
        {
            s.about = text((*b.as_ptr().cast::<SERVICE_DESCRIPTIONW>()).lpDescription);
        }
    }
    let p = s.path.trim_start_matches('"').to_lowercase();
    s.system = p.starts_with("c:\\windows\\")
        || p.starts_with("%systemroot%")
        || p.starts_with("\\systemroot");
}

pub fn services() -> Vec<Service> {
    let mut l = listed();
    if let Some(m) = manager(SC_MANAGER_CONNECT) {
        for s in &mut l {
            config(&m, s);
        }
    }
    // one for each person who is signed in ("CDPUserSvc_4a1b2"): those come and go with them
    l.retain(|s| {
        !s.id.rsplit_once('_').is_some_and(|(_, e)| {
            (4..=8).contains(&e.len()) && e.chars().all(|c| c.is_ascii_hexdigit())
        })
    });
    l
}

/// which services live in which process
pub fn units() -> HashMap<u32, Vec<String>> {
    let mut m: HashMap<u32, Vec<String>> = HashMap::new();
    for s in listed() {
        if s.pid > 0 {
            m.entry(s.pid).or_default().push(s.id);
        }
    }
    m
}

pub fn set_service(id: &str, to: Start, run: bool) -> Result<(), String> {
    let err = |what: &str| {
        let e = unsafe { GetLastError() };
        match e {
            5 => format!("{what}: perlu izin administrator"),
            e => format!("{what}: kesalahan Windows {e}"),
        }
    };
    unsafe {
        let m = manager(SC_MANAGER_CONNECT).ok_or_else(|| err("daftar layanan"))?;
        let h = OpenServiceW(
            m.0,
            wide(id).as_ptr(),
            SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS | SERVICE_STOP | SERVICE_START,
        );
        if h.is_null() {
            return Err(err(id));
        }
        let h = Handle(h);
        let kind = match to {
            Start::Auto => SERVICE_AUTO_START,
            Start::Manual => SERVICE_DEMAND_START,
            Start::Off => SERVICE_DISABLED,
        };
        if ChangeServiceConfigW(
            h.0,
            SERVICE_NO_CHANGE,
            kind,
            SERVICE_NO_CHANGE,
            std::ptr::null(),
            std::ptr::null(),
            null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        ) == 0
        {
            return Err(err(id));
        }
        let mut st: SERVICE_STATUS = std::mem::zeroed();
        if QueryServiceStatus(h.0, &mut st) != 0 {
            if run && st.dwCurrentState == SERVICE_STOPPED {
                StartServiceW(h.0, 0, std::ptr::null());
            } else if !run && st.dwCurrentState == SERVICE_RUNNING {
                // others that need it keep it running until the next start of Windows; that is fine
                ControlService(h.0, SERVICE_CONTROL_STOP, &mut st);
            }
        }
    }
    Ok(())
}

// --------------------------------------------------------------------------------------------- registry
/// a key that is open, and closed when it is done with
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

/// "HKLM\\Software\\...": the root, and what stands behind it
fn root(key: &str) -> Option<(HKEY, &str)> {
    let (r, rest) = key.split_once('\\').unwrap_or((key, ""));
    let r = match r {
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKU" | "HKEY_USERS" => HKEY_USERS,
        _ => return None,
    };
    Some((r, rest))
}

fn open(key: &str) -> Option<Key> {
    let (r, rest) = root(key)?;
    let mut h: HKEY = null_mut();
    let rest = wide(rest);
    let ok = unsafe { RegOpenKeyExW(r, rest.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut h) };
    (ok == ERROR_SUCCESS).then_some(Key(h))
}

/// the names of the keys in this one
fn inside(k: &Key) -> Vec<String> {
    let mut l = vec![];
    for i in 0.. {
        let (mut b, mut n) = ([0u16; 256], 256u32);
        let r = unsafe {
            RegEnumKeyExW(
                k.0,
                i,
                b.as_mut_ptr(),
                &mut n,
                std::ptr::null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if r != ERROR_SUCCESS {
            break;
        }
        l.push(String::from_utf16_lossy(&b[..n as usize]));
    }
    l
}

/// What stands in a key, and with `all` in those below it, as (key, name, kind, value); a key alone
/// has no name. Read from Windows itself: a
/// program started for each question took longer than the answer.
fn reg(key: &str, all: bool) -> Vec<(String, String, String, String)> {
    let mut out = vec![];
    let (mut name, mut data) = (vec![0u16; 16384], vec![0u8; 64 << 10]);
    reg_into(key, all, &mut name, &mut data, &mut out);
    out
}

/// the same, with room for a name and a value that is used again and again
fn reg_into(
    key: &str,
    all: bool,
    name: &mut [u16],
    data: &mut Vec<u8>,
    out: &mut Vec<(String, String, String, String)>,
) {
    let Some(k) = open(key) else { return };
    let mut i = 0;
    loop {
        let mut n = name.len() as u32;
        let (mut kind, mut size) = (0u32, data.len() as u32);
        let r = unsafe {
            RegEnumValueW(
                k.0,
                i,
                name.as_mut_ptr(),
                &mut n,
                std::ptr::null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut size,
            )
        };
        if r == ERROR_MORE_DATA && data.len() < 16 << 20 {
            data.resize(data.len() * 4, 0);
            continue;
        }
        i += 1;
        if r == ERROR_MORE_DATA {
            continue;
        }
        if r != ERROR_SUCCESS {
            break;
        }
        let b = &data[..size as usize];
        let (kind, v) = value(kind, b);
        let name = String::from_utf16_lossy(&name[..n as usize]);
        out.push((key.to_string(), name, kind.to_string(), v));
    }
    // the keys in it stand there too, without a name of a value
    for n in inside(&k) {
        let below = format!("{key}\\{n}");
        out.push((below.clone(), String::new(), String::new(), String::new()));
        if all {
            reg_into(&below, true, name, data, out);
        }
    }
}

/// a value as it is written for people: text as it is, bytes in hexadecimal
fn value(kind: u32, b: &[u8]) -> (&'static str, String) {
    let words = || {
        let w: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end]).trim().to_string()
    };
    match kind {
        REG_SZ => ("REG_SZ", words()),
        REG_EXPAND_SZ => ("REG_EXPAND_SZ", words()),
        REG_DWORD if b.len() == 4 => {
            let n = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            ("REG_DWORD", format!("{n:#x}"))
        }
        REG_BINARY => ("REG_BINARY", b.iter().map(|x| format!("{x:02X}")).collect()),
        _ => ("", String::new()),
    }
}

/// the people who are signed in, as their keys in the registry
fn people() -> Vec<String> {
    let Some(k) = open("HKU") else { return vec![] };
    inside(&k)
        .into_iter()
        .filter(|n| n.starts_with("S-1-5-21-") && !n.ends_with("_Classes"))
        .map(|n| format!("HKEY_USERS\\{n}"))
        .collect()
}

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved";

/// what starts with Windows, as Task Manager shows it
pub fn starters() -> Vec<Starter> {
    let mut out = vec![];
    let mut roots: Vec<(String, bool)> = people().into_iter().map(|p| (p, true)).collect();
    roots.push(("HKLM".into(), false));
    for (root, own) in roots {
        for (run, approved) in [
            (RUN, "Run"),
            (
                "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
                "Run32",
            ),
        ] {
            let list = reg(&format!("{root}\\{run}"), false);
            if list.is_empty() {
                continue;
            }
            let at = format!("{root}\\{APPROVED}\\{approved}");
            let state: HashMap<String, String> =
                reg(&at, false).into_iter().map(|v| (v.1, v.3)).collect();
            for (_, name, _, command) in list {
                if name.is_empty() || command.is_empty() {
                    continue;
                }
                // 02... is on, 03... is off
                let on = !state.get(&name).is_some_and(|b| {
                    b.len() > 1 && u8::from_str_radix(&b[..2], 16).is_ok_and(|n| n & 1 == 1)
                });
                out.push(Starter {
                    id: format!("{at}|{name}"),
                    title: name,
                    command,
                    on,
                    all: !own,
                });
            }
        }
    }
    // the Startup folders hold links; whether they are on stands in the registry too
    for (dir, root, all) in people()
        .into_iter()
        .filter_map(|p| {
            let home = reg(&format!("{p}\\Volatile Environment"), false)
                .into_iter()
                .find(|v| v.1 == "APPDATA")?
                .3;
            Some((home, p, false))
        })
        .chain(
            std::env::var("ProgramData")
                .ok()
                .map(|d| (d, "HKLM".to_string(), true)),
        )
    {
        let folder = format!("{dir}\\Microsoft\\Windows\\Start Menu\\Programs\\Startup");
        let at = format!("{root}\\{APPROVED}\\StartupFolder");
        let state: HashMap<String, String> =
            reg(&at, false).into_iter().map(|v| (v.1, v.3)).collect();
        for e in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            out.push(Starter {
                on: !state.get(&name).is_some_and(|b| b.starts_with("03")),
                id: format!("{at}|{name}"),
                title: name.trim_end_matches(".lnk").into(),
                command: e.path().display().to_string(),
                all,
            });
        }
    }
    out
}

pub fn set_starter(id: &str, on: bool) -> Result<(), String> {
    let (key, name) = id.split_once('|').ok_or("tidak dikenal")?;
    // as Task Manager writes it: on or off, and since when
    let v = if on {
        "020000000000000000000000".to_string()
    } else {
        let t = (crate::util::now_secs() + 11_644_473_600) * 10_000_000;
        let hex: String = t.to_le_bytes().iter().map(|b| format!("{b:02x}")).collect();
        format!("03000000{hex}")
    };
    let o = hidden_command("reg.exe")
        .args(["add", key, "/v", name, "/t", "REG_BINARY", "/d", &v, "/f"])
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!("{name}: perlu izin administrator"))
    }
}

/// when the people here last opened a program themselves, and for how long it was in front of them: Explorer's own notes.
/// The program's file name in small letters; seconds since 1970; minutes
pub fn opened() -> HashMap<String, (u64, u32)> {
    let mut m: HashMap<String, (u64, u32)> = HashMap::new();
    for p in people() {
        let k = format!("{p}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\UserAssist");
        for (_, name, kind, v) in reg(&k, true) {
            if kind == "REG_BINARY" {
                if let Some((file, at, min)) = noted(&name, &v) {
                    let e = m.entry(file).or_default();
                    e.0 = e.0.max(at);
                    e.1 = e.1.max(min);
                }
            }
        }
    }
    m
}

// ------------------------------------------------------------------------------------------ planned tasks
pub fn jobs() -> Vec<Job> {
    tasks(&said("schtasks.exe", &["/query", "/xml", "ONE"]))
}

pub fn set_job(id: &str, on: bool) -> Result<(), String> {
    let o = hidden_command("schtasks.exe")
        .args([
            "/change",
            "/tn",
            id,
            if on { "/enable" } else { "/disable" },
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!("{id}: perlu izin administrator"))
    }
}

// ------------------------------------------------------------------------------------------ all the rest
pub fn facts() -> Facts {
    let cur = reg(
        "HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion",
        false,
    );
    let v = |n: &str| {
        cur.iter()
            .find(|x| x.1 == n)
            .map_or(String::new(), |x| x.3.clone())
    };
    let build: u32 = v("CurrentBuild").parse().unwrap_or(0);
    let name = if build >= 22000 {
        "Windows 11"
    } else {
        "Windows 10"
    };
    let printers = reg(
        "HKLM\\SYSTEM\\CurrentControlSet\\Control\\Print\\Printers",
        false,
    )
    .into_iter()
    .filter_map(|x| x.0.split("\\Print\\Printers\\").nth(1).map(str::to_string))
    .filter(|n| {
        let l = n.to_lowercase();
        !["pdf", "xps", "fax", "onenote", "anydesk"]
            .iter()
            .any(|w| l.contains(w))
    })
    .collect();
    let paired = reg(
        "HKLM\\SYSTEM\\CurrentControlSet\\Services\\BTHPORT\\Parameters\\Devices",
        false,
    )
    .iter()
    .filter(|x| x.1.is_empty() && x.0.contains("\\Parameters\\Devices\\"))
    .count();
    let denied = reg(
        "HKLM\\SYSTEM\\CurrentControlSet\\Control\\Terminal Server",
        false,
    )
    .iter()
    .find(|x| x.1 == "fDenyTSConnections")
    .map_or(true, |x| x.3 != "0x0");
    let plan = said("powercfg.exe", &["/getactivescheme"]);
    let guid = plan
        .split_whitespace()
        .find(|w| w.len() == 36 && w.matches('-').count() == 4)
        .unwrap_or("")
        .to_lowercase();
    Facts {
        os: format!(
            "{name} {} {}",
            v("DisplayVersion"),
            v("EditionID").replace("Professional", "Pro")
        )
        .trim()
        .into(),
        printers,
        bluetooth: paired as u32,
        remote: !denied,
        plan_name: plan.rsplit_once('(').map_or(String::new(), |p| {
            p.1.trim_end().trim_end_matches(')').to_string()
        }),
        plan: guid,
        battery: battery(),
        ..Facts::default()
    }
}

fn battery() -> Option<Battery> {
    let f = std::env::temp_dir().join(format!("hs-{}.xml", crate::util::random_token(6)));
    said(
        "powercfg.exe",
        &[
            "/batteryreport",
            "/xml",
            "/output",
            &f.display().to_string(),
        ],
    );
    let x = std::fs::read_to_string(&f).unwrap_or_default();
    let _ = std::fs::remove_file(&f);
    health(&x)
}

pub fn set_plan(guid: &str) -> Result<(), String> {
    let o = hidden_command("powercfg.exe")
        .args(["/setactive", guid])
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err("rencana dayanya tidak bisa diganti".into())
    }
}

/// may this process change services?
pub fn admin() -> bool {
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut t = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) == 0 {
            return false;
        }
        let mut e: TOKEN_ELEVATION = std::mem::zeroed();
        let mut n = 0;
        let ok = GetTokenInformation(
            t,
            TokenElevation,
            (&mut e as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        );
        CloseHandle(t);
        ok != 0 && e.TokenIsElevated != 0
    }
}

/// Runs this program once more with the rights of an administrator, and waits for it: Windows asks on the screen of
/// this PC. Its exit code.
pub fn as_admin(args: &str) -> Result<u32, String> {
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (verb, exe, args) = (wide("runas"), wide(&exe.display().to_string()), wide(args));
    unsafe {
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        i.lpVerb = verb.as_ptr();
        i.lpFile = exe.as_ptr();
        i.lpParameters = args.as_ptr();
        if ShellExecuteExW(&mut i) == 0 || i.hProcess.is_null() {
            return Err("izinnya tidak diberikan di layar laptop".into());
        }
        WaitForSingleObject(i.hProcess, 60_000);
        let mut code = 1;
        GetExitCodeProcess(i.hProcess, &mut code);
        CloseHandle(i.hProcess);
        Ok(code)
    }
}

// ------------------------------------------------------------------------------------------- a closer look
#[link(name = "iphlpapi")]
extern "system" {
    fn GetExtendedTcpTable(
        to: *mut c_void,
        len: *mut u32,
        sorted: i32,
        family: u32,
        class: u32,
        _r: u32,
    ) -> u32;
}

fn tcp(family: u32) -> Vec<u8> {
    let mut b = vec![0u8; 1 << 15];
    for _ in 0..4 {
        let mut n = b.len() as u32;
        // 5: with the program of each, those that wait too
        match unsafe { GetExtendedTcpTable(b.as_mut_ptr().cast(), &mut n, 0, family, 5, 0) } {
            0 => return b,
            122 => b = vec![0; n as usize + 4096],
            _ => break,
        }
    }
    vec![]
}

pub fn lines() -> Vec<super::deep::Line> {
    let mut l = super::deep::lines(&tcp(2), false);
    l.extend(super::deep::lines(&tcp(23), true));
    l
}

fn reg_value(root: HKEY, path: &str, name: &str) -> Vec<u8> {
    let mut n = 0u32;
    let (p, v) = (wide(path), wide(name));
    unsafe {
        if RegGetValueW(
            root,
            p.as_ptr(),
            v.as_ptr(),
            RRF_RT_ANY,
            null_mut(),
            null_mut(),
            &mut n,
        ) != ERROR_SUCCESS
        {
            return vec![];
        }
        let mut b = vec![0u8; n as usize + 2];
        n = b.len() as u32;
        if RegGetValueW(
            root,
            p.as_ptr(),
            v.as_ptr(),
            RRF_RT_ANY,
            null_mut(),
            b.as_mut_ptr().cast(),
            &mut n,
        ) != ERROR_SUCCESS
        {
            return vec![];
        }
        b.truncate(n as usize);
        b
    }
}

fn reg_text(root: HKEY, path: &str, name: &str) -> String {
    let w: Vec<u16> = reg_value(root, path, name)
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16_lossy(&w).trim().to_string()
}

fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut l = vec![];
    unsafe {
        let mut k: HKEY = null_mut();
        if RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut k) != ERROR_SUCCESS {
            return l;
        }
        let mut b = [0u16; 256];
        for i in 0.. {
            let mut n = b.len() as u32;
            if RegEnumKeyExW(
                k,
                i,
                b.as_mut_ptr(),
                &mut n,
                std::ptr::null(),
                null_mut(),
                null_mut(),
                null_mut(),
            ) != ERROR_SUCCESS
            {
                break;
            }
            l.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        RegCloseKey(k);
    }
    l
}

fn sticks() -> Vec<super::deep::Stick> {
    use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    let n = unsafe { GetSystemFirmwareTable(RSMB, 0, null_mut(), 0) };
    let mut b = vec![0u8; n as usize];
    let n = unsafe { GetSystemFirmwareTable(RSMB, 0, b.as_mut_ptr(), n) } as usize;
    // eight bytes about the table stand before it
    if n <= 8 || n > b.len() {
        return vec![];
    }
    super::deep::sticks(&b[8..n])
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> Option<unsafe extern "C" fn() -> i32>;
}

/// How hot Nvidia's card is, and whether it runs slower for it, from the library that comes with its driver (what
/// nvidia-smi asks too). None: another card, or a driver that does not tell.
pub fn heat() -> Option<(u32, bool)> {
    type Card = *mut std::ffi::c_void;
    static LIB: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    let lib = *LIB.get_or_init(|| {
        let name: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
        // from Windows' own folder only
        // SAFETY: a name that ends with a zero
        unsafe { LoadLibraryExW(name.as_ptr(), 0, 0x800) }
    });
    if lib == 0 {
        return None;
    }
    // SAFETY: the functions as nvml.h has them; each is looked for first
    unsafe {
        let f = |n: &[u8]| GetProcAddress(lib, n.as_ptr());
        let begin = f(b"nvmlInit_v2\0")?;
        let end = f(b"nvmlShutdown\0")?;
        let card: unsafe extern "C" fn(u32, *mut Card) -> i32 =
            std::mem::transmute(f(b"nvmlDeviceGetHandleByIndex_v2\0")?);
        let hot: unsafe extern "C" fn(Card, i32, *mut u32) -> i32 =
            std::mem::transmute(f(b"nvmlDeviceGetTemperature\0")?);
        let why = f(b"nvmlDeviceGetCurrentClocksThrottleReasons\0");
        if begin() != 0 {
            return None;
        }
        let (mut c, mut t, mut w) = (std::ptr::null_mut(), 0u32, 0u64);
        let told = card(0, &mut c) == 0 && hot(c, 0, &mut t) == 0;
        if let (true, Some(why)) = (told, why) {
            let why: unsafe extern "C" fn(Card, *mut u64) -> i32 = std::mem::transmute(why);
            if why(c, &mut w) != 0 {
                w = 0;
            }
        }
        end();
        // slowed by the driver for the heat, or by the card itself
        told.then_some((t, w & (0x20 | 0x40) != 0))
    }
}

fn gpus() -> Vec<super::deep::Gpu> {
    let mut l = gpus_known();
    if let Some(g) = l.iter_mut().find(|g| g.name.contains("NVIDIA")) {
        if let Some((heat, slowed)) = heat() {
            (g.heat, g.slowed) = (heat, slowed);
        }
    }
    l
}

fn gpus_known() -> Vec<super::deep::Gpu> {
    const AT: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    subkeys(HKEY_LOCAL_MACHINE, AT)
        .into_iter()
        .filter(|k| k.len() == 4 && k.chars().all(|c| c.is_ascii_digit()))
        .filter_map(|k| {
            let p = format!(r"{AT}\{k}");
            let t = |n: &str| reg_text(HKEY_LOCAL_MACHINE, &p, n);
            let mem = reg_value(HKEY_LOCAL_MACHINE, &p, "HardwareInformation.qwMemorySize");
            let g = super::deep::Gpu {
                name: t("DriverDesc"),
                mb: mem.get(..8).map_or(0, |b| {
                    u64::from_le_bytes(b.try_into().unwrap_or_default()) >> 20
                }),
                driver: t("DriverVersion"),
                date: t("DriverDate"),
                ..Default::default()
            };
            (!g.name.is_empty() && !g.name.starts_with("Microsoft")).then_some(g)
        })
        .collect()
}

fn drives() -> Vec<super::deep::Drive> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    };
    let on = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| on & (1 << i) != 0)
        .filter_map(|i| {
            let name = format!("{}:", (b'A' + i) as char);
            let root = wide(&format!(r"{name}\"));
            let (mut free, mut total) = (0u64, 0u64);
            // 3: built in; a stick or a network drive may take long to answer
            let ok = unsafe {
                GetDriveTypeW(root.as_ptr()) == 3
                    && GetDiskFreeSpaceExW(root.as_ptr(), null_mut(), &mut total, &mut free) != 0
            };
            ok.then_some(super::deep::Drive { name, total, free })
        })
        .collect()
}

fn memory() -> super::deep::Memory {
    use windows_sys::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
    let mut p: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
    let n = std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32;
    if unsafe { GetPerformanceInfo(&mut p, n) } == 0 {
        return Default::default();
    }
    let mb = |pages: usize| (pages as u64 * p.PageSize as u64) >> 20;
    super::deep::Memory {
        total: mb(p.PhysicalTotal),
        free: mb(p.PhysicalAvailable),
        promised: mb(p.CommitTotal),
        limit: mb(p.CommitLimit),
        drivers: mb(p.KernelNonpaged),
    }
}

/// only those that somebody set: what the router gives changes with every network
pub fn dns() -> Vec<String> {
    let mut l = vec![];
    for at in [
        r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces",
        r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces",
    ] {
        for k in subkeys(HKEY_LOCAL_MACHINE, at) {
            let t = reg_text(HKEY_LOCAL_MACHINE, &format!(r"{at}\{k}"), "NameServer");
            l.extend(
                t.split([',', ' '])
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            );
        }
    }
    l.sort();
    l.dedup();
    l
}

/// asked with the tools of Windows itself, which need no administrator for this; some seconds
const ASK: &str = r#"
$ErrorActionPreference='SilentlyContinue'; $ProgressPreference='SilentlyContinue'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$disks=@(Get-PhysicalDisk | ForEach-Object { @{name=[string]$_.FriendlyName;kind=[string]$_.MediaType;size=[uint64]$_.Size;health=[string]$_.HealthStatus} })
$broken=@(Get-CimInstance Win32_PnPEntity -Filter 'ConfigManagerErrorCode<>0' | Where-Object { $_.ConfigManagerErrorCode -ne 45 } | Select-Object -First 12 | ForEach-Object { @{name=[string]$(if($_.Name){$_.Name}else{'perangkat tanpa nama'});code=[int]$_.ConfigManagerErrorCode} })
$since=(Get-Date).AddDays(-30); $ev=@()
$ev+=@(Get-WinEvent -MaxEvents 200 -FilterHashtable @{LogName='System';Id=4101;ProviderName='Display';StartTime=$since})
$ev+=@(Get-WinEvent -MaxEvents 200 -FilterHashtable @{LogName='System';Id=1001;ProviderName='Microsoft-Windows-WER-SystemErrorReporting';StartTime=$since})
$ev+=@(Get-WinEvent -MaxEvents 200 -FilterHashtable @{LogName='System';Id=41;ProviderName='Microsoft-Windows-Kernel-Power';StartTime=$since})
$ev+=@(Get-WinEvent -MaxEvents 200 -FilterHashtable @{LogName='System';Id=219;ProviderName='Microsoft-Windows-Kernel-PnP';StartTime=$since})
$ev+=@(Get-WinEvent -MaxEvents 200 -FilterHashtable @{LogName='System';ProviderName='Microsoft-Windows-WHEA-Logger';Level=1,2,3;StartTime=$since})
$events=@($ev | Where-Object { $_ } | Group-Object { [string]$_.Id+$_.ProviderName } | ForEach-Object { $e=$_.Group[0]; @{id=[int]$e.Id;from=[string]$e.ProviderName;times=[int]$_.Count;last=[int64]([DateTimeOffset]$e.TimeCreated).ToUnixTimeSeconds()} })
$g=@{known=$false}; $m=Get-MpComputerStatus
if($m){ $g=@{known=$true;on=[bool]$m.AntivirusEnabled;live=[bool]$m.RealTimeProtectionEnabled}
 if($m.AntivirusSignatureLastUpdated){$g.list_days=[int][Math]::Max(0,((Get-Date)-$m.AntivirusSignatureLastUpdated).TotalDays)}
 $s=@($m.QuickScanEndTime,$m.FullScanEndTime | Where-Object { $_ -and $_.Year -gt 2000 } | Sort-Object -Descending)
 if($s.Count){$g.scan_days=[int][Math]::Max(0,((Get-Date)-$s[0]).TotalDays)} }
$g.others=@(Get-CimInstance -Namespace root/SecurityCenter2 AntiVirusProduct | Where-Object { $_.displayName -notmatch 'Defender' -and ($_.productState -band 0x1000) } | ForEach-Object { [string]$_.displayName })
@{disks=$disks;broken=$broken;events=$events;guard=$g} | ConvertTo-Json -Compress -Depth 5
"#;

pub fn deep() -> super::deep::Deep {
    use base64::Engine as _;
    let b: Vec<u8> = ASK.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let b = base64::engine::general_purpose::STANDARD.encode(b);
    let t = said(
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-EncodedCommand", &b],
    );
    let asked = serde_json::from_str(t.trim().trim_start_matches('\u{feff}')).unwrap_or_else(|e| {
        crate::say!("laptop", "the closer look: {e}: {:.120}", t.trim());
        Default::default()
    });
    super::deep::Deep {
        cpu: reg_text(
            HKEY_LOCAL_MACHINE,
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "ProcessorNameString",
        ),
        cores: super::cores() as u32,
        sticks: sticks(),
        gpus: gpus(),
        drives: drives(),
        memory: memory(),
        asked,
        talks: vec![],
        dns: dns(),
        temp: super::deep::size_of(&std::env::temp_dir(), std::time::Duration::from_secs(2)),
    }
}

/// Windows' own page that empties the folder for things of a moment; it opens on the screen of the laptop
pub fn clean() -> Result<(), String> {
    hidden_command("explorer.exe")
        .arg("ms-settings:storagesense")
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}
