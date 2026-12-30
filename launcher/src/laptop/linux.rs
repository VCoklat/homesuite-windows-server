//! Linux: processes, units of systemd, what starts with the desktop.
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{Battery, Facts, Job, Proc, Service, Start, Starter};

fn said(exe: &str, args: &[&str]) -> String {
    Command::new(exe)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_or(String::new(), |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        })
}

fn read(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).map_or(String::new(), |s| s.trim().to_string())
}

// ------------------------------------------------------------------------------------------- processes
pub fn processes() -> Vec<Proc> {
    let tick = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
    let mut l = vec![];
    for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if let Some(p) = one(pid, tick, page) {
            l.push(p);
        }
    }
    l
}

fn one(pid: u32, tick: u64, page: u64) -> Option<Proc> {
    let d = PathBuf::from(format!("/proc/{pid}"));
    let stat = fs::read_to_string(d.join("stat")).ok()?;
    // "123 (the name) S 1 ...": the name may hold anything
    let (a, rest) = stat.rsplit_once(')')?;
    let name = a.split_once('(')?.1.to_string();
    let f: Vec<&str> = rest.split_whitespace().collect();
    let n = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    // threads of the kernel have no memory of their own
    if n(20) == 0 {
        return None;
    }
    let statm = read(d.join("statm"));
    let m: Vec<u64> = statm
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    let io = read(d.join("io"));
    let disk = io
        .lines()
        .filter_map(|l| {
            l.strip_prefix("read_bytes: ")
                .or(l.strip_prefix("write_bytes: "))
        })
        .filter_map(|v| v.parse::<u64>().ok())
        .sum();
    Some(Proc {
        pid,
        born: n(19),
        // the full name, where it can be seen ("stat" cuts it at 15 letters)
        path: fs::read_link(d.join("exe")).map_or(String::new(), |p| p.display().to_string()),
        name,
        cpu_ms: (n(11) + n(12)) * 1000 / tick,
        // what is its own, and not shared
        ram: m
            .get(1)
            .zip(m.get(2))
            .map_or(0, |(a, b)| a.saturating_sub(*b) * page),
        disk,
        units: unit_in(&read(d.join("cgroup"))).into_iter().collect(),
    })
}

/// "0::/system.slice/cups.service" > "cups.service"
pub(super) fn unit_in(cgroup: &str) -> Option<String> {
    let p = cgroup.lines().last()?.rsplit(':').next()?;
    if !p.contains("/system.slice/") {
        return None;
    }
    p.split('/')
        .find(|s| s.ends_with(".service"))
        .map(str::to_string)
}

pub fn path_of(_pid: u32) -> String {
    String::new()
}

pub fn units() -> HashMap<u32, Vec<String>> {
    HashMap::new()
}

// -------------------------------------------------------------------------------------------- services
pub fn services() -> Vec<Service> {
    let on: HashMap<String, Start> = said(
        "systemctl",
        &[
            "list-unit-files",
            "--type=service",
            "--no-legend",
            "--no-pager",
        ],
    )
    .lines()
    .filter_map(|l| {
        let mut w = l.split_whitespace();
        let (id, s) = (w.next()?, w.next()?);
        let s = match s {
            "enabled" | "enabled-runtime" => Start::Auto,
            "disabled" | "indirect" | "static" | "generated" => Start::Manual,
            "masked" | "masked-runtime" => Start::Off,
            _ => return None,
        };
        Some((id.to_string(), s))
    })
    .collect();
    let mut l: Vec<Service> = shown(&said(
        "systemctl",
        &[
            "show",
            "*.service",
            "--property=Id,Description,ActiveState,MainPID,FragmentPath",
            "--no-pager",
        ],
    ));
    for s in &mut l {
        s.start = on.get(&s.id).copied().unwrap_or(Start::Manual);
    }
    for (id, s) in &on {
        if *s == Start::Auto && !id.contains('@') && !l.iter().any(|x| x.id == *id) {
            l.push(Service {
                id: id.clone(),
                title: id.trim_end_matches(".service").into(),
                start: *s,
                system: true,
                ..Service::default()
            });
        }
    }
    l
}

