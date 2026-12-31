//! What runs on this PC, what it costs, and what can go: for the page Laptop of the assistant, and for its answers.
//! Looks every two minutes, which takes a few milliseconds. Nothing is changed unless the person says so, one thing at a
//! time, and every change is written down and can be taken back.
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

mod deep;
mod known;
#[cfg(not(windows))]
mod linux;
mod parse;
#[cfg(windows)]
mod windows;
#[cfg(not(windows))]
use linux as os;
#[cfg(windows)]
use windows as os;

use crate::util::{date_of, local_offset, now_secs};

/// Nvidia's card is so hot that what can wait should wait: 84 degrees, or it has slowed down for the heat
pub fn too_hot() -> bool {
    #[cfg(windows)]
    return windows::heat().is_some_and(|(t, slowed)| slowed || t >= 84);
    #[cfg(not(windows))]
    false
}

/// how often it looks
pub const EVERY: Duration = Duration::from_secs(120);
/// so many days are kept
const DAYS: usize = 14;
/// plans of Windows: the one it comes with, and those that never let the processor rest
const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
const HUNGRY: &[&str] = &[
    "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c",
    "e9a42b02-d5df-448d-aa00-03f14749eb61",
];

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    /// when it began: a number can come back for another program
    pub born: u64,
    /// "chrome.exe"
    pub name: String,
    /// where it lies, if that is known already
    pub path: String,
    pub cpu_ms: u64,
    pub ram: u64,
    pub disk: u64,
    /// the services in it
    pub units: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Start {
    #[serde(rename = "otomatis")]
    Auto,
    #[default]
    #[serde(rename = "manual")]
    Manual,
    #[serde(rename = "mati")]
    Off,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Service {
    pub id: String,
    pub title: String,
    pub about: String,
    pub start: Start,
    pub running: bool,
    #[serde(skip)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub pid: u32,
    #[serde(skip)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub path: String,
    /// comes with Windows or the distribution
    pub system: bool,
}

/// starts together with Windows or the desktop
#[derive(Clone, Debug, Default, Serialize)]
pub struct Starter {
    pub id: String,
    pub title: String,
    pub command: String,
    pub on: bool,
    /// for everybody on this PC: changing it takes an administrator
    pub all: bool,
}

/// a planned task
#[derive(Clone, Debug, Default, Serialize)]
pub struct Job {
    pub id: String,
    pub command: String,
    pub author: String,
    pub on: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Battery {
    /// how much it still holds of what it held when it was new, in percent
    pub health: u32,
    pub cycles: u32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Facts {
    pub os: String,
    pub printers: Vec<String>,
    /// how many Bluetooth devices were ever paired
    pub bluetooth: u32,
    /// may it be opened through Remote Desktop?
    pub remote: bool,
    pub plan: String,
    pub plan_name: String,
    pub battery: Option<Battery>,
}

// ----------------------------------------------------------------------------------------- what it costs
/// what one program or service used on one day
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Used {
    cpu_ms: u64,
    /// MB, added up over all looks at which it ran
    ram: u64,
    disk_kb: u64,
    looks: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Day {
    looks: u32,
    /// how long it was watched
    ms: u64,
    by: BTreeMap<String, Used>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Change {
    pub at: u64,
    pub id: String,
    pub title: String,
    pub was: String,
    pub now: String,
    #[serde(default)]
    pub undone: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Diary {
    days: BTreeMap<String, Day>,
    #[serde(default)]
    changes: Vec<Change>,
    /// advice that the person does not want to see any more
    #[serde(default)]
    left: Vec<String>,
    /// advice that was spoken of in the morning already
    #[serde(default)]
    spoken: Vec<String>,
    /// the name servers set by hand, as they were when the person last knew of them
    #[serde(default)]
    dns: Option<Vec<String>>,
}

/// one line of the list of what costs most
#[derive(Clone, Debug, Default, Serialize)]
pub struct Row {
    pub key: String,
    pub title: String,
    pub service: bool,
    /// percent of the whole processor, on average
    pub cpu: f64,
    pub ram: u32,
    /// MB a day read and written
    pub disk: u32,
    /// how much of the time it ran, percent
    pub time: u32,
    /// it calls itself like a part of Windows, and lies somewhere else: where
    #[serde(skip_serializing_if = "String::is_empty")]
    pub odd: String,
}

/// something that could go
#[derive(Clone, Debug, Default, Serialize)]
pub struct Advice {
    pub id: String,
    pub title: String,
    pub what: String,
    /// why it is not needed here
    pub why: String,
    pub loses: String,
    pub cost: String,
    /// nothing that anybody notices; else: think first
    pub safe: bool,
    pub now: String,
    pub to: String,
    /// not to be changed here, only told
    pub told: bool,
}

#[derive(Default)]
struct Seen {
    key: String,
    /// where it lies, if it hides behind a name of Windows
    odd: String,
    cpu_ms: u64,
    disk: u64,
}

#[derive(Default)]
struct Watch {
    last: HashMap<(u32, u64), Seen>,
    at: Option<Instant>,
    saved: Option<Instant>,
    /// what ran at the last look, and what it used since the one before
    now: Vec<Row>,
    /// did the look before that lie long enough back for the processor's part to mean something?
    timed: bool,
}

/// all that was asked of the system, which takes a few seconds
#[derive(Clone, Default)]
struct Found {
    facts: Facts,
    services: Vec<Service>,
    starters: Vec<Starter>,
    jobs: Vec<Job>,
    opened: HashMap<String, (u64, u32)>,
}

pub struct Laptop {
    root: PathBuf,
    file: PathBuf,
    diary: Mutex<Diary>,
    watch: Mutex<Watch>,
    found: Mutex<Option<(Instant, Found)>>,
    deep: Mutex<Option<(Instant, deep::Deep)>>,
    /// what each program held, once an hour: who only ever takes more
    hours: Mutex<std::collections::VecDeque<(Instant, HashMap<String, u32>)>>,
    /// one change at a time
    turn: Mutex<()>,
}

/// the day by the clock of this PC
fn today() -> String {
    date_of((now_secs() as i64 / 60 + local_offset()).div_euclid(1440))
}

fn cores() -> u64 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as u64)
}

/// "C:\Program Files\A\b.exe" -x > "b.exe", in small letters
fn exe_in(command: &str) -> String {
    let c = command.trim();
    let path = match c.strip_prefix('"') {
        Some(r) => r.split('"').next().unwrap_or(""),
        // without quotes: up to ".exe", for there may be spaces in the path
        None => match c.to_lowercase().find(".exe") {
            Some(i) => &c[..i + 4],
            None => c.split_whitespace().next().unwrap_or(""),
        },
    };
    path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
}

impl Laptop {
    pub fn new(root: PathBuf, file: PathBuf) -> Laptop {
        let diary = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Laptop {
            root,
            file,
            diary: Mutex::new(diary),
            watch: Default::default(),
            found: Default::default(),
            deep: Default::default(),
            hours: Default::default(),
            turn: Default::default(),
        }
    }

    fn save(&self) {
        let b = serde_json::to_vec(&*self.diary.lock().unwrap()).unwrap_or_default();
        let tmp = self.file.with_extension("tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, &self.file);
        }
    }

    /// what a process counts as
    fn key_of(&self, p: &Proc, units: &HashMap<u32, Vec<String>>) -> String {
        let path = if p.path.is_empty() {
            os::path_of(p.pid)
        } else {
            p.path.clone()
        };
        if !path.is_empty() && std::path::Path::new(&path).starts_with(&self.root) {
            return "HomeSuite".into();
        }
        let mut u = units.get(&p.pid).cloned().unwrap_or(p.units.clone());
        if !u.is_empty() {
            u.sort();
            return format!("layanan:{}", u.join("+"));
        }
        // the whole name, which Linux cuts at fifteen letters
        path.rsplit(['\\', '/'])
            .next()
            .filter(|n| !n.is_empty() && !n.ends_with(" (deleted)"))
            .unwrap_or(&p.name)
            .to_string()
    }

    /// What runs right now. Whoever opens the page does not wait for the next look, two minutes away.
    fn now(&self) -> (Vec<Row>, bool) {
        let ago = |l: &Laptop| l.watch.lock().unwrap().at.map(|a| a.elapsed());
        if ago(self).is_none() {
            self.look();
        }
        if ago(self).is_some_and(|a| a < Duration::from_millis(900)) {
            std::thread::sleep(Duration::from_millis(1000));
        }
        if ago(self).map_or(true, |a| a > Duration::from_secs(5))
            || self.watch.lock().unwrap().now.is_empty()
        {
            self.look();
        }
        let w = self.watch.lock().unwrap();
        (w.now.clone(), w.timed)
    }

    /// One look at everything that runs. A few milliseconds.
    pub fn look(&self) {
        let now = os::processes();
        if now.is_empty() {
            return;
        }
        let mut w = self.watch.lock().unwrap();
        let begun = w.at.replace(Instant::now());
        let anew = now.iter().any(|p| !w.last.contains_key(&(p.pid, p.born)));
        let units = if anew { os::units() } else { HashMap::new() };
        let mut last = HashMap::with_capacity(now.len());
        let mut sums: HashMap<String, Used> = HashMap::new();
        let mut odds: HashMap<String, String> = HashMap::new();
        for p in now {
            let old = w.last.remove(&(p.pid, p.born));
            let mut odd = String::new();
            let (key, cpu, disk) = match old {
                Some(o) => {
                    odd = o.odd;
                    (
                        o.key,
                        p.cpu_ms.saturating_sub(o.cpu_ms),
                        p.disk.saturating_sub(o.disk),
                    )
                }
                // began since the last look; at the very first look nobody knows when it used what
                None => {
                    let k = self.key_of(&p, &units);
                    let path = if p.path.is_empty() {
                        os::path_of(p.pid)
                    } else {
                        p.path.clone()
                    };
                    if known::is_disguised(&path) {
                        odd = path;
                    }
                    if begun.is_some() {
                        (k, p.cpu_ms, p.disk)
                    } else {
                        (k, 0, 0)
                    }
                }
            };
            let s = sums.entry(key.clone()).or_default();
            s.cpu_ms += cpu;
            s.ram += p.ram >> 20;
            s.disk_kb += disk >> 10;
            if !odd.is_empty() {
                odds.insert(key.clone(), odd.clone());
            }
            last.insert(
                (p.pid, p.born),
                Seen {
                    key,
                    odd,
                    cpu_ms: p.cpu_ms,
                    disk: p.disk,
                },
            );
        }
        w.last = last;
        let ms = begun.map_or(0, |b| b.elapsed().as_millis() as u64);
        w.timed = (500..=6 * EVERY.as_millis() as u64).contains(&ms);
        w.now = sums
            .iter()
            .map(|(k, u)| Row {
                key: k.clone(),
                title: k.trim_start_matches("layanan:").replace('+', ", "),
                service: k.starts_with("layanan:"),
                cpu: if w.timed {
                    (100.0 * u.cpu_ms as f64 / (ms * cores()) as f64).min(100.0)
                } else {
                    0.0
                },
                ram: u.ram as u32,
                odd: odds.get(k).cloned().unwrap_or_default(),
                ..Default::default()
            })
            .collect();
        {
            let mut h = self.hours.lock().unwrap();
            if h.back()
                .map_or(true, |(at, _)| at.elapsed() >= Duration::from_secs(3600))
            {
                let big = w.now.iter().filter(|r| r.ram >= 50);
                h.push_back((
                    Instant::now(),
                    big.map(|r| (r.key.clone(), r.ram)).collect(),
                ));
                while h.len() > 9 {
                    h.pop_front();
                }
            }
        }
        if begun.is_none() {
            return;
        }
        // it slept meanwhile: what was used then is not known by the minute
        if ms > 6 * EVERY.as_millis() as u64 {
            return;
        }
        {
            let mut d = self.diary.lock().unwrap();
            let day = d.days.entry(today()).or_default();
            day.looks += 1;
            day.ms += ms;
            for (k, s) in sums {
                let u = day.by.entry(k).or_default();
                u.cpu_ms += s.cpu_ms;
                u.ram += s.ram;
                u.disk_kb += s.disk_kb;
                u.looks += 1;
            }
            if d.days.len() > DAYS {
                d.days.pop_first();
            }
        }
        if w.saved
            .map_or(true, |s| s.elapsed() > Duration::from_secs(1800))
        {
            w.saved = Some(Instant::now());
            // of a day that is over, only what mattered is kept
            let now = today();
            for (k, d) in &mut self.diary.lock().unwrap().days {
                if *k != now && d.by.len() > 70 {
                    let mut l: Vec<(u64, String)> =
                        d.by.iter()
                            .map(|(k, u)| (u.cpu_ms + u.ram * 40, k.clone()))
                            .collect();
                    l.sort_by(|a, b| b.cmp(a));
                    for (_, k) in l.drain(70..) {
                        d.by.remove(&k);
                    }
                }
            }
            drop(w);
            self.save();
        }
    }

    /// what costs most, over the days that were watched
    pub fn rows(&self) -> (Vec<Row>, f64) {
        let d = self.diary.lock().unwrap();
        let (ms, looks): (u64, u32) = d
            .days
            .values()
            .fold((0, 0), |a, d| (a.0 + d.ms, a.1 + d.looks));
        let mut all: BTreeMap<&str, Used> = BTreeMap::new();
        for (k, u) in d.days.values().flat_map(|d| &d.by) {
            let a = all.entry(k).or_default();
            a.cpu_ms += u.cpu_ms;
            a.ram += u.ram;
            a.disk_kb += u.disk_kb;
            a.looks += u.looks;
        }
        let days = (ms as f64 / 86_400_000.0).max(1e-9);
        let l = all
            .into_iter()
            .map(|(k, u)| Row {
                key: k.into(),
                title: k.trim_start_matches("layanan:").replace('+', ", "),
                service: k.starts_with("layanan:"),
                cpu: 100.0 * u.cpu_ms as f64 / (ms.max(1) * cores()) as f64,
                ram: (u.ram / u64::from(u.looks.max(1))) as u32,
                disk: if ms > 3_600_000 {
                    (u.disk_kb as f64 / 1024.0 / days) as u32
                } else {
                    0
                },
                time: 100 * u.looks / looks.max(1),
                odd: String::new(),
            })
            .collect();
        (l, days)
    }

    /// services, what starts with it, planned tasks; asked anew after five minutes. Blocks for some seconds.
    fn found(&self, anew: bool) -> Found {
        let mut f = self.found.lock().unwrap();
        if let Some((at, f)) = f.as_ref().filter(|_| !anew) {
            if at.elapsed() < Duration::from_secs(300) {
                return f.clone();
            }
        }
        let (mut a, mut b, mut c) = (vec![], vec![], Facts::default());
        let (mut services, mut opened) = (vec![], HashMap::new());
        std::thread::scope(|s| {
            s.spawn(|| a = os::starters());
            s.spawn(|| b = os::jobs());
            s.spawn(|| c = os::facts());
            s.spawn(|| opened = os::opened());
            services = os::services();
        });
        let new = Found {
            facts: c,
            services,
            starters: a,
            jobs: b,
            opened,
        };
        *f = Some((Instant::now(), new.clone()));
        new
    }

    // --------------------------------------------------------------------------------------- a closer look
    /// What is in it, its drivers, its protection, who talks to the outside. Some seconds; asked anew after ten minutes,
    /// but who talks is always of this moment. Blocks.
    fn deep(&self, anew: bool) -> deep::Deep {
        let mut kept = self.deep.lock().unwrap();
        let old = Duration::from_secs(600);
        if anew || !kept.as_ref().is_some_and(|(at, _)| at.elapsed() < old) {
            *kept = Some((Instant::now(), os::deep()));
        }
        let mut d = kept.as_ref().map(|k| k.1.clone()).unwrap_or_default();
        drop(kept);
        let lines = os::lines();
        if !lines.is_empty() {
            let names: HashMap<u32, String> = os::processes()
                .into_iter()
                .map(|p| (p.pid, p.name))
                .collect();
            d.talks = deep::talks(&lines, |pid| {
                let name = match pid {
                    0 => String::new(),
                    4 => "Windows".into(),
                    _ => names.get(&pid).cloned().unwrap_or_default(),
                };
                (
                    name,
                    if pid > 4 {
                        os::path_of(pid)
                    } else {
                        String::new()
                    },
                )
            });
        }
        d
    }

    /// what somebody should know of it: (id, title, what)
    fn warnings(&self, d: &deep::Deep) -> Vec<(String, String, String)> {
        let mut l = d.warnings();
        for (name, hours) in self.growing() {
            l.push((
                format!("lihat:bocor:{name}"),
                format!("{name} memakai RAM makin banyak"),
                format!(
                    "Naik terus selama {} jam, dari {} menjadi {} MB. Tutup lalu buka lagi untuk melepasnya; kalau berulang, perbarui programnya.",
                    hours.len() - 1,
                    hours[0],
                    hours[hours.len() - 1]
                ),
            ));
        }
        let mut diary = self.diary.lock().unwrap();
        match &diary.dns {
            None if cfg!(windows) => diary.dns = Some(d.dns.clone()),
            Some(was) if *was != d.dns => l.push((
                format!("lihat:dns:{}", d.dns.join(",")),
                "Server DNS berubah".into(),
                format!(
                    "Sekarang {}, sebelumnya {}. Kalau bukan Anda atau VPN yang menggantinya, periksa di pengaturan jaringan.",
                    if d.dns.is_empty() { "otomatis".into() } else { d.dns.join(", ") },
                    if was.is_empty() { "otomatis".into() } else { was.join(", ") }
                ),
            )),
            _ => {}
        }
        l.retain(|w| !diary.left.contains(&w.0));
        l
    }

    fn growing(&self) -> Vec<(String, Vec<u32>)> {
        let h = self.hours.lock().unwrap();
        let Some((_, last)) = h.back() else {
            return vec![];
        };
        let mut l: Vec<(String, Vec<u32>)> = last
            .keys()
            .filter_map(|k| {
                // from when it was begun: before that it held nothing
                let mut v: Vec<u32> = h
                    .iter()
                    .rev()
                    .map_while(|(_, m)| m.get(k).copied())
                    .collect();
                v.reverse();
                deep::leaks(&v).then(|| (k.trim_start_matches("layanan:").to_string(), v))
            })
            .collect();
        l.sort();
        l
    }

    /// the closer look, for the page. Blocks.
    pub fn closer(&self, anew: bool) -> Value {
        let d = self.deep(anew);
        let warn: Vec<Value> = self
            .warnings(&d)
            .into_iter()
            .map(|(id, title, what)| json!({"id": id, "title": title, "what": what}))
            .collect();
        self.save();
        let drivers: Vec<Value> = d
            .gpus
            .iter()
            .map(|g| {
                let (what, at) = deep::driver_advice(g);
                json!({"what": what, "at": at})
            })
            .collect();
        let mut v = serde_json::to_value(&d).unwrap_or_default();
        v["warn"] = json!(warn);
        v["drivers"] = json!(drivers);
        v["windows"] = json!(cfg!(windows));
        v
    }

    pub fn clean(&self) -> Result<(), String> {
        os::clean()
    }

    // --------------------------------------------------------------------------------------- what could go
    /// everything for the page. Blocks.
    pub fn state(&self, anew: bool) -> Value {
        let f = self.found(anew);
        // what to advise is told from all days, what is shown from this moment: a program that was closed or thrown
        // out is gone from the list at once
        let (rows, days) = self.rows();
        let advice = self.advice(&f, &rows, days);
        let (mut rows, timed) = self.now();
        rows.retain(|r| r.cpu >= 0.3 || r.ram >= 40 || !r.odd.is_empty());
        rows.sort_by(|a, b| {
            let w = |r: &Row| r.cpu * 60.0 + f64::from(r.ram);
            w(b).total_cmp(&w(a))
        });
        rows.truncate(20);
        let ram = |of: &[Row]| of.iter().map(|r| u64::from(r.ram)).sum::<u64>();
        let all = crate::util::memory().map_or(0, |m| m >> 20);
        let used = ram(&self.watch.lock().unwrap().now);
        let names: HashMap<&str, &str> = f
            .services
            .iter()
            .map(|s| (s.id.as_str(), s.title.as_str()))
            .collect();
        for r in &mut rows {
            if r.service {
                r.title = r
                    .title
                    .split(", ")
                    .map(|n| names.get(n).copied().unwrap_or(n))
                    .collect::<Vec<_>>()
                    .join(", ");
            }
        }
        let d = self.diary.lock().unwrap();
        json!({
            "facts": f.facts, "days": (days * 10.0).round() / 10.0, "rows": rows, "timed": timed, "used": used, "ram": all, "advice": advice,
            "starters": f.starters.iter().map(|s| json!({"id": format!("mulai:{}", s.id), "title": s.title, "on": s.on,
                "keep": known::is_starter_kept(&s.title, &s.command), "opened": f.opened.get(&exe_in(&s.command)).map(|o| o.0)})).collect::<Vec<_>>(),
            "changes": d.changes.iter().rev().take(40).collect::<Vec<_>>(),
            "admin": os::admin(), "windows": cfg!(windows),
        })
    }

    fn advice(&self, f: &Found, rows: &[Row], days: f64) -> Vec<Advice> {
        let left = self.diary.lock().unwrap().left.clone();
        let mut l = advise(f, rows, days, now_secs());
        l.retain(|a| !left.contains(&a.id));
        l
    }

    /// the same in words, for the assistant's answers. `part`: only that one of the closer look
    pub fn told(&self, part: &str) -> String {
        const PARTS: &[&str] = &["spesifikasi", "ram", "jaringan", "keamanan", "driver"];
        let whole = !PARTS.contains(&part);
        let mut closer = String::new();
        if !whole {
            let d = self.deep(false);
            closer = d.told(part);
            if part == "ram" {
                for (id, title, what) in self.warnings(&d) {
                    if id.starts_with("lihat:bocor:") {
                        closer.push_str(&format!("\nPerlu dilihat: {title}. {what}"));
                    }
                }
            }
            if part != "ram" {
                return closer;
            }
        }
        let f = self.found(false);
        let (mut rows, days) = self.rows();
        let advice = self.advice(&f, &rows, days);
        let mut t = format!("Sistem: {}.", f.facts.os);
        if let Some(b) = &f.facts.battery {
            t.push_str(&format!(
                " Baterai tinggal {}% dari kapasitas aslinya, {} siklus.",
                b.health, b.cycles
            ));
        }
        if !f.facts.plan_name.is_empty() {
            t.push_str(&format!(" Rencana daya: {}.", f.facts.plan_name));
        }
        if days < 0.04 {
            t.push_str(" Pemakaiannya baru mulai diamati; angka yang berarti ada setelah sehari.");
        }
        rows.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        t.push_str("\n\nPaling banyak memakai prosesor (rata-rata):");
        for r in rows.iter().take(6).filter(|r| r.cpu >= 0.05) {
            t.push_str(&format!("\n- {}: {:.1}%, RAM {} MB", r.title, r.cpu, r.ram));
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.ram));
        t.push_str("\n\nPaling banyak memakai RAM:");
        for r in rows.iter().take(6) {
            t.push_str(&format!("\n- {}: {} MB", r.title, r.ram));
        }
        if !whole {
            return format!("{closer}\n\n{t}");
        }
        t.push_str("\n\nSaran (belum ada yang diubah):");
        for a in &advice {
            t.push_str(&format!(
                "\n- {} [{}]: {} {} Akibatnya: {}{}",
                a.title,
                if a.safe { "aman" } else { "pikir dulu" },
                a.what,
                a.why,
                a.loses,
                if a.cost.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", a.cost)
                }
            ));
        }
        if advice.is_empty() {
            t.push_str("\n- tidak ada; semuanya terlihat perlu.");
        }
        t.push_str("\n\n");
        t.push_str(&self.deep(false).told(""));
        t
    }

    /// Which part a question is about, for a model that does not say it (small ones ask for everything).
    pub fn part_of(asked: &str) -> &'static str {
        let q = asked.to_lowercase();
        let has = |l: &[&str]| l.iter().any(|w| q.contains(w));
        if has(&["driver"]) {
            "driver"
        } else if has(&[
            "keping",
            "slot",
            "spek",
            "spesifikasi",
            "ssd",
            "hdd",
            "vga",
            "gpu",
            "kartu grafis",
        ]) {
            "spesifikasi"
        } else if has(&["virus", "defender", "malware"]) {
            "keamanan"
        } else if has(&["internet", "koneksi", "jaringan", "tersambung", "nyambung"]) {
            "jaringan"
        } else {
            ""
        }
    }

    /// the same for the person, in short. Blocks.
    pub fn said(&self) -> String {
        let f = self.found(false);
        let (mut rows, days) = self.rows();
        let advice = self.advice(&f, &rows, days);
        let mut t = format!("**{}**", f.facts.os);
        if let Some(b) = &f.facts.battery {
            t.push_str(&format!(
                " · baterai masih {}% dari waktu baru{}",
                b.health,
                if b.cycles > 0 {
                    format!(" ({} siklus)", b.cycles)
                } else {
                    String::new()
                }
            ));
        }
        rows.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        let l: Vec<String> = rows
            .iter()
            .filter(|r| r.cpu >= 0.1)
            .take(4)
            .map(|r| format!("{} {:.1}%", r.title, r.cpu).replace('.', ","))
            .collect();
        if !l.is_empty() && days >= 0.02 {
            t.push_str(&format!("\n\nProsesor, rata-rata: {}.", l.join(" · ")));
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.ram));
        let l: Vec<String> = rows
            .iter()
            .take(4)
            .map(|r| format!("{} {} MB", r.title, r.ram))
            .collect();
        if !l.is_empty() {
            t.push_str(&format!("\n\nRAM: {}.", l.join(" · ")));
        }
        let (safe, think): (Vec<&Advice>, Vec<&Advice>) =
            advice.iter().filter(|a| !a.told).partition(|a| a.safe);
        if safe.is_empty() && think.is_empty() {
            t.push_str("\n\nTidak ada yang perlu dimatikan.");
        }
        for (head, l) in [
            ("Bisa dimatikan, tidak ada yang terasa hilang", safe),
            ("Bisa dimatikan kalau tidak dipakai", think),
        ] {
            if l.is_empty() {
                continue;
            }
            t.push_str(&format!("\n\n**{head}**"));
            for a in l.iter().take(6) {
                let cost = if a.cost.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", a.cost)
                };
                t.push_str(&format!("\n- {}{cost}: {}", a.title, a.what));
            }
            if l.len() > 6 {
                t.push_str(&format!("\n- dan {} lagi", l.len() - 6));
            }
        }
        if days < 0.04 {
            t.push_str("\n\nPemakaiannya baru mulai diamati; besok angkanya lebih berarti.");
        }
        t
    }

    /// once there is something to say about it: one line for the morning. Blocks.
    pub fn news(&self) -> Option<String> {
        if self.rows().1 < 1.5 {
            return None;
        }
        let f = self.found(false);
        let (rows, days) = self.rows();
        let mut l = self.advice(&f, &rows, days);
        l.retain(|a| a.safe && !a.told);
        // only what cannot wait: a disk that dies, no protection at all
        let mut bad = self.warnings(&self.deep(false));
        bad.retain(|w| w.0.starts_with("bahaya:"));
        let mut d = self.diary.lock().unwrap();
        bad.retain(|w| !d.spoken.contains(&w.0));
        let old = l.iter().all(|a| d.spoken.contains(&a.id));
        if old && bad.is_empty() {
            return None;
        }
        let mut now: Vec<String> = l.iter().map(|a| a.id.clone()).collect();
        now.extend(bad.iter().map(|w| w.0.clone()));
        now.extend(
            d.spoken
                .iter()
                .filter(|s| s.starts_with("bahaya:"))
                .cloned(),
        );
        d.spoken = now;
        drop(d);
        self.save();
        if let Some((_, title, what)) = bad.first() {
            return Some(format!("**{title}.** {}", what.trim_end_matches('.')));
        }
        let ram: u32 = l.iter().map(|a| ram_of(&a.cost)).sum();
        Some(format!(
            "{} hal bisa dimatikan tanpa ada yang terasa hilang{}",
            l.len(),
            if ram >= 50 {
                format!(" (RAM sekitar {ram} MB)")
            } else {
                String::new()
            }
        ))
    }

    // -------------------------------------------------------------------------------------------- changing
    /// how something stands now, in the words of `set`
    fn stands(&self, id: &str) -> Option<(String, String)> {
        let f = self.found(true);
        let (kind, name) = id.split_once(':')?;
        let on = |b: bool| if b { "nyala" } else { "mati" }.to_string();
        match kind {
            "layanan" => f
                .services
                .iter()
                .find(|s| s.id == name)
                .map(|s| (s.title.clone(), word(s.start, s.running))),
            "mulai" => f
                .starters
                .iter()
                .find(|s| s.id == name)
                .map(|s| (s.title.clone(), on(s.on))),
            "rencana" => f
                .jobs
                .iter()
                .find(|j| j.id == name)
                .map(|j| (short(&j.id), on(j.on))),
            "daya" => Some(("Rencana daya".into(), f.facts.plan.clone())),
            _ => None,
        }
    }

    /// changes one thing, writes it down. Blocks: on Windows somebody may have to allow it on the screen.
    pub fn change(&self, id: &str, to: &str) -> Result<(), String> {
        let _one = self.turn.lock().unwrap();
        let (title, was) = self.stands(id).ok_or("itu sudah tidak ada di laptop ini")?;
        if was == to {
            return Ok(());
        }
        allowed(id, to)?;
        set_or_ask(id, to)?;
        let now = self.stands(id).map_or(String::new(), |s| s.1);
        if now == was {
            return Err("tidak berubah; mungkin perlu izin administrator".into());
        }
        self.diary.lock().unwrap().changes.push(Change {
            at: now_secs(),
            id: id.into(),
            title,
            was,
            now,
            undone: false,
        });
        self.save();
        Ok(())
    }

    /// takes a change back
    pub fn undo(&self, at: u64, id: &str) -> Result<(), String> {
        let _one = self.turn.lock().unwrap();
        let was = self
            .diary
            .lock()
            .unwrap()
            .changes
            .iter()
            .find(|c| c.at == at && c.id == id && !c.undone)
            .map(|c| c.was.clone())
            .ok_or("perubahan itu sudah tidak tercatat")?;
        set_or_ask(id, &was)?;
        self.stands(id);
        for c in &mut self.diary.lock().unwrap().changes {
            if c.at == at && c.id == id {
                c.undone = true;
            }
        }
        self.save();
        Ok(())
    }

    /// does not advise this any more
    pub fn leave(&self, id: &str) {
        {
            let mut d = self.diary.lock().unwrap();
            if let Some(now) = id.strip_prefix("lihat:dns:") {
                // known now; the next change is told again
                d.dns = Some(
                    now.split(',')
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect(),
                );
            } else if !d.left.iter().any(|l| l == id) {
                d.left.push(id.into());
            }
        }
        self.save();
    }
}

