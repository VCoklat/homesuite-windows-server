//! What needs no model: short orders in plain words. "ingatkan besok jam 7 bayar listrik", "ingat ya, ...", "jadwal
//! besok", "mode rahasia", "stop". They are done at once, the same way every time, and also while no model is there.
use std::sync::OnceLock;

use regex_lite::Regex;

use super::dates::{self, At};
use super::lists::{Item, Kind};
use crate::util::date_of;

#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Help,
    /// the model may be fetched now
    Setup,
    /// the talk so far is not looked at any more
    New,
    Secret(Option<bool>),
    /// an online model, by its name if there are several
    Online(String),
    Local,
    Stop,
    /// the model on this PC is started again
    Restart,
    /// what runs on this PC, and what could go
    Laptop,
    /// a topic to learn from an online model
    Study(String),
    Remember(String),
    Remind(Box<Item>),
    /// "catat ...": what is to be noted, in the person's words
    Note(String),
    /// "mockupnya udah selesai": what is done
    Done(String),
    /// "batalin rapat senin": what does not happen
    Cancel(String),
    /// "rapat Pak Andi pindah ke Rabu jam 1 siang": what, and to when
    Move(String, String),
    /// what is in the lists: which kind, from and to which day, and how it is called
    List(Option<Kind>, Option<(i64, i64)>, String),
}

fn re(cell: &'static OnceLock<Regex>, s: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(s).unwrap())
}

/// "asisten, tolong ..." > "..."
fn bare(text: &str) -> &str {
    static HELLO: OnceLock<Regex> = OnceLock::new();
    let r = re(
        &HELLO,
        r"(?i)^(?:@?asisten[\s,:!]+|hai[\s,!]+|halo[\s,!]+|hey[\s,!]+|tolong\s+|tlg\s+|plis\s+|please\s+|coba\s+|dong\s+|bisa\s+(?:tolong\s+)?)+",
    );
    let t = text.trim();
    t[r.find(t).map_or(0, |m| m.end())..].trim()
}