pub(super) fn shown(t: &str) -> Vec<Service> {
    t.split("\n\n")
        .filter_map(|b| {
            let v = |k: &str| {
                b.lines()
                    .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
                    .unwrap_or("")
                    .to_string()
            };
            let id = v("Id");
            (!id.is_empty()).then(|| Service {
                title: v("Description"),
                running: v("ActiveState") == "active" && v("MainPID") != "0",
                pid: v("MainPID").parse().unwrap_or(0),
                // those that somebody put there by hand lie in /etc
                system: !v("FragmentPath").starts_with("/etc/systemd/"),
                path: v("FragmentPath"),
                id,
                ..Service::default()
            })
        })
        .collect()
}

fn ctl(args: &[&str]) -> Result<(), String> {
    let o = Command::new("systemctl")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        return Ok(());
    }
    let e = String::from_utf8_lossy(&o.stderr);
    Err(
        if e.contains("ccess denied") || e.contains("authentication") || e.contains("permission") {
            format!(
                "perlu izin administrator; di terminal laptop: sudo systemctl {}",
                args.join(" ")
            )
        } else {
            e.lines()
                .next()
                .unwrap_or("tidak berhasil")
                .chars()
                .take(160)
                .collect()
        },
    )
}

pub fn set_service(id: &str, to: Start, run: bool) -> Result<(), String> {
    match (to, run) {
        (Start::Auto, _) => {
            // one that was put away for good first comes back
            let _ = ctl(&["unmask", id]);
            ctl(&["enable", "--now", id])
        }
        (Start::Manual, true) => ctl(&["start", id]),
        (Start::Manual | Start::Off, _) => ctl(&["disable", "--now", id]),
    }
}

// ------------------------------------------------------------------------------------- with the desktop
fn homes() -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::env::var_os("HOME")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    for e in fs::read_dir("/home").into_iter().flatten().flatten() {
        if !l.contains(&e.path()) {
            l.push(e.path());
        }
    }
    l
}

fn entry(p: &Path) -> HashMap<String, String> {
    read(p)
        .lines()
        .take_while(|l| !l.starts_with("[Desktop Action"))
        .filter_map(|l| l.split_once('='))
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .collect()
}

pub fn starters() -> Vec<Starter> {
    let mut out: Vec<Starter> = vec![];
    for h in homes() {
        let own = h.join(".config/autostart");
        let mut seen = vec![];
        for (dir, all) in [
            (own.clone(), false),
            (PathBuf::from("/etc/xdg/autostart"), true),
        ] {
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let file = e.file_name().to_string_lossy().into_owned();
                // the person's own copy counts more than the one for everybody
                if !file.ends_with(".desktop") || seen.contains(&file) {
                    continue;
                }
                let d = entry(&e.path());
                let get = |k: &str| d.get(k).cloned().unwrap_or_default();
                out.push(Starter {
                    id: format!("{}|{file}", own.display()),
                    title: Some(get("Name"))
                        .filter(|n| !n.is_empty())
                        .unwrap_or(file.clone()),
                    command: get("Exec"),
                    on: get("Hidden") != "true" && get("X-GNOME-Autostart-enabled") != "false",
                    all,
                });
                seen.push(file);
            }
        }
    }
    out
}

pub fn set_starter(id: &str, on: bool) -> Result<(), String> {
    let (dir, file) = id.split_once('|').ok_or("tidak dikenal")?;
    let to = Path::new(dir).join(file);
    if !to.exists() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        fs::copy(Path::new("/etc/xdg/autostart").join(file), &to).map_err(|e| e.to_string())?;
    }
    let mut l: Vec<String> = read(&to)
        .lines()
        .filter(|l| !l.starts_with("Hidden="))
        .map(str::to_string)
        .collect();
    if !on {
        let i = l
            .iter()
            .position(|l| l == "[Desktop Entry]")
            .map_or(0, |i| i + 1);
        l.insert(i, "Hidden=true".into());
    }
    fs::write(&to, l.join("\n") + "\n").map_err(|e| e.to_string())
}

