//! A closer look at the laptop, for who asks: what is in it, how full its memory really is, its drivers, its protection
//! and which program talks to the outside. Only read, never changed, and never sent anywhere: to an AI go the names of
//! programs and numbers, not addresses.
use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Stick {
    pub slot: String,
    /// 0: nothing in it
    pub mb: u64,
    pub kind: String,
    /// million transfers a second it runs at
    pub speed: u32,
    pub maker: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Drive {
    pub name: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Disk {
    #[serde(default)]
    pub name: String,
    /// SSD, HDD
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub size: u64,
    /// Healthy, Warning, Unhealthy
    #[serde(default)]
    pub health: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Gpu {
    pub name: String,
    pub mb: u64,
    pub driver: String,
    pub date: String,
    /// degrees Celsius now; 0: not told
    pub heat: u32,
    /// it runs slower at this moment because it is too hot
    pub slowed: bool,
}

/// in MB
#[derive(Clone, Debug, Default, Serialize)]
pub struct Memory {
    pub total: u64,
    pub free: u64,
    /// all that was promised to programs, and how much can be: beyond it they are closed
    pub promised: u64,
    pub limit: u64,
    /// what drivers hold and never give back to the disk
    pub drivers: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Broken {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub code: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Event {
    pub id: u32,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub times: u32,
    /// the last time, seconds
    #[serde(default)]
    pub last: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Guard {
    /// it answered
    #[serde(default)]
    pub known: bool,
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub live: bool,
    /// days since its list of bad programs was renewed, and since it looked through the PC
    #[serde(default)]
    pub list_days: Option<u32>,
    #[serde(default)]
    pub scan_days: Option<u32>,
    /// another one that is installed
    #[serde(default)]
    pub others: Vec<String>,
}

/// what the system's own tools tell, asked in one go
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Asked {
    #[serde(default)]
    pub disks: Vec<Disk>,
    #[serde(default)]
    pub broken: Vec<Broken>,
    #[serde(default)]
    pub events: Vec<Event>,
    #[serde(default)]
    pub guard: Guard,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub pid: u32,
    pub listens: bool,
    /// the other side; for one that listens, where it listens
    pub ip: std::net::IpAddr,
    pub port: u16,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Talks {
    pub title: String,
    /// how many connections to the internet
    pub out: u32,
    pub to: Vec<String>,
    /// doors that other devices can knock at
    pub open: Vec<u16>,
    /// why it should be looked at
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub odd: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Deep {
    pub cpu: String,
    pub cores: u32,
    pub sticks: Vec<Stick>,
    pub gpus: Vec<Gpu>,
    pub drives: Vec<Drive>,
    pub memory: Memory,
    #[serde(flatten)]
    pub asked: Asked,
    pub talks: Vec<Talks>,
    /// the name servers that were set by hand
    pub dns: Vec<String>,
    /// MB in the folder for things of a moment
    pub temp: u64,
}

// ------------------------------------------------------------------------------------------- memory sticks
/// the table of the firmware (SMBIOS): one entry of type 17 for each place that takes a stick
pub fn sticks(table: &[u8]) -> Vec<Stick> {
    let mut l = vec![];
    let mut at = 0;
    while at + 4 <= table.len() {
        let (kind, len) = (table[at], usize::from(table[at + 1]));
        if len < 4 || at + len > table.len() {
            break;
        }
        let d = &table[at..at + len];
        // the words stand behind it, each ended by a zero, all ended by two
        let mut end = at + len;
        while end + 1 < table.len() && (table[end] != 0 || table[end + 1] != 0) {
            end += 1;
        }
        let words: Vec<&[u8]> = table[at + len..end.min(table.len())]
            .split(|b| *b == 0)
            .collect();
        let word = |i: usize| {
            d.get(i)
                .filter(|n| **n > 0)
                .and_then(|n| words.get(usize::from(*n) - 1))
                .map_or(String::new(), |w| {
                    String::from_utf8_lossy(w).trim().to_string()
                })
        };
        let two = |i: usize| match (d.get(i), d.get(i + 1)) {
            (Some(a), Some(b)) => u16::from_le_bytes([*a, *b]),
            _ => 0,
        };
        if kind == 17 {
            let size = two(0x0c);
            let mb = match size {
                0 | 0xffff => 0,
                0x7fff if d.len() >= 0x20 => u64::from(
                    u32::from_le_bytes([d[0x1c], d[0x1d], d[0x1e], d[0x1f]]) & 0x7fff_ffff,
                ),
                s if s & 0x8000 != 0 => u64::from(s & 0x7fff) / 1024,
                s => u64::from(s),
            };
            let speed = [two(0x20), two(0x15)].into_iter().find(|s| *s > 0);
            l.push(Stick {
                slot: word(0x10),
                mb,
                kind: match d.get(0x12) {
                    Some(0x18) => "DDR3",
                    Some(0x1a) => "DDR4",
                    Some(0x1b..=0x1e) => "LPDDR",
                    Some(0x22) => "DDR5",
                    Some(0x23) => "LPDDR5",
                    _ => "",
                }
                .into(),
                speed: if mb > 0 { speed.unwrap_or(0).into() } else { 0 },
                maker: if mb > 0 { word(0x17) } else { String::new() },
            });
        }
        if kind == 127 {
            break;
        }
        at = end + 2;
    }
    l
}

// ------------------------------------------------------------------------------------------- who talks
/// the table of Windows: rows of 24 bytes, of 56 for the newer addresses
pub fn lines(table: &[u8], six: bool) -> Vec<Line> {
    let n = |at: usize| {
        table
            .get(at..at + 4)
            .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    // the number stands the way it goes over the line
    let port = |at: usize| {
        table
            .get(at..at + 2)
            .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
    };
    let row = if six { 56 } else { 24 };
    let mut l = vec![];
    for i in 0..n(0) as usize {
        let at = 4 + i * row;
        if at + row > table.len() {
            break;
        }
        let ip = |at: usize| -> std::net::IpAddr {
            if six {
                let b: [u8; 16] = table[at..at + 16].try_into().unwrap_or_default();
                let v = std::net::Ipv6Addr::from(b);
                v.to_ipv4_mapped().map_or(v.into(), Into::into)
            } else {
                std::net::Ipv4Addr::new(table[at], table[at + 1], table[at + 2], table[at + 3])
                    .into()
            }
        };
        let (state, here, here_port, there, there_port, pid) = if six {
            (n(at + 48), at, at + 20, at + 24, at + 44, n(at + 52))
        } else {
            (n(at), at + 4, at + 8, at + 12, at + 16, n(at + 20))
        };
        match state {
            2 => l.push(Line {
                pid,
                listens: true,
                ip: ip(here),
                port: port(here_port),
            }),
            5 => l.push(Line {
                pid,
                listens: false,
                ip: ip(there),
                port: port(there_port),
            }),
            _ => {}
        }
    }
    l
}

/// not in this house: an address of the internet
pub fn far(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_multicast()
                || v.is_broadcast()
                // Tailscale, and providers that share one address
                || o[0] == 100 && (64..128).contains(&o[1]))
        }
        std::net::IpAddr::V6(v) => {
            let s = v.segments()[0];
            !(v.is_loopback()
                || v.is_unspecified()
                || s & 0xfe00 == 0xfc00
                || s & 0xffc0 == 0xfe80
                || s >> 8 == 0xff)
        }
    }
}

/// a folder from which a program that belongs here does not usually run
fn odd_place(path: &str) -> Option<&'static str> {
    let p = path.to_lowercase().replace('/', "\\");
    [
        (
            r"\appdata\local\temp\",
            "jalan dari folder sementara (Temp)",
        ),
        (r"\windows\temp\", "jalan dari folder sementara (Temp)"),
        (r"\downloads\", "jalan langsung dari folder Downloads"),
        (r"\users\public\", "jalan dari folder Public"),
        (r"\$recycle.bin\", "jalan dari Recycle Bin"),
    ]
    .into_iter()
    .find(|(f, _)| p.contains(f))
    .map(|(_, w)| w)
}

/// together for each program; `who`: its name and where it lies
pub fn talks(lines: &[Line], who: impl Fn(u32) -> (String, String)) -> Vec<Talks> {
    // places where mined coins are handed in; alone it tells nothing
    const COINS: &[u16] = &[3333, 4444, 5555, 7777, 14444, 45700];
    let mut m: BTreeMap<String, (Talks, String, bool)> = BTreeMap::new();
    for l in lines {
        let (name, path) = who(l.pid);
        if name.is_empty() {
            continue;
        }
        let e = m.entry(name.clone()).or_insert_with(|| {
            let t = Talks {
                title: name,
                ..Default::default()
            };
            (t, path.clone(), false)
        });
        if l.listens {
            if !l.ip.is_loopback() && !e.0.open.contains(&l.port) {
                e.0.open.push(l.port);
            }
        } else if far(&l.ip) {
            e.0.out += 1;
            e.2 |= COINS.contains(&l.port);
            let to = std::net::SocketAddr::new(l.ip, l.port).to_string();
            if e.0.to.len() < 8 && !e.0.to.contains(&to) {
                e.0.to.push(to);
            }
        }
    }
    let mut l: Vec<Talks> = m
        .into_values()
        .filter(|(t, ..)| t.out > 0 || !t.open.is_empty())
        .map(|(mut t, path, coins)| {
            if super::known::is_disguised(&path) {
                t.odd.push(format!(
                    "namanya seperti bagian Windows, tapi letaknya di {path}"
                ));
            }
            if let Some(w) = odd_place(&path) {
                t.odd.push(w.into());
            }
            if coins && !t.odd.is_empty() {
                t.odd
                    .push("memakai port yang biasa dipakai penambang kripto".into());
            }
            t.open.sort_unstable();
            t
        })
        .collect();
    l.sort_by_key(|t| (t.odd.is_empty(), std::cmp::Reverse(t.out)));
    l
}

// ------------------------------------------------------------------------------------------- grows and grows
/// how much one program held, hour by hour (MB): does it only ever take more?
pub fn leaks(hours: &[u32]) -> bool {
    let l = &hours[hours.len().saturating_sub(8)..];
    if l.len() < 5 {
        return false;
    }
    let (first, last) = (l[0], l[l.len() - 1]);
    last >= first + 400
        && last >= first * 3 / 2
        // every hour a little more, and never clearly less: not one jump, as when a large file is opened
        && l.windows(2).all(|w| w[1] + w[0] / 50 >= w[0])
        && l.windows(2).filter(|w| w[1] > w[0] + 20).count() * 3 >= (l.len() - 1) * 2
}

// ------------------------------------------------------------------------------------------- in words
/// "32.0.15.8088" as Nvidia itself calls it: 580.88
pub fn nvidia(version: &str) -> Option<String> {
    let d: String = version.chars().filter(char::is_ascii_digit).collect();
    let d = d.get(d.len().checked_sub(5)?..)?;
    (version.split('.').count() == 4).then(|| format!("{}.{}", &d[..3], &d[3..]))
}

/// GeForce up to the 10 series: Nvidia keeps them on the branch 580
fn old_nvidia(name: &str) -> bool {
    let n = name.to_uppercase();
    let Some(i) = n.find("GTX ") else {
        return false;
    };
    let d: String = n[i + 4..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    d.len() == 3 && d.starts_with(['7', '9']) || d.len() == 4 && d.starts_with("10")
}

/// where its maker gives out drivers, and what to know about them
pub fn driver_advice(g: &Gpu) -> (String, &'static str) {
    let n = g.name.to_lowercase();
    if n.contains("nvidia") || n.contains("geforce") {
        let have = nvidia(&g.driver);
        let mut t = have
            .as_ref()
            .map_or(String::new(), |v| format!("Terpasang driver {v}. "));
        if old_nvidia(&g.name) {
            t.push_str("Untuk seri ini Nvidia berhenti di cabang 580 dan hanya memberi pembaruan keamanan, sampai Oktober 2028. Ambil versi 580 terbaru; jangan memasang 590 ke atas.");
            if have
                .and_then(|v| v[..3].parse::<u32>().ok())
                .is_some_and(|v| v < 580)
            {
                t.push_str(" PERLU DIPERBARUI: yang terpasang masih di bawah 580.");
            }
        }
        return (t, "https://www.nvidia.com/en-us/drivers/");
    }
    if n.contains("intel") {
        return (
            String::new(),
            "https://www.intel.com/content/www/us/en/download-center/home.html",
        );
    }
    if n.contains("amd") || n.contains("radeon") {
        return (
            String::new(),
            "https://www.amd.com/en/support/download/drivers.html",
        );
    }
    (String::new(), "")
}

fn gigs(mb: u64) -> String {
    format!("{:.1} GB", mb as f64 / 1024.0)
        .replace(".0 GB", " GB")
        .replace('.', ",")
}

fn event(e: &Event) -> &'static str {
    match e.id {
        4101 => "driver layar berhenti lalu pulih sendiri",
        1001 => "layar biru (Windows berhenti mendadak)",
        41 => "mati mendadak tanpa dimatikan dengan benar",
        219 => "driver gagal dimuat",
        _ if e.from.contains("WHEA") => "kesalahan perangkat keras dilaporkan prosesor",
        _ => "kejadian lain",
    }
}

impl Deep {
    /// what somebody should know, worst first: (id, title, what)
    pub fn warnings(&self) -> Vec<(String, String, String)> {
        let mut l = vec![];
        for d in self
            .asked
            .disks
            .iter()
            .filter(|d| !d.health.is_empty() && d.health != "Healthy" && d.health != "Unknown")
        {
            l.push((
                format!("bahaya:disk:{}", d.name),
                format!("Disk {} melaporkan masalah", d.name),
                "Windows menilai disk ini tidak sehat lagi. Salin data penting ke tempat lain sekarang juga.".into(),
            ));
        }
        for g in self.gpus.iter().filter(|g| g.slowed || g.heat >= 90) {
            l.push((
                "lihat:panas:grafis".into(),
                format!("{} terlalu panas{}", g.name, if g.heat > 0 { format!(": {}°C", g.heat) } else { String::new() }),
                "Kartu grafisnya melambat supaya tidak rusak. Bersihkan debu di kipas dan lubang angin, dan jangan menaruh laptop di atas kasur.".into(),
            ));
        }
        let g = &self.asked.guard;
        if g.known && g.others.is_empty() && !(g.on && g.live) {
            l.push((
                "bahaya:antivirus".into(),
                "Perlindungan Windows sedang mati".into(),
                "Microsoft Defender tidak menjaga laptop ini dan tidak ada antivirus lain. Nyalakan di Windows Security.".into(),
            ));
        } else if g.known && g.on && g.list_days.is_some_and(|d| d > 14) {
            l.push((
                "lihat:definisi".into(),
                "Daftar virus Defender sudah lama".into(),
                format!(
                    "Terakhir diperbarui {} hari lalu. Jalankan Windows Update.",
                    g.list_days.unwrap_or(0)
                ),
            ));
        }
        for d in &self.drives {
            if d.total > 0 && d.free < d.total / 20 && d.free < 20 << 30 {
                l.push((
                    format!("lihat:penuh:{}", d.name),
                    format!("Disk {} hampir penuh", d.name),
                    format!(
                        "Sisa {} dari {}. Windows melambat kalau disknya penuh.",
                        gigs(d.free >> 20),
                        gigs(d.total >> 20)
                    ),
                ));
            }
        }
        let m = &self.memory;
        if m.limit > 0 && m.promised * 100 >= m.limit * 90 {
            l.push((
                "lihat:ram".into(),
                "Memori hampir habis dijanjikan".into(),
                format!("Program sudah memesan {} dari batas {}. Kalau habis, program bisa tertutup sendiri: tutup yang tidak dipakai.", gigs(m.promised), gigs(m.limit)),
            ));
        }
        if m.drivers >= 2048 {
            l.push((
                "lihat:pool".into(),
                "Driver memegang banyak RAM".into(),
                format!("{} dipegang driver dan tidak bisa dilepas, biasanya di bawah 1 GB. Sering karena driver jaringan yang bocor: perbarui drivernya, lalu mulai ulang.", gigs(m.drivers)),
            ));
        }
        for b in &self.asked.broken {
            l.push((
                format!("lihat:driver:{}", b.name),
                format!("Driver bermasalah: {}", b.name),
                match b.code {
                    28 => "Drivernya belum terpasang.".into(),
                    22 => "Perangkatnya dimatikan di Device Manager. Kalau memang sengaja, tidak apa-apa.".into(),
                    43 => "Windows menghentikannya karena melaporkan kerusakan (kode 43).".into(),
                    c => format!("Device Manager memberi kode {c}."),
                },
            ));
        }
        for e in &self.asked.events {
            // one driver that did not load, or one hard switching off, is everyday life
            if matches!(e.id, 219 | 41) && e.times < 3 {
                continue;
            }
            l.push((
                format!("lihat:kejadian:{}", e.id),
                format!("{}x dalam 30 hari: {}", e.times, event(e)),
                match e.id {
                    4101 => "Biasanya driver kartu grafis atau kartu grafis yang terlalu panas.".into(),
                    1001 => "Kalau berulang: perbarui driver, dan periksa RAM dengan Windows Memory Diagnostic.".into(),
                    41 => "Bisa karena baterai habis, kepanasan, atau tombol daya ditahan.".into(),
                    219 => "Biasanya tidak terasa. Lihat Device Manager kalau ada perangkat yang tidak jalan.".into(),
                    _ => "Bisa RAM, prosesor, atau slot kartu. Kalau berulang, bawa ke tempat servis.".into(),
                },
            ));
        }
        l
    }

    /// for an answer. No addresses, no numbers of devices: whoever answers may sit outside this house
    pub fn told(&self, part: &str) -> String {
        let all = part.is_empty();
        let mut t = vec![];
        if all || part == "spesifikasi" {
            t.push(format!(
                "Prosesor: {} ({} inti logis).",
                self.cpu, self.cores
            ));
            for g in &self.gpus {
                t.push(format!(
                    "Kartu grafis: {}{}.",
                    g.name,
                    if g.mb > 0 {
                        format!(", {}", gigs(g.mb))
                    } else {
                        String::new()
                    }
                ));
            }
            let l: Vec<String> = self
                .sticks
                .iter()
                .map(|s| {
                    if s.mb == 0 {
                        format!("{} kosong", s.slot)
                    } else {
                        format!("{} {} {} {} MT/s", s.slot, gigs(s.mb), s.kind, s.speed)
                    }
                })
                .collect();
            t.push(format!(
                "RAM: {}{}.",
                gigs(self.memory.total),
                if l.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", l.join("; "))
                }
            ));
            for d in &self.asked.disks {
                let health = if d.health.is_empty() {
                    String::new()
                } else {
                    format!(", kondisi {}", d.health)
                };
                t.push(format!(
                    "Disk: {} {} {}{health}.",
                    d.name,
                    d.kind,
                    gigs(d.size >> 20)
                ));
            }
            for d in &self.drives {
                t.push(format!(
                    "{} sisa {} dari {}.",
                    d.name,
                    gigs(d.free >> 20),
                    gigs(d.total >> 20)
                ));
            }
        }
        if all || part == "ram" {
            let m = &self.memory;
            let limit = if m.limit > 0 {
                format!(" dari batas {}", gigs(m.limit))
            } else {
                String::new()
            };
            t.push(format!(
                "RAM bebas {} dari {}; dipesan program {}{limit}; dipegang driver {}.",
                gigs(m.free),
                gigs(m.total),
                gigs(m.promised),
                gigs(m.drivers)
            ));
        }
        if part == "jaringan" {
            let l: Vec<String> = self
                .talks
                .iter()
                .filter(|x| x.out > 0)
                .take(12)
                .map(|x| format!("{} ({})", x.title, x.out))
                .collect();
            t.push(if l.is_empty() {
                "Sambungan ke internet: tidak ada yang terlihat.".into()
            } else {
                format!(
                    "Program dengan sambungan ke internet (jumlahnya): {}.",
                    l.join(", ")
                )
            });
            let l: Vec<&str> = self
                .talks
                .iter()
                .filter(|x| !x.open.is_empty())
                .map(|x| x.title.as_str())
                .take(12)
                .collect();
            if !l.is_empty() {
                t.push(format!(
                    "Bisa dihubungi dari perangkat lain di jaringan: {}.",
                    l.join(", ")
                ));
            }
            for x in self.talks.iter().filter(|x| !x.odd.is_empty()) {
                // where it lies has the name of the person in it
                t.push(format!(
                    "Perlu dicek, belum tentu berbahaya: {} (alasannya di halaman Laptop).",
                    x.title
                ));
            }
        }
        if all || part == "keamanan" {
            let g = &self.asked.guard;
            t.push(if !g.others.is_empty() {
                format!("Antivirus: {}.", g.others.join(", "))
            } else if !g.known {
                "Antivirus: tidak bisa dibaca.".into()
            } else {
                let mut s = format!(
                    "Microsoft Defender {}",
                    if g.on && g.live { "nyala" } else { "MATI" }
                );
                if let Some(d) = g.scan_days {
                    s.push_str(&format!(", pemeriksaan terakhir {d} hari lalu"));
                }
                s + "."
            });
        }
        if part == "driver" {
            for g in &self.gpus {
                let (a, at) = driver_advice(g);
                t.push(format!(
                    "{}: driver {} ({}). {a} Resmi: {at}",
                    g.name, g.driver, g.date
                ));
            }
            if self.asked.broken.is_empty() {
                t.push("Tidak ada perangkat yang drivernya bermasalah.".into());
            }
        }
        for (id, title, what) in self.warnings() {
            let of = match id.split(':').nth(1).unwrap_or("") {
                "disk" | "penuh" => "spesifikasi",
                "ram" | "pool" => "ram",
                "antivirus" | "definisi" => "keamanan",
                _ => "driver",
            };
            if all || part == of {
                t.push(format!("Perlu dilihat: {title}. {what}"));
            }
        }
        t.join("\n")
    }
}

/// how much lies in a folder, MB; gives up after a while
#[cfg_attr(not(windows), allow(dead_code))]
pub fn size_of(dir: &std::path::Path, most: Duration) -> u64 {
    let begun = std::time::Instant::now();
    let (mut sum, mut left) = (0u64, vec![dir.to_path_buf()]);
    while let Some(d) = left.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            // (a link is not followed)
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                left.push(e.path());
            } else {
                sum += m.len();
            }
        }
        if begun.elapsed() > most {
            break;
        }
    }
    sum >> 20
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_sticks() {
        let one = |size: u16, words: &str| {
            let mut d = vec![0u8; 0x22];
            d[0] = 17;
            d[1] = 0x22;
            d[0x0c..0x0e].copy_from_slice(&size.to_le_bytes());
            d[0x10] = 1;
            d[0x12] = 0x18;
            d[0x15..0x17].copy_from_slice(&1600u16.to_le_bytes());
            d[0x17] = 2;
            d.extend(words.replace('|', "\0").as_bytes());
            d.extend([0, 0]);
            d
        };
        let mut t = vec![0u8, 6, 0, 0, 0, 0, 0, 0]; // something else before, without words
        t.extend(one(8192, "DIMM A|Samsung"));
        t.extend(one(0, "DIMM B"));
        t.extend([127, 4, 0, 0, 0, 0]);
        let l = sticks(&t);
        assert_eq!(l.len(), 2);
        assert_eq!(
            (
                l[0].slot.as_str(),
                l[0].mb,
                l[0].speed,
                l[0].maker.as_str(),
                l[0].kind.as_str()
            ),
            ("DIMM A", 8192, 1600, "Samsung", "DDR3")
        );
        assert_eq!((l[1].slot.as_str(), l[1].mb), ("DIMM B", 0));
        for n in 0..t.len() {
            sticks(&t[..n]); // cut off anywhere: no fall
        }
    }

    #[test]
    fn who_talks() {
        let row = |state: u32, here: [u8; 4], hp: u16, there: [u8; 4], tp: u16, pid: u32| {
            let mut r = state.to_le_bytes().to_vec();
            r.extend(here);
            r.extend(hp.to_be_bytes());
            r.extend([0, 0]);
            r.extend(there);
            r.extend(tp.to_be_bytes());
            r.extend([0, 0]);
            r.extend(pid.to_le_bytes());
            r
        };
        let mut t = 5u32.to_le_bytes().to_vec();
        t.extend(row(5, [192, 168, 1, 2], 5000, [8, 8, 8, 8], 443, 1));
        t.extend(row(2, [0, 0, 0, 0], 445, [0; 4], 0, 2));
        t.extend(row(2, [127, 0, 0, 1], 9, [0; 4], 0, 1));
        t.extend(row(5, [192, 168, 1, 2], 5001, [9, 9, 9, 9], 4444, 3));
        t.extend(row(5, [127, 0, 0, 1], 5001, [127, 0, 0, 1], 80, 4));
        let l = lines(&t, false);
        assert_eq!(l.len(), 5);
        let w = talks(&l, |pid| match pid {
            1 => (
                "brave.exe".into(),
                r"C:\Program Files\Brave\brave.exe".into(),
            ),
            2 => ("System".into(), String::new()),
            3 => (
                "x.exe".into(),
                r"C:\Users\a\AppData\Local\Temp\x.exe".into(),
            ),
            _ => ("y.exe".into(), String::new()),
        });
        assert_eq!(
            w.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
            ["x.exe", "brave.exe", "System"]
        );
        assert_eq!(
            (w[0].odd.len(), w[1].odd.len(), w[1].out, w[1].open.len()),
            (2, 0, 1, 0)
        );
        assert_eq!(w[2].open, [445]);
        lines(&t[..30], false);
        lines(&t, true);
        // an AI is told no address and no folder
        let d = Deep {
            talks: w,
            ..Default::default()
        };
        let said = d.told("jaringan");
        assert!(
            said.contains("brave.exe (1)")
                && said.contains("x.exe")
                && !said.contains("8.8.8.8")
                && !said.contains("Users"),
            "{said}"
        );
    }

    #[test]
    fn grows() {
        assert!(leaks(&[500, 620, 760, 890, 1010, 1150]));
        assert!(!leaks(&[500, 620, 760]));
        assert!(!leaks(&[500, 505, 500, 1500, 1500, 1502])); // one large file
        assert!(!leaks(&[500, 900, 600, 1000, 700, 1100])); // comes and goes
        assert!(!leaks(&[40, 60, 90, 120, 150, 180]));
    }

    #[test]
    fn drivers() {
        assert_eq!(nvidia("32.0.15.8088").as_deref(), Some("580.88"));
        assert_eq!(nvidia("1"), None);
        let g = |n: &str, d: &str| {
            driver_advice(&Gpu {
                name: n.into(),
                driver: d.into(),
                ..Default::default()
            })
            .0
        };
        let t = g("NVIDIA GeForce GTX 980M", "31.0.15.5222");
        assert!(
            t.contains("552.22") && t.contains("580") && t.contains("PERLU DIPERBARUI"),
            "{t}"
        );
        assert!(!g("NVIDIA GeForce GTX 980M", "32.0.15.8088").contains("PERLU DIPERBARUI"));
        assert!(!g("NVIDIA GeForce GTX 1650", "32.0.15.8088").contains("cabang"));
    }

    #[test]
    fn what_matters() {
        let mut d = Deep::default();
        assert!(d.warnings().is_empty());
        d.asked = serde_json::from_str(r#"{"disks":[{"name":"X","kind":"SSD","size":1,"health":"Unhealthy"}],"broken":[{"name":"Y","code":28}],"events":[{"id":41,"times":1},{"id":4101,"times":2}],"guard":{"known":true,"on":true,"live":false}}"#).unwrap();
        let l: Vec<String> = d.warnings().into_iter().map(|w| w.0).collect();
        assert_eq!(
            l,
            [
                "bahaya:disk:X",
                "bahaya:antivirus",
                "lihat:driver:Y",
                "lihat:kejadian:4101"
            ]
        );
        assert!(
            d.told("driver").contains("belum terpasang") && !d.told("driver").contains("Disk X")
        );
    }
}