pub fn read(text: &str, now: At) -> Option<Order> {
    let t = bare(text);
    let low = t.to_lowercase();
    let low = low.trim_end_matches(['.', '!', '?']).trim();
    let (first, rest) = low.split_once(char::is_whitespace).unwrap_or((low, ""));
    let rest = rest.trim();
    match first {
        "/bantuan" | "/help" | "/start" => return Some(Order::Help),
        "/baru" | "/new" | "/reset" => return Some(Order::New),
        "/rahasia" | "/secret" => return Some(Order::Secret(on_off(rest))),
        "/online" => return Some(Order::Online(rest.into())),
        "/lokal" | "/local" => return Some(Order::Local),
        "/stop" => return Some(Order::Stop),
        "/ulang" | "/restart" => return Some(Order::Restart),
        "/laptop" | "/pc" => return Some(Order::Laptop),
        "/belajar" => {
            let topic = t.split_once(char::is_whitespace).map_or("", |x| x.1);
            return Some(Order::Study(topic.trim().into()));
        }
        _ => {}
    }
    static STUDY: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = re(
        &STUDY,
        r"(?i)^(?:pelajari|belajar|belajarlah)\s+(?:(?:tentang|soal|topik|mengenai)\s+(.+?)(?:\s+(?:dari|ke|lewat)\s+ai\s+online)?|(.+?)\s+(?:dari|ke|lewat)\s+ai\s+online)[.!]*$",
    )
    .captures(t)
    {
        let topic = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
        return Some(Order::Study(topic.into()));
    }
    static LAPTOP: OnceLock<Regex> = OnceLock::new();
    if re(
        &LAPTOP,
        r"^(?:cek|check|periksa|lihat|status|kondisi|keadaan|bersihkan|bersihin)\s+(?:kondisi\s+|keadaan\s+|kesehatan\s+)?(?:laptop|laptopku|laptopnya|pc|pcku|komputer|komputerku|windows|windowsnya|os|os nya|servis|service|services|startup|proses|background)(?:\s+(?:ini|saya|aku|gue|gw|dong|ya|dulu|nih|sekarang))*$",
    )
    .is_match(low)
    {
        return Some(Order::Laptop);
    }
    match low {
        "bantuan" | "help" => return Some(Order::Help),
        "siapkan"
        | "siapkan ai"
        | "siapkan modelnya"
        | "siapkan model"
        | "unduh model"
        | "unduh modelnya"
        | "ya siapkan"
        | "ya, siapkan"
        | "iya siapkan"
        | "siapkan suara"
        | "siapkan pendengaran"
        | "siapkan pesan suara" => return Some(Order::Setup),
        "mulai baru" | "chat baru" | "obrolan baru" | "mulai obrolan baru" => {
            return Some(Order::New)
        }
        "jalankan ulang ai" | "nyalakan ulang ai" | "restart ai" | "ulang ai"
        | "jalankan ulang" | "hidupkan ulang ai" | "nyalakan ai" | "jalankan ai" => {
            return Some(Order::Restart)
        }
        "stop" | "berhenti" | "stop dulu" | "udah stop" | "cukup" => return Some(Order::Stop),
        "pakai lokal" | "pakai ai lokal" | "pakai model lokal" | "pake lokal" => {
            return Some(Order::Local)
        }
        "pakai online" | "pakai ai online" | "pake online" => {
            return Some(Order::Online(String::new()))
        }
        _ => {}
    }
    if let Some(r) = low
        .strip_prefix("mode rahasia")
        .or(low.strip_suffix("mode rahasia"))
    {
        if r.split_whitespace().count() <= 1 {
            return Some(Order::Secret(on_off(r.trim())));
        }
    }
    if let Some(o) = list(low, now.day) {
        return Some(o);
    }
    if let Some(i) = remind(t, now) {
        return Some(Order::Remind(Box::new(i)));
    }
    if let Some(m) = remember(t) {
        return Some(Order::Remember(m));
    }
    static DONE: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = re(
        &DONE,
        r"^(?:tugas\s+|soal\s+)?(.{3,60}?)\s+(?:udah|sudah|dah|telah)\s+(?:selesai|beres|kelar|rampung|dibayar|dikirim|dikerjakan|dikerjain)(?:\s+(?:ya|kok|nih|semua))*$|^(?:sudah|udah)\s+(?:selesai|beres|kelar|bayar|kirim)\s+(.{3,60})$",
    )
    .captures(low)
    {
        if !t.trim_end().ends_with('?') {
            return Some(Order::Done(
                c.get(1).or(c.get(2)).map_or("", |m| m.as_str()).into(),
            ));
        }
    }
    static MARK: OnceLock<Regex> = OnceLock::new();
    static CANCEL: OnceLock<Regex> = OnceLock::new();
    static MOVE: OnceLock<Regex> = OnceLock::new();
    if !t.trim_end().ends_with('?') {
        let first = |c: &regex_lite::Captures| {
            (1..c.len())
                .find_map(|i| c.get(i))
                .map_or(String::new(), |m| m.as_str().trim().to_string())
        };
        if let Some(c) = re(
            &MARK,
            r"^(?:tandai|tandain|centang|checklist)\s+(?:tugas\s+|soal\s+)?(.{3,60}?)\s+(?:sebagai\s+)?(?:sudah\s+|udah\s+)?(?:selesai|beres|kelar)(?:\s+(?:ya|dong|nih|deh))*$",
        )
        .captures(low)
        {
            return Some(Order::Done(first(&c)));
        }
        if let Some(c) = re(
            &CANCEL,
            r"^(?:batalin|batalkan|cancel)\s+(?:jadwal\s+|tugas\s+|acara\s+)?(.{3,80}?)(?:\s+(?:ya|dong|aja|deh))*$|^(.{3,80}?)\s+(?:batal|dibatalkan|dibatalin|nggak jadi|gak jadi|ga jadi|tidak jadi)(?:\s+(?:ya|aja|deh|nih))*$",
        )
        .captures(low)
        {
            return Some(Order::Cancel(first(&c)));
        }
        if let Some(c) = re(
            &MOVE,
            r"^(.{3,80}?)\s+(?:dipindah|dipindahkan|dipindahin|pindah|diundur|mundur|dimajukan|maju|diganti|ganti|digeser|geser)\s+(?:(?:ke|jadi|menjadi)\s+)+(.{3,60})$",
        )
        .captures(low)
        .or_else(|| {
            static MAKE: OnceLock<Regex> = OnceLock::new();
            re(
                &MAKE,
                r"^(?:pindahin|pindahkan|undurin|undur|majuin|majukan|geserin|geser|ubah|ganti)\s+(?:jadwal\s+)?(.{3,80}?)\s+(?:ke|jadi|menjadi)\s+(.{3,60})$",
            )
            .captures(low)
        }) {
            return Some(Order::Move(c[1].trim().into(), c[2].trim().into()));
        }
    }
    static NOTE: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = re(
        &NOTE,
        r"(?is)^(?:catat|catet|catatkan|jadwalkan|jadwalin|(?:masukkan|masukin|tambahkan|tambahin|simpan)\s+(?:ke\s+)?(?:jadwal|tugas|wishlist|daftar|catatan)|ingatkan|ingetin|ingatin)\b[\s,:]*(?:ya\b|dong\b|ini\b)?[\s,:]*(.+)$",
    )
    .captures(t)
    {
        let what = c[1].trim();
        if what.chars().count() > 3 && !what.ends_with('?') {
            return Some(Order::Note(t.into()));
        }
    }
    None
}