pub fn opened() -> HashMap<String, (u64, u32)> {
    HashMap::new()
}

pub fn jobs() -> Vec<Job> {
    vec![]
}

pub fn set_job(_id: &str, _on: bool) -> Result<(), String> {
    Err("tidak ada di sini".into())
}

// ------------------------------------------------------------------------------------------ all the rest
pub fn facts() -> Facts {
    let os = read("/etc/os-release")
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map_or("Linux".into(), |n| n.trim_matches('"').to_string());
    Facts {
        os,
        printers: said("lpstat", &["-e"])
            .lines()
            .map(str::to_string)
            .filter(|p| !p.to_lowercase().contains("pdf") && !p.is_empty())
            .collect(),
        bluetooth: fs::read_dir("/var/lib/bluetooth")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|a| fs::read_dir(a.path()).ok())
            .flat_map(|d| d.flatten())
            .filter(|d| d.file_name().to_string_lossy().matches(':').count() == 5)
            .count() as u32,
        plan_name: said("powerprofilesctl", &["get"]).trim().to_string(),
        battery: battery(Path::new("/sys/class/power_supply")),
        ..Facts::default()
    }
}

pub(super) fn battery(dir: &Path) -> Option<Battery> {
    fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let p = e.path();
        if read(p.join("type")) != "Battery" || read(p.join("scope")) == "Device" {
            return None;
        }
        let n = |f: &str| read(p.join(f)).parse::<u64>().ok();
        let (new, now) = n("energy_full_design")
            .zip(n("energy_full"))
            .or(n("charge_full_design").zip(n("charge_full")))?;
        (new > 0).then(|| Battery {
            health: (now * 100 / new).min(100) as u32,
            cycles: n("cycle_count").unwrap_or(0) as u32,
        })
    })
}

pub fn set_plan(name: &str) -> Result<(), String> {
    match Command::new("powerprofilesctl")
        .args(["set", name])
        .status()
    {
        Ok(s) if s.success() => Ok(()),
        _ => Err("profil dayanya tidak bisa diganti".into()),
    }
}

pub fn admin() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub fn as_admin(_args: &str) -> Result<u32, String> {
    Err("perlu izin administrator".into())
}

pub fn lines() -> Vec<super::deep::Line> {
    // which program a connection belongs to is only told to the administrator
    vec![]
}

pub fn deep() -> super::deep::Deep {
    let text = |p: &str| fs::read_to_string(p).unwrap_or_default();
    let of = |t: &str, name: &str| {
        t.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_once(':'))
            .map_or(String::new(), |(_, v)| v.trim().to_string())
    };
    let m = text("/proc/meminfo");
    let mb = |n: &str| {
        of(&m, n)
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            >> 10
    };
    let disks = fs::read_dir("/sys/block")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            // what has no device behind it is no disk
            p.join("device").exists().then(|| super::deep::Disk {
                name: read(p.join("device/model")),
                kind: if read(p.join("queue/rotational")) == "1" {
                    "HDD"
                } else {
                    "SSD"
                }
                .into(),
                size: read(p.join("size")).parse::<u64>().unwrap_or(0) * 512,
                health: String::new(),
            })
        });
    let drives = std::ffi::CString::new("/").ok().and_then(|root| {
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        (unsafe { libc::statvfs(root.as_ptr(), &mut s) } == 0).then(|| super::deep::Drive {
            name: "/".into(),
            total: s.f_blocks as u64 * s.f_frsize as u64,
            free: s.f_bavail as u64 * s.f_frsize as u64,
        })
    });
    super::deep::Deep {
        cpu: of(&text("/proc/cpuinfo"), "model name"),
        cores: super::cores() as u32,
        drives: drives.into_iter().collect(),
        memory: super::deep::Memory {
            total: mb("MemTotal"),
            free: mb("MemAvailable"),
            promised: mb("Committed_AS"),
            // a limit that Linux only keeps to when told so: nothing to warn of
            limit: 0,
            drivers: mb("SUnreclaim"),
        },
        asked: super::deep::Asked {
            disks: disks.collect(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn clean() -> Result<(), String> {
    Err("hanya di Windows".into())
}