/// how a service starts and whether it runs, in one word that `set` understands
fn word(s: Start, running: bool) -> String {
    match (s, running) {
        (Start::Auto, _) => "otomatis",
        (Start::Manual, true) => "manual, jalan",
        (Start::Manual, false) => "manual",
        (Start::Off, _) => "mati",
    }
    .into()
}

/// the last part of a task's path
fn short(id: &str) -> String {
    id.rsplit('\\').next().unwrap_or(id).into()
}

fn allowed(id: &str, to: &str) -> Result<(), String> {
    let (kind, name) = id.split_once(':').ok_or("tidak dikenal")?;
    let off = to != "otomatis" && to != "nyala";
    if kind == "layanan" && off && known::kept(name) {
        return Err(
            "layanan ini dilindungi: tanpa ini Windows, jaringan, atau HomeSuite tidak jalan"
                .into(),
        );
    }
    Ok(())
}

fn set(id: &str, to: &str) -> Result<(), String> {
    allowed(id, to)?;
    let (kind, name) = id.split_once(':').ok_or("tidak dikenal")?;
    match (kind, to) {
        ("layanan", "otomatis") => os::set_service(name, Start::Auto, true),
        ("layanan", "manual, jalan") => os::set_service(name, Start::Manual, true),
        ("layanan", "manual") => os::set_service(name, Start::Manual, false),
        ("layanan", "mati") => os::set_service(name, Start::Off, false),
        ("mulai", "nyala" | "mati") => os::set_starter(name, to == "nyala"),
        ("rencana", "nyala" | "mati") => os::set_job(name, to == "nyala"),
        ("daya", plan) => os::set_plan(plan),
        _ => Err("tidak dikenal".into()),
    }
}