fn on_off(s: &str) -> Option<bool> {
    match s {
        "nyala" | "on" | "aktif" | "hidup" | "nyalakan" | "aktifkan" => Some(true),
        "mati" | "off" | "matikan" | "selesai" | "nonaktif" | "keluar" => Some(false),
        _ => None,
    }
}

/// an answer to something that was noted: "hapus", "batal", "selesai"
pub fn word_for_note(text: &str) -> Option<&'static str> {
    let t = text.trim().to_lowercase();
    let t = t.trim_end_matches(['.', '!']).trim();
    Some(match t {
        "hapus" | "hapus aja" | "hapus saja" | "salah" | "bukan" | "ga usah" | "gak usah"
        | "nggak usah" | "tidak usah" | "ga perlu" | "gak perlu" | "tidak perlu" | "buang"
        | "delete" => "hapus",
        "batal" | "dibatalkan" | "ga jadi" | "gak jadi" | "gajadi" | "tidak jadi" => "batal",
        "selesai" | "sudah" | "udah" | "beres" | "done" | "sudah selesai" | "udah selesai" => {
            "selesai"
        }
        _ => return None,
    })
}

// --------------------------------------------------------------------------------------------- lists
fn list(low: &str, today: i64) -> Option<Order> {
    static ASK: OnceLock<Regex> = OnceLock::new();
    let c = re(
        &ASK,
        r"^(?:apa\s+(?:saja\s+|aja\s+)?|lihat\s+|liat\s+|tampilkan\s+|daftar\s+|cek\s+|ada\s+)*(jadwal|agenda|acara|kegiatan|tugas|todo|to-do|kerjaan|lomba|peluang|kompetisi|beasiswa|tempat|wishlist|catatan)(?:ku|nya)?(?:\s+(?:saya|aku|gue|gw|kencan|date|kita))?(?:\s+(?:apa\s+)?(?:saja|aja|apa))?(?:\s+(?:untuk\s+)?(hari ini|besok|lusa|minggu ini|minggu depan|bulan ini))?(?:\s+(?:apa\s+)?(?:saja|aja|apa))?$",
    )
    .captures(low);
    let (kind, when) = match &c {
        Some(c) => (
            match &c[1] {
                "jadwal" | "agenda" | "acara" | "kegiatan" => Some(Kind::Plan),
                "tugas" | "todo" | "to-do" | "kerjaan" => Some(Kind::Task),
                "lomba" | "peluang" | "kompetisi" | "beasiswa" => Some(Kind::Chance),
                "tempat" | "wishlist" => Some(Kind::Place),
                _ => None,
            },
            c.get(2).map_or("", |w| w.as_str()),
        ),
        None => {
            // "besok ada apa", "ada apa hari ini"
            static DAY: OnceLock<Regex> = OnceLock::new();
            let c = re(
                &DAY,
                r"^(?:(hari ini|besok|lusa|minggu ini|minggu depan)\s+(?:aku\s+|saya\s+)?(?:ada\s+)?(?:apa|acara apa|jadwal apa|kegiatan apa)(?:\s+(?:aja|saja))?|(?:ada\s+)?apa\s+(?:aja\s+|saja\s+)?(hari ini|besok|lusa|minggu ini|minggu depan))$",
            )
            .captures(low)?;
            (None, c.get(1).or(c.get(2)).map_or("", |w| w.as_str()))
        }
    };
    let monday = today - dates::weekday(today) as i64;
    let days = match when {
        "hari ini" => Some((today, today)),
        "besok" => Some((today + 1, today + 1)),
        "lusa" => Some((today + 2, today + 2)),
        "minggu ini" => Some((today, monday + 6)),
        "minggu depan" => Some((monday + 7, monday + 13)),
        "bulan ini" => {
            let (y, m, _) = crate::util::civil(today);
            let (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            Some((today, dates::from_civil(y, m, 1)? - 1))
        }
        _ => None,
    };
    let what = match kind {
        Some(Kind::Plan) => "Jadwal",
        Some(Kind::Task) => "Tugas",
        Some(Kind::Chance) => "Lomba dan peluang",
        Some(Kind::Place) => "Tempat yang ingin dikunjungi",
        None => "Catatan",
    };
    let head = match (when, days) {
        ("", _) => what.to_string(),
        ("besok" | "lusa" | "hari ini", Some((d, _))) => {
            format!("{what} {when} ({})", dates::long(d))
        }
        (w, _) => format!("{what} {w}"),
    };
    Some(Order::List(kind, days, head))
}

// ----------------------------------------------------------------------------------------- remembering
/// "ingat ya, aku tidak suka kopi asam" > "aku tidak suka kopi asam"
fn remember(t: &str) -> Option<String> {
    static ASK: OnceLock<Regex> = OnceLock::new();
    let c = re(
        &ASK,
        r"(?is)^(?:ingatlah|ingat-ingat|ingat|inget|remember)\b(?:\s+(?:ya|dong|baik-baik|ini|that))*\s*[,:]?\s*(?:(?:bahwa|kalau|kalo|klo|yah)\s+)?(.+)$",
    )
    .captures(t)?;
    let what = c[1].trim();
    let low = what.to_lowercase();
    // a question ("ingat ga kemarin ...?") is none, and "ingat" alone neither
    if what.ends_with('?')
        || ["ga ", "gak ", "nggak ", "tidak ", "kah ", "gk "]
            .iter()
            .any(|w| low.starts_with(w))
        || what.split_whitespace().count() < 2
    {
        return None;
    }
    let mut s = what.trim_end_matches(['.', '!']).trim().to_string();
    // it stands alone on a page: with a large first letter
    if let Some(f) = s.chars().next() {
        s = f.to_uppercase().collect::<String>() + &s[f.len_utf8()..];
    }
    Some(s)
}

// ------------------------------------------------------------------------------------------ reminding
const PARTS: &str = "pagi|subuh|siang|sore|petang|malam|malem|mlm";
const DAYS: &str = "senin|senen|selasa|rabu|kamis|jumat|jum'at|sabtu|minggu|ahad";
const MONTHS: &str = "januari|februari|maret|april|mei|juni|juli|agustus|september|oktober|november|desember|jan|feb|mar|apr|jun|jul|agu|sep|okt|nov|des";

fn count_word(w: &str) -> Option<i64> {
    Some(match w {
        "se" | "satu" => 1,
        "dua" => 2,
        "tiga" => 3,
        "empat" => 4,
        "lima" => 5,
        "enam" => 6,
        "tujuh" => 7,
        "delapan" => 8,
        "sembilan" => 9,
        "sepuluh" => 10,
        "lima belas" => 15,
        "dua puluh" => 20,
        "tiga puluh" => 30,
        n => n.parse().ok()?,
    })
}

/// "20 menit lagi", "sejam lagi", "setengah jam lagi", "2 hari lagi": minutes from now, and where it stands
fn from_now(low: &str) -> Option<(i64, bool)> {
    static R: OnceLock<Regex> = OnceLock::new();
    let c = re(
        &R,
        r"(?:^|\s)(\d{1,3}|setengah|satu|dua puluh|dua|tiga puluh|tiga|empat|lima belas|lima|enam|tujuh|delapan|sembilan|sepuluh|se)\s*(menit|mnt|jam|hari|minggu)(\s+setengah)?\s+lagi",
    )
    .captures(low)?;
    let unit = match &c[2] {
        "menit" | "mnt" => 1,
        "jam" => 60,
        "hari" => 1440,
        _ => 7 * 1440,
    };
    if &c[1] == "setengah" {
        return Some((unit / 2, unit >= 1440));
    }
    let n = count_word(&c[1])? * unit + if c.get(3).is_some() { unit / 2 } else { 0 };
    Some((n, unit >= 1440))
}

/// what is left of an order without the words that say when
fn without_when(t: &str) -> String {
    static W: OnceLock<Regex> = OnceLock::new();
    let r = re(
        &W,
        &format!(
            r"(?i)\b(?:(?:sekitar|kira-kira)\s+)?(?:\d{{1,3}}|setengah|satu|dua puluh|dua|tiga puluh|tiga|empat|lima belas|lima|enam|tujuh|delapan|sembilan|sepuluh|se)\s*(?:menit|mnt|jam|hari|minggu)(?:\s+setengah)?\s+lagi\b|\b(?:tiap|setiap)\s+(?:hari\s+)?(?:(?:{DAYS})|hari|minggu|bulan|(?:tanggal|tgl)\s*\d{{1,2}}|{PARTS})?(?:\s+(?:{PARTS}))?\b|\b(?:di\s+)?(?:jam|jm|pukul|pkl|pk)\.?\s*(?:setengah\s*)?\d{{1,2}}(?:[.:]\d{{2}})?(?:\s*(?:{PARTS}|wib|wita|wit))*\b|\b\d{{1,2}}[.:]\d{{2}}(?:\s*(?:{PARTS}|wib|wita|wit))*\b|\b(?:pada\s+|di\s+)?(?:hari\s+)?(?:{DAYS})(?:\s+(?:depan|dpn|ini|besok|{PARTS}))*\b|\b(?:besok lusa|besok|bsk|besuk|lusa|hari ini|nanti|ntar|minggu depan)(?:\s+(?:{PARTS}))?\b|\b(?:{PARTS}) ini\b|\b(?:pada\s+)?(?:tgl|tanggal)\.?\s*\d{{1,2}}(?:\s+(?:{MONTHS})\b)?(?:\s+20\d\d)?|\b\d{{1,2}}\s+(?:{MONTHS})\b(?:\s+20\d\d)?|\b\d{{1,2}}/\d{{1,2}}(?:/\d{{2,4}})?\b"
        ),
    );
    let t = r.replace_all(t, " ");
    static FILL: OnceLock<Regex> = OnceLock::new();
    let f = re(
        &FILL,
        r"(?i)^(?:[\s,:.-]+|(?:aku|saya|gue|gw|gua|ku|aq|kami|kita|ya|yah|dong|deh|untuk|utk|buat|bwt|agar|supaya|biar|kalau|kalo|bahwa|soal|tentang|lagi|pada|di|to|me|jangan\s+lupa)\b)+",
    );
    let mut s = t.split_whitespace().collect::<Vec<_>>().join(" ");
    while let Some(m) = f.find(&s) {
        if m.end() == 0 {
            break;
        }
        s = s[m.end()..].trim().to_string();
    }
    static END: OnceLock<Regex> = OnceLock::new();
    let e = re(
        &END,
        r"(?i)(?:[\s,:.!-]+|\s(?:ya|dong|deh|pada|di|nanti))+$",
    );
    let cut = e.find(&s).map_or(s.len(), |m| m.start());
    s.truncate(cut);
    s
}

fn remind(t: &str, now: At) -> Option<Item> {
    static ASK: OnceLock<Regex> = OnceLock::new();
    let c = re(
        &ASK,
        r"(?is)^(?:ingat(?:kan|in)|inget(?:in|kan)|bangunkan|bangunin|remind(?:\s+me)?|pengingat)\b(.*)$",
    )
    .captures(t)?;
    let what = c[1].trim();
    if what.ends_with('?') {
        return None;
    }
    let low = what.to_lowercase();
    let wake = t.to_lowercase().starts_with("bangun");
    let mut i = Item {
        kind: Kind::Plan,
        title: without_when(what),
        exact: true,
        hand: true,
        ..Item::default()
    };
    if i.title.is_empty() {
        if !wake {
            return None;
        }
        i.title = "Bangun".into();
    } else if let Some(f) = i.title.chars().next() {
        i.title = f.to_uppercase().collect::<String>() + &i.title[f.len_utf8()..];
    }
    let set = |i: &mut Item, at: i64| {
        i.date = date_of(at.div_euclid(1440));
        i.time = At {
            day: 0,
            min: at.rem_euclid(1440),
        }
        .clock();
    };
    static EVERY: OnceLock<Regex> = OnceLock::new();
    let every = re(
        &EVERY,
        &format!(
            r"\b(?:tiap|setiap)\s+(?:hari\s+)?({DAYS}|hari|minggu|bulan|(?:tanggal|tgl)\s*(\d{{1,2}})|{PARTS})\b"
        ),
    )
    .captures(&low);
    let times = dates::times_in(what);
    let part = [
        ("pagi", 7 * 60),
        ("subuh", 5 * 60),
        ("siang", 12 * 60),
        ("sore", 16 * 60),
        ("petang", 17 * 60),
        ("malam", 19 * 60),
        ("malem", 19 * 60),
    ]
    .iter()
    .find(|(w, _)| low.split(|c: char| !c.is_alphabetic()).any(|x| x == *w))
    .map(|x| x.1);
    if times.len() > 1 {
        return None; // more than one: the model sorts it out
    }
    // whether an hour is said with its part of the day ("jam 7 malam", "19.00")
    let plain = |m: i64| m < 720 && part.is_none() && !low.contains('.') && !low.contains(':');
    if let Some(e) = every {
        let m = times.first().copied().or(part).unwrap_or(8 * 60);
        let word = e.get(1).map_or("", |w| w.as_str());
        let mut day = now.day;
        if let Some(d) = e.get(2).and_then(|d| d.as_str().parse::<u32>().ok()) {
            i.every = "bulan".into();
            let (mut y, mut mo, _) = crate::util::civil(now.day);
            while !dates::from_civil(y, mo, d).is_some_and(|x| x * 1440 + m > now.total()) {
                (y, mo) = if mo == 12 { (y + 1, 1) } else { (y, mo + 1) };
                if y > crate::util::civil(now.day).0 + 2 {
                    return None;
                }
            }
            day = dates::from_civil(y, mo, d)?;
        } else if word == "bulan" {
            i.every = "bulan".into();
            day += i64::from(m <= now.min);
        } else if DAYS.split('|').any(|d| d == word) && word != "minggu"
            || low.contains("hari minggu")
        {
            i.every = "minggu".into();
            day = *dates::days_in(&format!("hari {word}"), now.day).first()?;
        } else if word == "minggu" {
            i.every = "minggu".into();
            day += i64::from(m <= now.min);
        } else {
            i.every = "hari".into();
            day += i64::from(m <= now.min);
        }
        set(&mut i, day * 1440 + m);
        return Some(i);
    }
    if let Some((n, days)) = from_now(&low) {
        let at = now.total() + n;
        let at = match (days, times.first()) {
            // "2 hari lagi jam 9"
            (true, Some(m)) => at.div_euclid(1440) * 1440 + m,
            (true, None) => at.div_euclid(1440) * 1440 + part.unwrap_or(8 * 60),
            _ => at,
        };
        set(&mut i, at);
        return Some(i);
    }
    let days = dates::days_in(what, now.day);
    if days.len() > 1 {
        return None;
    }
    let at = match (days.first(), times.first()) {
        (Some(d), Some(m)) => {
            let at = d * 1440 + m;
            // "nanti jam 5", said at two in the afternoon
            if at <= now.total() && plain(*m) {
                at + 720
            } else {
                at
            }
        }
        (Some(d), None) => {
            let m = part.or((*d > now.day).then_some(8 * 60))?;
            d * 1440 + m
        }
        (None, Some(m)) => {
            let at = now.day * 1440 + m;
            if at > now.total() {
                at
            } else if plain(*m) && at + 720 > now.total() {
                at + 720
            } else {
                at + 1440
            }
        }
        // no word about when: asked back by the model
        (None, None) => return None,
    };
    if at <= now.total() {
        return None;
    }
    set(&mut i, at);
    Some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> At {
        // a Friday, ten past two in the afternoon
        At::read("2026-12-25 14:10").unwrap()
    }

    #[test]
    fn reminders_in_plain_words() {
        for (s, title, at, every) in [
            (
                "ingatkan besok jam 7 bayar listrik",
                "Bayar listrik",
                "2026-12-26 07:00",
                "",
            ),
            (
                "Ingetin aku 20 menit lagi angkat jemuran ya",
                "Angkat jemuran",
                "2026-12-25 14:30",
                "",
            ),
            (
                "tolong ingatkan saya untuk telepon Bu Ratna jam 4 sore",
                "Telepon Bu Ratna",
                "2026-12-25 16:00",
                "",
            ),
            (
                "ingatkan nanti jam 5 jemput Sinta di stasiun",
                "Jemput Sinta di stasiun",
                "2026-12-25 17:00",
                "",
            ),
            (
                "ingetin sejam lagi matiin kompor",
                "Matiin kompor",
                "2026-12-25 15:10",
                "",
            ),
            (
                "ingatkan setengah jam lagi minum obat",
                "Minum obat",
                "2026-12-25 14:40",
                "",
            ),
            (
                "ingatkan senin pagi kirim invoice ke JnJ",
                "Kirim invoice ke JnJ",
                "2026-12-28 07:00",
                "",
            ),
            (
                "ingatkan tgl 3 januari perpanjang domain",
                "Perpanjang domain",
                "2027-01-03 08:00",
                "",
            ),
            (
                "ingatkan 2 hari lagi jam 9 bimbingan",
                "Bimbingan",
                "2026-12-27 09:00",
                "",
            ),
            (
                "ingatkan jam 1 siang makan",
                "Makan",
                "2026-12-26 13:00",
                "",
            ),
            (
                "ingatkan jam 8 nonton bola",
                "Nonton bola",
                "2026-12-25 20:00",
                "",
            ),
            (
                "ingatkan tiap hari jam 9 malam minum vitamin",
                "Minum vitamin",
                "2026-12-25 21:00",
                "hari",
            ),
            (
                "ingatkan setiap senin jam 8 rapat tim",
                "Rapat tim",
                "2026-12-28 08:00",
                "minggu",
            ),
            (
                "ingatkan tiap tanggal 1 bayar kos",
                "Bayar kos",
                "2027-01-01 08:00",
                "bulan",
            ),
            (
                "asisten, bangunkan aku besok jam 5 pagi",
                "Bangun",
                "2026-12-26 05:00",
                "",
            ),
        ] {
            let Some(Order::Remind(i)) = read(s, now()) else {
                panic!("{s}: {:?}", read(s, now()));
            };
            assert_eq!(
                (
                    i.title.as_str(),
                    format!("{} {}", i.date, i.time).as_str(),
                    i.every.as_str()
                ),
                (title, at, every),
                "{s}"
            );
        }
        // no time, two times, a question: not without the model
        for s in [
            "ingatkan bayar listrik",
            "ingatkan jam 7 dan jam 9 minum obat",
            "ingatkan apa ya besok?",
        ] {
            assert!(!matches!(read(s, now()), Some(Order::Remind(_))), "{s}");
        }
    }

    #[test]
    fn remembering_and_asking() {
        let r = |s: &str| read(s, now());
        assert_eq!(
            r("ingat ya aku ga suka kopi yang asam"),
            Some(Order::Remember("Aku ga suka kopi yang asam".into()))
        );
        assert_eq!(
            r("Inget: ulang tahun Sinta 14 Februari."),
            Some(Order::Remember("Ulang tahun Sinta 14 Februari".into()))
        );
        assert_eq!(r("ingat ga kemarin aku bilang apa?"), None);
        assert_eq!(r("mode rahasia"), Some(Order::Secret(None)));
        assert_eq!(r("mode rahasia mati"), Some(Order::Secret(Some(false))));
        assert_eq!(r("/online gemma"), Some(Order::Online("gemma".into())));
        assert_eq!(r("stop"), Some(Order::Stop));
        assert_eq!(r("halo"), None);
        assert_eq!(r("apa itu mode rahasia di browser"), None);
        assert!(matches!(
            r("catat ya, tgl 29 jam 4 sore ketemu notaris di Dago"),
            Some(Order::Note(_))
        ));
        assert!(matches!(r("ingatkan bayar listrik"), Some(Order::Note(_))));
        let d = now().day;
        assert_eq!(
            r("besok ada apa aja?"),
            Some(Order::List(
                None,
                Some((d + 1, d + 1)),
                "Catatan besok (Sabtu, 26 Desember 2026)".into()
            ))
        );
        assert_eq!(
            r("jadwal minggu ini"),
            Some(Order::List(
                Some(Kind::Plan),
                Some((d, d + 2)),
                "Jadwal minggu ini".into()
            ))
        );
        assert_eq!(
            r("jadwalku apa aja"),
            Some(Order::List(Some(Kind::Plan), None, "Jadwal".into()))
        );
        assert_eq!(
            r("wishlist"),
            Some(Order::List(
                Some(Kind::Place),
                None,
                "Tempat yang ingin dikunjungi".into()
            ))
        );
        assert_eq!(
            r("lomba apa saja"),
            Some(Order::List(
                Some(Kind::Chance),
                None,
                "Lomba dan peluang".into()
            ))
        );
        assert_eq!(r("jadwal kereta ke bandung besok"), None);
        assert_eq!(word_for_note("Hapus."), Some("hapus"));
        assert_eq!(word_for_note("hapus yang kedua"), None);
    }

    #[test]
    fn what_is_done() {
        let now = At::read("2026-12-25 09:10").unwrap();
        for (s, want) in [
            ("tugas mockup udah selesai", Some("mockup")),
            ("listrik sudah dibayar ya", Some("listrik")),
            ("udah kirim invoice bu Ratna", Some("invoice bu ratna")),
            ("rapatnya udah selesai?", None),
            ("mockup selesai kapan", None),
        ] {
            let got = match read(s, now) {
                Some(Order::Done(d)) => Some(d),
                _ => None,
            };
            assert_eq!(got.as_deref(), want, "{s}");
        }
    }

    #[test]
    fn what_to_study() {
        let now = At::now();
        for (t, want) in [
            ("/belajar Dasar Fotografi", "Dasar Fotografi"),
            ("/belajar", ""),
            (
                "tolong pelajari tentang pajak UMKM dari AI online",
                "pajak UMKM",
            ),
            ("belajar Rust dari AI online", "Rust"),
        ] {
            assert_eq!(read(t, now), Some(Order::Study(want.into())), "{t}");
        }
        for t in ["pelajari dokumen ini", "belajar jam 7 besok"] {
            assert!(!matches!(read(t, now), Some(Order::Study(_))), "{t}");
        }
    }

    #[test]
    fn what_changes() {
        let now = At::read("2026-12-25 09:10").unwrap();
        let say = |s: &str| match read(s, now) {
            Some(Order::Done(a)) => format!("selesai {a}"),
            Some(Order::Cancel(a)) => format!("batal {a}"),
            Some(Order::Move(a, b)) => format!("{a} > {b}"),
            Some(_) => "lain".into(),
            None => "-".into(),
        };
        for (s, want) in [
            ("tandai tugas mockup selesai dong", "selesai mockup"),
            (
                "batalin rapat senin sama pak andi",
                "batal rapat senin sama pak andi",
            ),
            ("rapat pak andi gak jadi ya", "batal rapat pak andi"),
            (
                "rapat sama Pak Andi pindah ke hari rabu jam 1 siang",
                "rapat sama pak andi > hari rabu jam 1 siang",
            ),
            ("rapat senin diundur jadi selasa", "rapat senin > selasa"),
            (
                "Pindahin rapat pak andi ke jam 3 sore.",
                "rapat pak andi > jam 3 sore",
            ),
            ("rapatnya batal nggak?", "-"),
            ("kenapa rapatnya pindah ke rabu?", "-"),
            ("mode rahasia", "lain"),
        ] {
            assert_eq!(say(s), want, "{s}");
        }
    }
}
