//! Reading a chat: what a few new messages say that is worth remembering. The model finds what is meant; the calendar,
//! the clock and what was really written are checked here.
use serde_json::{json, Value};

use super::dates::{self, At};
use super::lists::{Item, Kind};
use crate::util::date_of;

const RULES: &str = include_str!("catat.txt");
const WORK: &str = include_str!("catat-kerja.txt");
pub const FORM: &str = include_str!("catat-skema.json");

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// ms since 1970
    pub at: i64,
    /// "Saya" for the person themself
    pub who: String,
    pub text: String,
    pub event: String,
}

#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub owner: String,
    pub chat: String,
    /// "pasangan", "kerja" or nothing
    pub kind: String,
    pub client: String,
    pub now: i64,
    pub known: Vec<Item>,
    pub before: Vec<Line>,
    pub new: Vec<Line>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    New,
    Change,
    Cancel,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub what: What,
    /// of the item that changes
    pub id: String,
    pub item: Item,
    /// which of the new messages say it
    pub lines: Vec<usize>,
}

/// Is there anything in it at all? Most of a chat is "wkwk" and "ok", and the model need not be woken for that.
pub fn worth(new: &[Line], kind: &str) -> bool {
    let words = [
        "besok",
        "lusa",
        "senin",
        "selasa",
        "rabu",
        "kamis",
        "jumat",
        "sabtu",
        "minggu",
        "jam ",
        "pukul",
        "tgl",
        "tanggal",
        "meeting",
        "rapat",
        "meet",
        "zoom",
        "acara",
        "undang",
        "jadwal",
        "janji",
        "jadi ",
        "ketemu",
        "kumpul",
        "nonton",
        "konser",
        "lomba",
        "kompetisi",
        "daftar",
        "deadline",
        "tenggat",
        "batas",
        "beasiswa",
        "hibah",
        "lowongan",
        "loker",
        "submit",
        "tolong",
        "minta",
        "mohon",
        "kirim",
        "bisa ",
        "boleh",
        "bayar",
        "transfer",
        "invoice",
        "revisi",
        "kerjain",
        "kerjakan",
        "selesai",
        "bikin",
        "buatkan",
        "cek ",
        "siapin",
        "siapkan",
        "ingat",
        "jangan lupa",
        "batal",
        "cancel",
        "undur",
        "geser",
        "pindah",
        "ganti",
        "resto",
        "cafe",
        "kafe",
        "kuliner",
        "makan di",
        "liburan",
        "wisata",
        "hotel",
        "tiket",
        "pantai",
        "gunung",
        "tempat",
        "kesini",
        "ke sini",
        "kesana",
        "mampir",
        "http",
        "www.",
        "tomorrow",
        "schedule",
        "event",
        "ntar",
        "nanti",
        "malam",
        "malem",
        "sore",
        "pagi",
        "siang",
        "bulan",
    ];
    new.iter().any(|l| {
        let t = l.text.to_lowercase();
        // the partner's photos and videos are looked at, and any text with a number or a word like these
        kind == "pasangan" && (t.starts_with("[foto") || t.starts_with("[video"))
            || t.chars().count() >= 8
                && (t.chars().any(|c| c.is_ascii_digit()) || words.iter().any(|w| t.contains(w)))
    })
}

fn told(l: &Line, n: Option<usize>) -> String {
    let at = At::ms(l.at);
    let text: String = l.text.chars().take(1500).collect();
    format!(
        "{}[{} {}] {}: {}\n",
        n.map(|n| format!("{n}. ")).unwrap_or_default(),
        dates::short(at.day),
        at.clock(),
        l.who,
        text.replace('\n', " / ")
    )
}

/// what the model is told, and the messages
pub fn ask(b: &Batch) -> Value {
    let work = b.kind == "kerja";
    let client = if b.client.is_empty() {
        &b.chat
    } else {
        &b.client
    };
    let rules = RULES
        .replace("{nama}", &b.owner)
        .replace(
            "{kerja}",
            if work {
                WORK
            } else {
                "- \"ringkas\" selalu \"\".\n"
            },
        )
        .replace("{klien}", client);
    let now = At::ms(b.now);
    let mut u = format!(
        "SEKARANG: {}, {}\n\nKALENDER:\n{}\nCHAT: \"{}\"{}\n\nSUDAH DICATAT:\n",
        dates::long(now.day),
        now.clock(),
        dates::calendar(now.day),
        b.chat,
        match b.kind.as_str() {
            "pasangan" => format!(" (pasangan {})", b.owner),
            "kerja" => format!(" (kerja, {client})"),
            _ => String::new(),
        }
    );
    if b.known.is_empty() {
        u.push_str("(belum ada)\n");
    }
    for k in &b.known {
        u.push_str(&format!("- id {}: {}\n", k.id, k.line()));
    }
    if !b.before.is_empty() {
        u.push_str("\nPESAN SEBELUMNYA:\n");
        for l in &b.before {
            u.push_str(&told(l, None));
        }
    }
    u.push_str("\nPESAN BARU:\n");
    for (i, l) in b.new.iter().enumerate() {
        u.push_str(&told(l, Some(i + 1)));
    }
    json!([{"role": "system", "content": rules.trim_end()}, {"role": "user", "content": u}])
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(str::to_string)
        .collect()
}