/// by itself, or with the rights that the person gives on the screen of this PC
fn set_or_ask(id: &str, to: &str) -> Result<(), String> {
    match set(id, to) {
        Err(e) if e.contains("administrator") && cfg!(windows) && !os::admin() => {
            let b = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
            match os::as_admin(&format!("--laptop-ubah {} {}", b(id), b(to)))? {
                0 => Ok(()),
                _ => Err(e),
            }
        }
        r => r,
    }
}

/// where programs of these names lie that run right now
#[cfg(windows)]
pub fn running(names: &[&str]) -> Vec<String> {
    let mut l: Vec<String> = vec![];
    for p in os::processes() {
        if names.iter().any(|n| p.name.eq_ignore_ascii_case(n)) {
            let at = os::path_of(p.pid);
            if !at.is_empty() && !l.contains(&at) {
                l.push(at);
            }
        }
    }
    l
}

/// HomeSuite-Server --laptop-ubah <what> <to what>: the same with the rights of an administrator
pub fn main(args: &[String]) -> i32 {
    let b = |s: &String| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(s)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
    };
    match args.iter().map(b).collect::<Option<Vec<_>>>().as_deref() {
        Some([id, to]) => i32::from(set(id, to).is_err()),
        _ => 2,
    }
}

/// "RAM 120 MB · prosesor 0,2%" > 120
fn ram_of(cost: &str) -> u32 {
    cost.strip_prefix("RAM ")
        .and_then(|c| c.split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// what could go, and why
fn advise(f: &Found, rows: &[Row], days: f64, now: u64) -> Vec<Advice> {
    let mut l: Vec<Advice> = vec![];
    let cost = |keys: &[String]| -> (String, f64, u32) {
        let (mut cpu, mut ram) = (0.0, 0);
        for r in rows {
            // a process that several services share is not counted for one of them
            if keys.iter().any(|k| r.key.eq_ignore_ascii_case(k)) {
                cpu += r.cpu;
                ram += r.ram;
            }
        }
        let mut t = vec![];
        if ram > 0 {
            t.push(format!("RAM {ram} MB"));
        }
        if cpu >= 0.05 {
            t.push(format!("prosesor {cpu:.1}%").replace('.', ","));
        }
        (t.join(" · "), cpu, ram)
    };
    for s in &f.services {
        if known::kept(&s.id) || s.start == Start::Off || !s.running && s.start != Start::Auto {
            continue;
        }
        let (text, cpu, ram) = cost(&[format!("layanan:{}", s.id)]);
        let is = word(s.start, s.running);
        if let Some(k) = known::of(&s.id) {
            let (ok, why) = match k.when {
                known::When::Always => (true, ""),
                known::When::NoPrinter => (
                    f.facts.printers.is_empty(),
                    "Tidak ada printer yang terpasang.",
                ),
                known::When::NoBluetooth => (
                    f.facts.bluetooth == 0,
                    "Belum pernah ada perangkat Bluetooth yang dipasangkan.",
                ),
                known::When::NoRemote => {
                    (!f.facts.remote, "Remote Desktop tidak diizinkan di sini.")
                }
            };
            // what only starts when it is called costs nothing worth a word
            if !ok || s.start == Start::Manual && ram < 15 && cpu < 0.1 {
                continue;
            }
            l.push(Advice {
                id: format!("layanan:{}", s.id),
                title: s.title.clone(),
                what: k.what.into(),
                why: why.into(),
                loses: k.loses.into(),
                cost: text,
                safe: k.safe,
                now: is,
                to: if s.start == Start::Auto && !(k.safe && k.when == known::When::Always) {
                    "manual".into()
                } else {
                    "mati".into()
                },
                told: false,
            });
        } else if !s.system && s.start == Start::Auto && s.running && (ram >= 20 || cpu >= 0.2) {
            l.push(Advice {
                id: format!("layanan:{}", s.id),
                title: s.title.clone(),
                what: if s.about.trim().is_empty() || s.about.starts_with('@') {
                    "Layanan yang dipasang oleh sebuah aplikasi.".into()
                } else {
                    s.about.chars().take(220).collect()
                },
                why: String::new(),
                loses: "Aplikasi yang memasangnya. Dengan \"manual\" ia bisa menyalakannya sendiri waktu perlu.".into(),
                cost: text,
                safe: false,
                now: is,
                to: "manual".into(),
                told: false,
            });
        }
    }
    for s in &f.starters {
        if !s.on || known::is_starter_kept(&s.title, &s.command) {
            continue;
        }
        let exe = exe_in(&s.command);
        let (text, _, ram) = cost(&[exe.clone()]);
        let last = f.opened.get(&exe).map(|o| now.saturating_sub(o.0) / 86_400);
        let edge = s.title.starts_with("MicrosoftEdgeAutoLaunch");
        let why = match last {
            // it is used: whoever wants it to start by itself is right
            Some(d) if d < 14 && !edge => continue,
            Some(d) if !edge => format!("Terakhir dibuka {d} hari lalu."),
            _ if edge => "Edge dinyalakan diam-diam supaya terasa cepat dibuka.".into(),
            _ if ram >= 60 => "Tidak terlihat pernah dibuka dari menu Mulai.".into(),
            _ => continue,
        };
        l.push(Advice {
            id: format!("mulai:{}", s.id),
            title: s.title.clone(),
            what: if cfg!(windows) {
                "Ikut menyala bersama Windows.".into()
            } else {
                "Ikut menyala bersama desktop.".into()
            },
            why,
            loses: "Tidak menyala sendiri; tetap bisa dibuka kapan saja.".into(),
            cost: text,
            safe: true,
            now: "nyala".into(),
            to: "mati".into(),
            told: false,
        });
    }
    for j in f.jobs.iter().filter(|j| j.on) {
        let id = j.id.to_lowercase();
        if let Some((_, what)) = known::TASKS.iter().find(|t| id.starts_with(t.0)) {
            l.push(Advice {
                id: format!("rencana:{}", j.id),
                title: short(&j.id),
                what: (*what).into(),
                loses: "Tidak ada yang terasa hilang.".into(),
                safe: true,
                now: "nyala".into(),
                to: "mati".into(),
                ..Advice::default()
            });
        }
    }
    if f.facts.battery.is_some() && HUNGRY.contains(&f.facts.plan.as_str()) {
        l.push(Advice {
            id: "daya:".into(),
            title: "Rencana daya".into(),
            what: format!(
                "Sekarang \"{}\": prosesor tidak pernah melambat walau menganggur.",
                f.facts.plan_name
            ),
            why: "Laptop jadi lebih panas dan baterainya lebih cepat habis.".into(),
            loses: "Tidak ada yang terasa: dengan \"Balanced\" prosesor tetap penuh waktu bekerja."
                .into(),
            safe: true,
            now: f.facts.plan.clone(),
            to: BALANCED.into(),
            ..Advice::default()
        });
    }
    // what works all day long without being a service: only told
    if days >= 0.5 {
        for r in rows
            .iter()
            .filter(|r| !r.service && r.key != "HomeSuite" && r.cpu >= 4.0)
        {
            l.push(Advice {
                id: format!("info:{}", r.key),
                title: r.title.clone(),
                what: format!("Memakai prosesor rata-rata {:.1}% sepanjang hari.", r.cpu)
                    .replace('.', ",")
                    .replace(",%", ".%"),
                why: "Tutup kalau tidak sedang dipakai, atau tanyakan pada saya apa ini.".into(),
                cost: format!("RAM {} MB", r.ram),
                told: true,
                ..Advice::default()
            });
        }
    }
    // what frees most comes first, what is safe before what needs thought
    l.sort_by_key(|a| (a.told, !a.safe, std::cmp::Reverse(ram_of(&a.cost))));
    l
}

/// HomeSuite-Server --asisten-uji laptop <folder>: looks at this PC, and changes harmless things there and back.
/// Only for the machine that builds HomeSuite.
pub fn trial(dir: &std::path::Path) -> i32 {
    let l = Laptop::new(PathBuf::from("."), dir.join("laptop.json"));
    l.look();
    std::thread::sleep(Duration::from_secs(4));
    let t = Instant::now();
    l.look();
    println!("one look takes {:?}", t.elapsed());
    let mut wrong = vec![];
    // things of its own to try with
    if cfg!(windows) {
        for (exe, args) in [
            (
                "reg.exe",
                &[
                    "add",
                    "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                    "/v",
                    "HomeSuiteUji",
                    "/t",
                    "REG_SZ",
                    "/d",
                    "\"C:\\Windows\\notepad.exe\" /x",
                    "/f",
                ][..],
            ),
            (
                "schtasks.exe",
                &[
                    "/create",
                    "/tn",
                    "HomeSuiteUji",
                    "/tr",
                    "notepad.exe",
                    "/sc",
                    "once",
                    "/st",
                    "23:59",
                    "/f",
                ][..],
            ),
        ] {
            let ok = std::process::Command::new(exe)
                .args(args)
                .status()
                .is_ok_and(|s| s.success());
            println!("{exe}: {ok}");
        }
    }
    let t = Instant::now();
    let f = l.found(true);
    println!(
        "asked in {:?}: {} services ({} run, {} with a known use), {} start with it, {} tasks, {} programs opened by somebody\n{:?}",
        t.elapsed(),
        f.services.len(),
        f.services.iter().filter(|s| s.running).count(),
        f.services.iter().filter(|s| known::of(&s.id).is_some()).count(),
        f.starters.len(),
        f.jobs.len(),
        f.opened.len(),
        f.facts
    );
    for s in &f.starters {
        println!(
            "  starts with it: {} [{}] {}",
            s.title,
            if s.on { "on" } else { "off" },
            s.command
        );
    }
    let (rows, days) = l.rows();
    for r in rows.iter().filter(|r| r.cpu > 0.2 || r.ram > 60) {
        println!("  uses: {} {:.1}% {} MB", r.title, r.cpu, r.ram);
    }
    for a in l.advice(&f, &rows, days) {
        println!("  advice: {} > {} ({})", a.id, a.to, a.cost);
    }
    println!("--- in words\n{}\n---", l.said());
    let t = Instant::now();
    let v = l.closer(true);
    println!("the closer look in {:?}: {v}", t.elapsed());
    for part in ["spesifikasi", "ram", "jaringan", "keamanan", "driver"] {
        println!("--- {part}\n{}", l.told(part));
    }
    let n = |k: &str| v[k].as_array().map_or(0, Vec::len);
    if v["cpu"].as_str().map_or(true, str::is_empty)
        || v["memory"]["total"].as_u64().unwrap_or(0) < 500
        || n("drives") == 0
        || cfg!(windows) && (n("disks") == 0 || n("talks") == 0 || v["memory"]["limit"] == 0)
    {
        wrong.push("the closer look saw too little".into());
    }
    if f.services.len() < 5 || rows.len() < 3 {
        wrong.push("too little was seen".to_string());
    }
    let mut ids: Vec<(String, &str)> = vec![];
    if cfg!(windows) {
        if f.jobs.len() < 20 {
            wrong.push(format!("only {} tasks", f.jobs.len()));
        }
        match f.starters.iter().find(|s| s.title == "HomeSuiteUji") {
            Some(s) => ids.push((format!("mulai:{}", s.id), "mati")),
            None => wrong.push("what starts with Windows is not seen".into()),
        }
        match f.jobs.iter().find(|j| j.id.ends_with("HomeSuiteUji")) {
            Some(j) => ids.push((format!("rencana:{}", j.id), "mati")),
            None => wrong.push("the new task is not seen".into()),
        }
        for s in f.services.iter().filter(|s| {
            ["Spooler", "MapsBroker", "wisvc"].contains(&s.id.as_str()) && s.start != Start::Off
        }) {
            ids.push((format!("layanan:{}", s.id), "mati"));
        }
        ids.push((
            "daya:".into(),
            if f.facts.plan == BALANCED {
                HUNGRY[0]
            } else {
                BALANCED
            },
        ));
    }
    for (id, to) in ids {
        let before = l.stands(&id).map(|s| s.1);
        let t = Instant::now();
        let r = l.change(&id, to);
        let then = l.stands(&id).map(|s| s.1);
        let at = l.diary.lock().unwrap().changes.last().map_or(0, |c| c.at);
        let back = l.undo(at, &id);
        // a service that is told to start needs a moment
        std::thread::sleep(Duration::from_secs(2));
        let after = l.stands(&id).map(|s| s.1);
        println!(
            "{id}: {before:?} > {then:?} ({r:?}, {:?}) > {after:?} ({back:?})",
            t.elapsed()
        );
        if r.is_err() || back.is_err() || then.as_deref() != Some(to) || after != before {
            wrong.push(id);
        }
    }
    for id in [
        "layanan:WinDefend",
        "layanan:dbus.service",
        "layanan:systemd-logind.service",
    ] {
        if l.change(id, "mati").is_ok() {
            wrong.push(format!("{id} is not protected"));
        }
    }
    println!(
        "{}",
        if wrong.is_empty() {
            "LAPTOP OK".into()
        } else {
            format!("LAPTOP WRONG: {wrong:?}")
        }
    );
    i32::from(!wrong.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_part() {
        for (asked, part) in [
            ("driver vga laptopku perlu diperbarui nggak?", "driver"),
            ("laptopku RAM nya berapa keping?", "spesifikasi"),
            ("laptopku kok lemot ya", ""),
            ("laptopku aman dari virus?", "keamanan"),
            (
                "program apa di laptop yang nyambung ke internet?",
                "jaringan",
            ),
        ] {
            assert_eq!(Laptop::part_of(asked), part, "{asked}");
        }
    }

    fn row(key: &str, cpu: f64, ram: u32) -> Row {
        Row {
            key: key.into(),
            title: key.into(),
            service: key.starts_with("layanan:"),
            cpu,
            ram,
            time: 100,
            ..Row::default()
        }
    }

    fn service(id: &str, start: Start, running: bool, system: bool) -> Service {
        Service {
            id: id.into(),
            title: format!("Layanan {id}"),
            start,
            running,
            system,
            ..Service::default()
        }
    }

    #[test]
    fn names_of_programs() {
        assert_eq!(
            exe_in(r#""C:\Program Files\A b\Steam.exe" -silent"#),
            "steam.exe"
        );
        assert_eq!(
            exe_in(r"C:\Program Files\A b\Steam.exe -silent"),
            "steam.exe"
        );
        assert_eq!(exe_in("/usr/bin/foo --x"), "foo");
        assert_eq!(exe_in(""), "");
    }

    #[test]
    fn what_can_go() {
        let day = 86_400;
        let (a, b, keep, printer) = if cfg!(windows) {
            ("DiagTrack", "MySQL80", "WinDefend", "Spooler")
        } else {
            (
                "apport.service",
                "mysql.service",
                "tailscaled.service",
                "cups.service",
            )
        };
        let mut f = Found {
            services: vec![
                service(a, Start::Auto, true, true),
                service(b, Start::Auto, true, false),
                service(keep, Start::Auto, true, true),
                service(printer, Start::Auto, true, true),
                service("VendorThing", Start::Auto, true, false),
                service("Kecil", Start::Auto, true, false),
            ],
            starters: vec![
                Starter {
                    id: "k|Steam".into(),
                    title: "Steam".into(),
                    command: "\"C:\\S\\steam.exe\" -silent".into(),
                    on: true,
                    all: false,
                },
                Starter {
                    id: "k|Discord".into(),
                    title: "Discord".into(),
                    command: "C:\\D\\discord.exe".into(),
                    on: true,
                    all: false,
                },
                Starter {
                    id: "k|SecurityHealth".into(),
                    title: "SecurityHealth".into(),
                    command: "x.exe".into(),
                    on: true,
                    all: true,
                },
            ],
            opened: HashMap::from([
                ("steam.exe".into(), (1000 * day, 5)),
                ("discord.exe".into(), (1039 * day, 5)),
            ]),
            ..Found::default()
        };
        let rows = [
            row(&format!("layanan:{b}"), 0.4, 310),
            row("layanan:VendorThing", 0.0, 44),
            row("layanan:Kecil", 0.0, 6),
            row("steam.exe", 0.2, 180),
            row("miner.exe", 31.0, 90),
            row("HomeSuite", 9.0, 900),
        ];
        let ids = |f: &Found, days: f64| -> Vec<String> {
            advise(f, &rows, days, 1040 * day)
                .into_iter()
                .map(|a| format!("{}>{}", a.id, a.to))
                .collect()
        };
        let l = ids(&f, 2.0);
        for want in [
            format!("layanan:{a}>mati"),
            format!("layanan:{b}>manual"),
            format!("layanan:{printer}>manual"),
            "layanan:VendorThing>manual".into(),
            "mulai:k|Steam>mati".into(),
            "info:miner.exe>".into(),
        ] {
            assert!(l.contains(&want), "{want} in {l:?}");
        }
        assert_eq!(l.len(), 6, "{l:?}");
        // the safe ones first, and what is only told last
        assert!(l[0].starts_with("mulai:k|Steam") && l[5].starts_with("info:"));
        // with a printer the queue is needed; without half a day of watching nobody is accused
        f.facts.printers = vec!["Epson L3110".into()];
        let l = ids(&f, 0.1);
        assert!(
            !l.iter()
                .any(|x| x.contains(printer) || x.starts_with("info:")),
            "{l:?}"
        );
    }

    #[test]
    fn what_is_protected() {
        let keep = if cfg!(windows) {
            "layanan:WinDefend"
        } else {
            "layanan:dbus.service"
        };
        assert!(set(keep, "mati").is_err() && allowed(keep, "otomatis").is_ok());
        assert!(set("apa saja", "mati").is_err() && set("layanan:x", "jungkir balik").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn what_runs_now() {
        let dir = std::env::temp_dir().join(format!("hs-laptop-{}", crate::util::random_token(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let l = Laptop::new(dir.clone(), dir.join("laptop.json"));
        let mut c = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        // by its number: on a server the program stands under the service that it belongs to
        let pid = c.id();
        let has = |l: &Laptop| {
            l.look();
            let w = l.watch.lock().unwrap();
            w.last.keys().any(|k| k.0 as u32 == pid)
        };
        assert!(has(&l));
        c.kill().unwrap();
        c.wait().unwrap();
        // still in the diary, and no more in the list
        assert!(!has(&l));
        assert!(!l.now().0.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn it_watches() {
        let dir = std::env::temp_dir().join(format!("hs-laptop-{}", crate::util::random_token(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let l = Laptop::new(dir.clone(), dir.join("laptop.json"));
        l.look();
        let mut x = 1u64;
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(300) {
            x = std::hint::black_box(x.wrapping_mul(31));
        }
        let t = Instant::now();
        l.look();
        eprintln!("one look: {:?}", t.elapsed());
        let (rows, days) = l.rows();
        assert!(days > 0.0 && rows.len() > 1, "{}", rows.len());
        let me = rows.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu)).unwrap();
        assert!(me.cpu > 0.5, "{me:?}");
        // kept, and read again
        l.leave("layanan:x");
        let again = Laptop::new(dir.clone(), dir.join("laptop.json"));
        assert_eq!(again.diary.lock().unwrap().left, ["layanan:x"]);
        assert!(!again.rows().0.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