/// how much of the shorter one is in the other, 0 to 1
pub fn alike(a: &str, b: &str) -> f64 {
    let (a, b) = (words(a), words(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let n = a
        .iter()
        .filter(|w| {
            b.iter()
                .any(|x| x == *w || x.len() > 4 && w.len() > 4 && x[..].starts_with(&w[..]))
        })
        .count();
    n as f64 / a.len().min(b.len()) as f64
}

/// the model's answer, checked against what was written
pub fn answer(b: &Batch, v: &Value) -> (Vec<Found>, String) {
    let today = At::ms(b.now).day;
    let mut out: Vec<Found> = vec![];
    for c in v["catatan"].as_array().into_iter().flatten() {
        let s = |k: &str| {
            let t = c[k].as_str().unwrap_or("").trim();
            // some write a word where nothing should stand
            if [
                "-",
                "null",
                "none",
                "tidak ada",
                "tidak disebut",
                "n/a",
                "\"\"",
            ]
            .contains(&t.to_lowercase().as_str())
            {
                String::new()
            } else {
                t.chars().take(400).collect()
            }
        };
        let Some(kind) = Kind::read(&s("jenis")) else {
            continue;
        };
        let mut lines: Vec<usize> = c["pesan"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_u64())
            .map(|n| n as usize)
            .filter(|n| (1..=b.new.len()).contains(n))
            .map(|n| n - 1)
            .collect();
        lines.dedup();
        if lines.is_empty() {
            lines = (0..b.new.len()).collect();
        }
        let said: String = lines
            .iter()
            .map(|i| b.new[*i].text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let written = At::ms(b.new[lines[0]].at).day;
        let id = s("id");
        let old = b.known.iter().find(|k| k.id == id);
        let what = match (s("aksi").as_str(), old) {
            ("ubah", Some(_)) => What::Change,
            ("batal", Some(_)) => What::Cancel,
            // cancelled, but never noted: nothing to do
            ("batal", None) => continue,
            _ => What::New,
        };
        let date = |k: &str| {
            let t = s(k);
            dates::day_of(t.get(..10).unwrap_or("")).map(date_of)
        };
        let time = |k: &str| dates::minutes(&s(k)).map(|m| format!("{:02}:{:02}", m / 60, m % 60));
        let mut item = Item {
            kind,
            title: s("judul"),
            date: date("tanggal").unwrap_or_default(),
            time: time("jam").unwrap_or_default(),
            until_date: date("sampai_tanggal").unwrap_or_default(),
            until_time: time("sampai_jam").unwrap_or_default(),
            due: date("batas").unwrap_or_default(),
            place: s("lokasi"),
            who: s("siapa"),
            link: s("tautan"),
            note: s("keterangan"),
            ..Item::default()
        };
        if item.title.is_empty() && what == What::New {
            continue;
        }
        // one day in plain words: that is the day, whatever the model counted
        let named = dates::days_in(&said, written);
        if let [d] = named[..] {
            let d = date_of(d);
            let due = matches!(kind, Kind::Chance | Kind::Task)
                && (!item.due.is_empty() || item.date.is_empty());
            let field = if due { &mut item.due } else { &mut item.date };
            if (kind == Kind::Plan || !field.is_empty()) && *field != d {
                *field = d;
            }
        } else if named.is_empty() {
            // no day was named anywhere: then none was meant, unless an earlier message says it
            let before: String = b
                .before
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if kind == Kind::Place
                && !before.is_empty()
                && dates::days_in(&before, written).is_empty()
                || kind == Kind::Place && before.is_empty()
            {
                item.date.clear();
            }
        }
        if let [m] = dates::times_in(&said)[..] {
            let m = format!("{:02}:{:02}", m / 60, m % 60);
            // "jam 7" alone is as often in the evening: the model decides, the minutes are kept
            let plain = !item.time.is_empty() && item.time[3..] == m[3..] && {
                let h = |t: &str| t[..2].parse::<i64>().unwrap_or(0);
                h(&item.time) % 12 == h(&m) % 12
            };
            if kind == Kind::Plan && !plain {
                item.time = m;
            }
        }
        // a link that nobody sent
        if !item.link.is_empty() && !said.contains(item.link.trim_end_matches('/')) {
            item.link = link_in(&said).unwrap_or_default();
        } else if item.link.is_empty() && kind != Kind::Task {
            item.link = link_in(&said).unwrap_or_default();
        }
        if item.until_date == item.date {
            item.until_date.clear();
        }
        let past = |d: &str| dates::day_of(d).is_some_and(|d| d < today);
        if what == What::New
            && kind == Kind::Plan
            && (item.date.is_empty()
                || past(&item.date) && (item.until_date.is_empty() || past(&item.until_date)))
        {
            // a plan without a day is a wish, or a thing to do; one that is over is nothing
            if past(&item.date) || item.place.is_empty() {
                continue;
            }
            item.kind = Kind::Place;
        }
        if what == What::New && kind == Kind::Chance && past(&item.due) {
            continue;
        }
        // twice in one answer
        if out.iter().any(|f| {
            f.what == What::New
                && what == What::New
                && f.item.kind == item.kind
                && f.item.date == item.date
                && alike(&f.item.title, &item.title) > 0.6
        }) {
            continue;
        }
        out.push(Found {
            what,
            id,
            item,
            lines,
        });
    }
    (
        out,
        v["ringkas"]
            .as_str()
            .unwrap_or("")
            .trim()
            .chars()
            .take(500)
            .collect(),
    )
}

pub fn link_in(s: &str) -> Option<String> {
    s.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '(' | ')'))
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))
        .map(|w| w.trim_end_matches(['.', ',', ';', '!']).to_string())
}
