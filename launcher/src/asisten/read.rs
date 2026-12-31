//! Reading a chat: what a few new messages say that is worth remembering. The model finds what is meant; the calendar,
//! the clock and what was really written are checked here.
use std::sync::OnceLock;

use regex_lite::Regex;
use serde_json::{json, Value};

use super::dates::{self, At};
use super::lists::{Item, Kind};
use crate::util::date_of;

const RULES: &str = include_str!("catat.txt");
const WORK: &str = include_str!("catat-kerja.txt");
const GROUP: &str = "- Ini grup. Catat hanya yang ditujukan kepada {nama}, yaitu pesan yang menyebutnya dengan @. Permintaan, undangan, dan info untuk orang lain atau untuk semua anggota tidak dicatat.\n";
const ORDER: &str = "- Ini bukan chat, melainkan perintah langsung dari {nama} untuk mencatat. Semua yang ia sebut dicatat: acara dan janji sebagai \"jadwal\", hal yang harus dikerjakan sebagai \"tugas\", tempat sebagai \"tempat\".\n";
pub const FORM: &str = include_str!("catat-skema.json");

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// ms since 1970
    pub at: i64,
    /// "Saya" for the person themself
    pub who: String,
    pub text: String,
    pub event: String,
    /// a picture, voice message, video or document that was not opened yet
    pub file: Option<super::talk::File>,
    /// it names the person ("@Dedy")
    pub me: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub owner: String,
    pub chat: String,
    /// "pasangan", "kerja" or nothing
    pub kind: String,
    pub client: String,
    /// more than two people: only what names the person is noted
    pub group: bool,
    /// not a chat: the person told the assistant to write this down
    pub order: bool,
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

/// A code to sign in or to pay with: nobody's business, and nothing to note. Such a message is not read at all.
pub fn a_code(text: &str) -> bool {
    let t = text.to_lowercase();
    let word = |w: &str| t.split(|c: char| !c.is_alphanumeric()).any(|x| x == w);
    t.chars().filter(|c| c.is_ascii_digit()).count() >= 4
        && (word("otp")
            || [
                "kode verifikasi",
                "kode rahasia",
                "kode keamanan",
                "kode masuk",
                "kode login",
                "verification code",
                "security code",
                "jangan berikan kode",
                "jangan bagikan kode",
                "don't share this code",
                "do not share this code",
            ]
            .iter()
            .any(|w| t.contains(w)))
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
        "jatuh tempo",
        "tagihan",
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
    new.iter().filter(|l| !a_code(&l.text)).any(|l| {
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
        .replace(
            "{grup}",
            if b.order {
                ORDER
            } else if b.group {
                GROUP
            } else {
                ""
            },
        )
        .replace("{nama}", &b.owner)
        .replace(
            "{kerja}",
            if work {
                WORK
            } else {
                "- \"ringkas\" selalu \"\".\n"
            },
        );
    // (who the client is stands with the messages, not in the rules: those are the same for every chat, and so are read once)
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

/// the words of a person for something that is noted, without those that only say when it is
pub fn without_days(s: &str) -> String {
    const WHEN: &[&str] = &[
        "senin", "selasa", "rabu", "kamis", "jumat", "jum'at", "sabtu", "minggu", "hari", "besok",
        "lusa", "nanti", "depan", "ini", "tanggal", "tgl", "jam", "pukul", "pagi", "siang", "sore",
        "malam", "yang", "sama", "dengan", "dari", "untuk", "buat", "soal", "jadwal", "tugas",
        "acara", "nya",
    ];
    s.split_whitespace()
        .filter(|w| {
            let w = w
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            !WHEN.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit())
        })
        .collect::<Vec<_>>()
        .join(" ")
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

/// the new messages that a quotation comes from
fn lines_of(new: &[Line], quote: &str) -> Vec<usize> {
    let q = words(quote);
    let hits: Vec<usize> = new
        .iter()
        .map(|l| {
            let w = words(&l.text);
            q.iter().filter(|x| w.contains(x)).count()
        })
        .collect();
    let best = hits.iter().copied().max().unwrap_or(0);
    if best == 0 {
        return vec![];
    }
    (0..new.len())
        .filter(|i| hits[*i] == best || hits[*i] >= 2)
        .collect()
}

/// "2026-12-29 10:00" too: the last time in it
fn clock_of(s: &str) -> String {
    s.split_whitespace()
        .rev()
        .find_map(dates::minutes)
        .map_or(String::new(), |m| At { day: 0, min: m }.clock())
}

/// does it say when at all: a day, a week, a month?
fn says_when(s: &str, written: i64) -> bool {
    let t = s.to_lowercase();
    !dates::days_in(s, written).is_empty()
        || [
            "minggu depan",
            "minggu ini",
            "pekan",
            "weekend",
            "bulan",
            "tahun",
            "tanggal",
            "tgl",
            "sat ",
            "sun ",
            "mon ",
            "tue ",
            "wed ",
            "thu ",
            "fri ",
            "hari lagi",
            "minggu lagi",
            "besok",
            "nanti",
            "ntar",
            "sekarang",
            "bentar",
            "malam",
            "malem",
            "sore",
            "siang",
            "pagi",
            "subuh",
            "magrib",
            "maghrib",
            "isya",
            "natal",
            "lebaran",
            "week",
            "today",
            "tomorrow",
            "tonight",
            "jan",
            "feb",
            "mar",
            "apr",
            "mei",
            "jun",
            "jul",
            "agu",
            "sep",
            "okt",
            "nov",
            "des",
        ]
        .iter()
        .any(|w| t.contains(w))
}

/// "kontraknya saya kirim": the one who writes this does it, and asks for nothing
fn promised(s: &str) -> bool {
    static YES: OnceLock<Regex> = OnceLock::new();
    static ASKS: OnceLock<Regex> = OnceLock::new();
    let t = s.to_lowercase();
    YES.get_or_init(|| {
        Regex::new(r"\b(?:saya|aku|gue|gua|gw|kami|kita)\s+(?:akan\s+|bakal\s+|yang\s+|yg\s+)?(?:kirim|kirimkan|kirimin|siapkan|siapin|buat|buatkan|bikin|urus|cek|kabari|transfer|bayar|atur|proses|share|submit|handle|kerjakan|kerjain)\b").unwrap()
    })
    .is_match(&t)
        && !ASKS
            .get_or_init(|| {
                Regex::new(r"\b(?:tolong|mohon|minta|jangan lupa|bisa|boleh|harus|ditunggu|deadline|paling lambat|please|pls)\b").unwrap()
            })
            .is_match(&t)
}

/// Is it called by a name, "Ikkudo Ichi", and not just a word such as "ngopi"? Then it is written with a capital somewhere
/// inside a sentence.
fn a_name(title: &str, said: &str) -> bool {
    let mut last = '.';
    said.split_whitespace().any(|w| {
        let begins = matches!(last, '.' | '!' | '?' | '\n' | ':');
        last = w.chars().next_back().unwrap_or(' ');
        let bare = w.trim_matches(|c: char| !c.is_alphanumeric());
        !begins
            && bare.chars().count() > 2
            && bare.chars().next().is_some_and(char::is_uppercase)
            && words(title).contains(&bare.to_lowercase())
    })
}

/// Is a place only called what it is, "Wishlist tempat"?
fn no_name(title: &str) -> bool {
    const ANY: &[&str] = &[
        "wishlist",
        "tempat",
        "lokasi",
        "kunjungan",
        "kunjungi",
        "dikunjungi",
        "destinasi",
        "wisata",
        "date",
        "kencan",
        "jalan",
        "makan",
        "ngopi",
        "ke",
        "yang",
        "ingin",
        "mau",
        "baru",
        "untuk",
        "buat",
        "list",
        "daftar",
    ];
    words(title).iter().all(|w| ANY.contains(&w.as_str()))
}

/// The other one tells what they do themself, "aku pulang dulu ya", "otw kos": nothing that the person has to go to.
fn about_self(s: &str) -> bool {
    static SELF: OnceLock<Regex> = OnceLock::new();
    static BOTH: OnceLock<Regex> = OnceLock::new();
    let t = s.to_lowercase();
    SELF.get_or_init(|| {
        Regex::new(r"\b(?:aku|ak|saya|sy|gue|gua|gw)\s+(?:\S+\s+){0,2}?(?:pulang|balik|berangkat|jalan|jalan2|jalan-jalan|pergi|otw|sampai|sampe|nyampe|tidur|mandi|istirahat|ke)\b|^\W*(?:otw|on the way|pulang|udah sampai|udah sampe|sudah sampai)\b").unwrap()
    })
    .is_match(&t)
        && !BOTH
            .get_or_init(|| {
                Regex::new(r"\b(?:kita|kamu|km|kmu|lo|lu|yuk|yuks|yok|ayo|bareng|ikut|temenin|temani|jemput|anter|antar|anterin|antarkan|sama-sama|bertemu|ketemu|ketemuan|tolong|minta|mas|pak|bu|kak|bang|ko)\b").unwrap()
            })
            .is_match(&t)
}

/// "aduh gabisa bro": an invitation that was turned down
fn declined(s: &str) -> bool {
    static NO: OnceLock<Regex> = OnceLock::new();
    NO.get_or_init(|| {
        Regex::new(r"\b(?:ga|gak|gk|ngga|nggak|enggak|tidak|tdk|blm|belum)\s*(?:bisa|bs|ikut|dulu|sempat|sempet)\b|\b(?:gabisa|gbisa|gabs|gakbisa|skip dulu|lain kali|lain waktu|next time|can'?t)\b").unwrap()
    })
    .is_match(&s.to_lowercase())
}

/// "ngopi yuk, bisanya kapan?": it asks, and nothing is agreed yet
fn only_asks(s: &str) -> bool {
    static ASKS: OnceLock<Regex> = OnceLock::new();
    ASKS.get_or_init(|| {
        Regex::new(r"\b(?:yuk|yuks|yok|kapan|mau (?:ga|gak|nggak|ngga|tidak)|bisa (?:ga|gak|nggak|ngga|tidak))\b|\?\s*$").unwrap()
    })
    .is_match(&s.to_lowercase())
}

/// "Pulang", "Jalan-jalan": by itself that tells nobody what to do
fn says_little(title: &str) -> bool {
    const ANY: &[&str] = &[
        "pulang",
        "jalan",
        "jalan2",
        "pergi",
        "keluar",
        "main",
        "ketemu",
        "bertemu",
        "kumpul",
        "istirahat",
        "tidur",
        "perjalanan",
        "acara",
        "kegiatan",
        "rencana",
        "agenda",
        "lagi",
        "mau",
    ];
    words(title).iter().all(|w| ANY.contains(&w.as_str()))
}

/// a time that was said in words only
fn part_of_day(s: &str) -> bool {
    let l = words(s);
    [
        "pagi", "siang", "sore", "malam", "malem", "magrib", "maghrib", "isya", "subuh", "dzuhur",
        "zuhur", "ashar", "asar", "tengah", "noon", "morning", "evening", "tonight", "sepulang",
        "nanti", "ntar", "sekarang",
    ]
    .iter()
    .any(|w| l.iter().any(|x| x == w))
}

/// Does somebody say that they are late?
fn runs_late(s: &str) -> bool {
    let l = words(s);
    l.iter().enumerate().any(|(i, w)| {
        ["telat", "terlambat", "ngaret", "kesiangan", "delay"].contains(&w.as_str())
            && !(i > 0 && ["jangan", "jgn", "gak", "ga", "tidak"].contains(&l[i - 1].as_str()))
    })
}

/// called off, in the words of a chat
fn called_off(s: &str) -> bool {
    let t = s.to_lowercase();
    [
        "batal",
        "gajadi",
        "ga jadi",
        "gak jadi",
        "nggak jadi",
        "ngga jadi",
        "tidak jadi",
        "tdk jadi",
        "gk jadi",
        "cancel",
        "ditiadakan",
    ]
    .iter()
    .any(|w| t.contains(w))
}

/// The day and the time that were said, if it was just one, whatever a model made of them.
pub fn by_the_words(i: &mut Item, said: &str, written: i64) {
    if let [d] = dates::days_in(said, written)[..] {
        let d = date_of(d);
        match i.kind {
            Kind::Plan => i.date = d,
            Kind::Task => i.due = d,
            Kind::Chance if !i.due.is_empty() => i.due = d,
            Kind::Chance if !i.date.is_empty() => i.date = d,
            _ => {}
        }
    }
    if let ([m], Kind::Plan) = (&dates::times_in(said)[..], i.kind) {
        if !same_clock(&i.time, *m, said) {
            i.time = At { day: 0, min: *m }.clock();
        }
    }
}

/// "jam 7" alone is as often in the evening: then the model decides, and only the minutes are certain
fn same_clock(t: &str, m: i64, said: &str) -> bool {
    let sure = m >= 720 || {
        let l = said.to_lowercase();
        l.contains("pagi") || l.contains("subuh")
    };
    dates::minutes(t).is_some_and(|t| t == m || !sure && t % 720 == m % 720)
}

/// the model's answer, checked against what was written
pub fn answer(b: &Batch, v: &Value) -> (Vec<Found>, String) {
    let today = At::ms(b.now).day;
    let before: String = b
        .before
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let all_new: String = b
        .new
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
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
                "tidak disebutkan",
                "n/a",
                "\"\"",
                "kosong",
                "tidak spesifik",
                "tidak jelas",
                "tidak tertulis",
                "tidak diketahui",
                "tidak ditentukan",
                "belum ada",
                "belum jelas",
                "belum ditentukan",
                "belum disebut",
                "belum disebutkan",
                "belum diketahui",
                "unknown",
                "tba",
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
        let mut lines = lines_of(&b.new, &s("kutipan"));
        if lines.is_empty() {
            lines = lines_of(&b.new, &s("judul"));
        }
        if lines.is_empty() {
            // neither its quotation nor its name stands in any message: made up
            if !b.order && s("aksi") != "ubah" && s("aksi") != "batal" {
                continue;
            }
            lines = (0..b.new.len()).collect();
        }
        let said: String = lines
            .iter()
            .map(|i| b.new[*i].text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let written = At::ms(b.new[lines[0]].at).day;
        // in a group only what names the person, what the same one adds to it, and what the person answers to it
        let for_me = |i: &usize| {
            let l = &b.new[*i];
            let named = |n: &Line| {
                n.me && (n.who == l.who || l.who == "Saya") && (n.at - l.at).abs() < 600_000
            };
            l.me || b.new.iter().any(named) || l.who == "Saya" && b.before.iter().any(|n| n.me)
        };
        let not_mine = b.group && !b.order && !lines.iter().any(for_me);
        let theirs = !b.order && lines.iter().all(|i| b.new[*i].who != "Saya");
        // somebody else was asked by name, in a group
        let asked = said.to_lowercase();
        let whom = s("siapa").to_lowercase();
        if b.group
            && kind == Kind::Task
            && !whom.is_empty()
            && whom != b.owner.to_lowercase()
            && lines.iter().all(|i| b.new[*i].who.to_lowercase() != whom)
            && asked.contains(&whom)
            && !asked.contains(&b.owner.to_lowercase())
        {
            continue;
        }
        // what the other one is going to do is nothing for the person to do
        if kind == Kind::Task
            && !b.order
            && lines.iter().all(|i| b.new[*i].who != "Saya")
            && promised(&said)
        {
            continue;
        }
        let id = s("id");
        // one that was noted from this chat; if there is just one, it is meant even without its id
        let old = b
            .known
            .iter()
            .find(|k| k.id == id)
            .or_else(|| (s("aksi") != "baru" && b.known.len() == 1).then(|| &b.known[0]));
        let mut what = match (s("aksi").as_str(), old) {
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
        let mut item = Item {
            kind,
            title: s("judul"),
            date: date("tanggal").unwrap_or_default(),
            time: clock_of(&s("jam")),
            until_date: date("sampai_tanggal").unwrap_or_default(),
            until_time: clock_of(&s("sampai_jam")),
            due: date("batas").unwrap_or_default(),
            place: s("lokasi"),
            who: s("siapa"),
            link: s("tautan"),
            note: s("keterangan"),
            ..Item::default()
        };
        if what == What::Change && called_off(&said) {
            let moved = old.is_some_and(|o| !item.date.is_empty() && o.date != item.date);
            if !moved {
                what = What::Cancel;
            }
        }
        if what == What::New && (item.title.is_empty() || not_mine) {
            continue;
        }
        if what == What::New
            && theirs
            && matches!(kind, Kind::Plan | Kind::Task)
            && about_self(&said)
        {
            continue;
        }
        // a task has a day by which it is done, not one on which it is
        if kind == Kind::Task {
            if item.due.is_empty() {
                item.due = std::mem::take(&mut item.date);
            }
            item.date.clear();
            item.time.clear();
            item.until_date.clear();
            item.until_time.clear();
        }
        // one day in plain words: that is the day, whatever the model counted
        let named = dates::days_in(&said, written);
        let named = if named.is_empty() && lines.len() < b.new.len() {
            dates::days_in(&all_new, written)
        } else {
            named
        };
        if let [d] = named[..] {
            let d = date_of(d);
            let field = match kind {
                Kind::Plan => Some(&mut item.date),
                Kind::Task => Some(&mut item.due),
                Kind::Chance if !item.due.is_empty() => Some(&mut item.due),
                Kind::Chance if !item.date.is_empty() => Some(&mut item.date),
                _ => None,
            };
            if let Some(f) = field {
                *f = d;
            }
        } else if named.is_empty() && !says_when(&all_new, written) && !says_when(&before, written)
        {
            // nobody named a day: then it was made up
            item.date.clear();
            item.due.clear();
            item.until_date.clear();
        }
        // the clock in front of a message is not the time of what it is about
        let named = dates::times_in(&said);
        let named = if named.is_empty() {
            dates::times_in(&all_new)
        } else {
            named
        };
        if let [m] = named[..] {
            if kind == Kind::Plan && !same_clock(&item.time, m, &said) {
                item.time = At { day: 0, min: m }.clock();
            }
        } else if named.is_empty()
            && (b.new.iter().any(|l| At::ms(l.at).clock() == item.time)
                // nobody named a time either: "00:00 sampai 23:59" is no time
                || !b.order && !part_of_day(&all_new) && !part_of_day(&before) && dates::times_in(&before).is_empty())
        {
            item.time.clear();
        }
        // "I am ten minutes late" is no appointment, and does not move one
        if kind == Kind::Plan && what != What::Cancel && named.is_empty() && runs_late(&said) {
            let elsewhere = old.is_some_and(|o| !item.date.is_empty() && o.date != item.date);
            if what == What::New || !elsewhere {
                continue;
            }
        }
        if kind != Kind::Plan {
            item.time.clear();
            item.until_time.clear();
        }
        if item.time.is_empty() || item.until_time <= item.time {
            item.until_time.clear();
        }
        if item.until_date <= item.date {
            item.until_date.clear();
        }
        if kind == Kind::Plan {
            item.due.clear();
        }
        let last = *lines.iter().max().unwrap_or(&0);
        let replies: Vec<&Line> = b.new[last..].iter().filter(|l| l.who == "Saya").collect();
        // turned down, or only asked and not answered: nothing is agreed
        if what == What::New
            && kind == Kind::Plan
            && theirs
            && (!replies.is_empty() && replies.iter().all(|l| declined(&l.text))
                || replies.is_empty() && dates::times_in(&said).is_empty() && only_asks(&said))
        {
            continue;
        }
        let spoke = b.new.iter().any(|l| l.who == "Saya");
        if what == What::New
            && kind == Kind::Plan
            && theirs
            && !spoke
            && item.time.is_empty()
            && item.place.is_empty()
            && says_little(&item.title)
        {
            continue;
        }
        if kind == Kind::Chance && item.date == item.due {
            item.date.clear();
        }
        // a link that nobody sent
        if !item.link.is_empty() && !said.contains(item.link.trim_end_matches('/'))
            || item.link.is_empty() && kind != Kind::Task
        {
            item.link = link_in(&said).unwrap_or_default();
        }
        // a place has a name
        if kind == Kind::Place && what == What::New {
            item.date.clear();
            if item.place.is_empty() && item.link.is_empty() && !a_name(&item.title, &said) {
                continue;
            }
            // "Wishlist tempat" says nothing where the place itself is known
            if !item.place.is_empty() && no_name(&item.title) {
                let name = item.place.split(',').next().unwrap_or("").trim();
                item.title = name.to_string();
            }
        }
        let past = |d: &str| dates::day_of(d).is_some_and(|d| d < today);
        if what == What::New
            && kind == Kind::Plan
            && (item.date.is_empty()
                || past(&item.date) && (item.until_date.is_empty() || past(&item.until_date)))
        {
            continue;
        }
        if what == What::New && matches!(kind, Kind::Chance) && past(&item.due) {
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
            id: old.map_or(id, |o| o.id.clone()),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn line(who: &str, text: &str) -> Line {
        Line {
            at: (dates::day_of("2026-12-25").unwrap() * 1440 + 9 * 60) * 60_000,
            who: who.into(),
            text: text.into(),
            ..Line::default()
        }
    }

    #[test]
    fn codes_are_left_alone() {
        assert!(a_code(
            "Kode OTP Anda 482913, berlaku 5 menit. JANGAN BERIKAN kode ini"
        ));
        assert!(a_code("<#> 1234 is your verification code"));
        assert!(!a_code("kode booking 7XK2PQ, Senin 28 Des 2026") && !a_code("otp itu apa sih"));
        assert!(!worth(
            &[line("Bank", "Kode OTP Anda 482913, besok jam 10")],
            ""
        ));
    }

    #[test]
    fn the_words_count_more_than_the_model() {
        let day = dates::day_of("2026-12-25").unwrap();
        for (said, time, want) in [
            (
                "tgl 29 jam 4 sore ketemu notaris",
                "15:40",
                "2026-12-29 16:00",
            ),
            ("besok jam 7 makan malam", "19:00", "2026-12-26 19:00"),
            ("besok jam 7 malam", "07:00", "2026-12-26 19:00"),
            ("besok jam 7 pagi", "19:00", "2026-12-26 07:00"),
            ("senin atau selasa", "10:00", "2026-12-31 10:00"),
        ] {
            let mut i = Item {
                kind: Kind::Plan,
                date: "2026-12-31".into(),
                time: time.into(),
                ..Item::default()
            };
            by_the_words(&mut i, said, day);
            assert_eq!(format!("{} {}", i.date, i.time), want, "{said}");
        }
    }

    #[test]
    fn promises_and_names() {
        assert!(
            promised("harga 45jt oke, nanti kontraknya saya kirim") && promised("aku yang urus")
        );
        for s in [
            "tolong kirim, nanti saya cek",
            "invoice belum saya terima ya",
            "bisa kami bayar besok?",
            "kamu kirim ya",
        ] {
            assert!(!promised(s), "{s}");
        }
        assert!(a_name(
            "Ikkudo Ichi",
            "kata temenku ramen di Ikkudo Ichi enak lho"
        ));
        assert!(
            !a_name("Ngopi", "bro minggu depan ngopi yuk")
                && !a_name("Ngopi", "Ngopi yuk. Ngopi di mana?")
        );
        assert!(
            runs_late("Pak Andi, mohon maaf besok saya telat 10 menit.")
                && !runs_late("besok jangan telat ya, rapatnya penting")
        );
        assert!(no_name("Wishlist Tempat") && no_name("Tempat ngopi"));
        assert!(!no_name("Curug Cimahi") && !no_name("Makan di Ikkudo Ichi"));
    }

    /// what is made of one answer of the model
    fn noted(b: &Batch, note: Value) -> Vec<Item> {
        let l = answer(b, &json!({"catatan": [note]})).0;
        l.into_iter().map(|f| f.item).collect()
    }

    #[test]
    fn a_group_that_does_not_name_the_person() {
        let mut b = Batch {
            owner: "Dedy".into(),
            now: line("", "").at,
            group: true,
            new: vec![line("Pak RT", "Rapat warga besok jam 19.30 di balai RW")],
            ..Batch::default()
        };
        let n = json!({"kutipan": "Rapat warga besok jam 19.30", "aksi": "baru", "jenis": "jadwal", "judul": "Rapat warga", "tanggal": "2026-12-26", "jam": "19:30"});
        assert!(noted(&b, n.clone()).is_empty());
        // named in the next message of the same one
        b.new.push(Line {
            me: true,
            ..line("Pak RT", "@Dedy tolong datang ya")
        });
        assert_eq!(noted(&b, n.clone()).len(), 1);
        // somebody else is named for something else: that is not this one's
        b.new[1].who = "Bu Ani".into();
        assert!(noted(&b, n.clone()).is_empty());
        b.group = false;
        assert_eq!(noted(&b, n).len(), 1);
    }

    #[test]
    fn invitations_that_are_not_agreed_on() {
        let made = |l: &[(&str, &str)]| {
            let b = Batch {
                owner: "Dedy".into(),
                now: line("", "").at,
                new: l.iter().map(|(w, t)| line(w, t)).collect(),
                ..Batch::default()
            };
            let n = json!({"kutipan": l[0].1, "aksi": "baru", "jenis": "jadwal", "judul": "Futsal dengan Rian", "tanggal": "2026-12-26"});
            noted(&b, n).len()
        };
        let ask = ("Rian", "bro besok futsal yuk jam 8 malem");
        assert_eq!(
            made(&[
                ask,
                ("Saya", "aduh gabisa bro, lagi banyak kerjaan"),
                ("Rian", "oke next time")
            ]),
            0
        );
        assert_eq!(made(&[ask, ("Saya", "gas")]), 1);
        assert_eq!(
            made(&[
                ask,
                ("Saya", "gabisa jam segitu"),
                ("Rian", "jam 9?"),
                ("Saya", "oke bisa")
            ]),
            1
        );
        assert_eq!(made(&[("Rian", "besok futsal yuk, bisa ga?")]), 0);
        assert_eq!(
            made(&[("Rian", "besok futsal ya, lapangan sudah kupesan")]),
            1
        );
    }

    #[test]
    fn what_was_not_said_is_not_noted() {
        let b = |who: &str, text: &str| Batch {
            owner: "Dedy".into(),
            now: line("", "").at,
            new: vec![line(who, text)],
            ..Batch::default()
        };
        let n = |quote: &str, title: &str, time: &str, place: &str| json!({"kutipan": quote, "aksi": "baru", "jenis": "jadwal", "judul": title, "tanggal": "2026-12-26", "jam": time, "sampai_jam": "23:59", "lokasi": place});
        let t = "besok ke Bandung sama kamu ya, nginep di rumah tante";
        let l = noted(
            &b("Rina", t),
            n(t, "Perjalanan ke Bandung", "00:00", "tidak spesifik"),
        );
        assert_eq!(
            (
                l[0].time.as_str(),
                l[0].until_time.as_str(),
                l[0].place.as_str()
            ),
            ("", "", "")
        );
        for (t, title) in [
            ("aku besok mau pulang dulu ke apartemen", "Pulang"),
            ("besok aku jalan-jalan", "Jalan-jalan"),
            ("otw kos nih, besok lanjut", "Kos"),
        ] {
            assert!(
                noted(&b("Marla", t), n(t, title, "", "Kos")).is_empty(),
                "{t}"
            );
        }
        for t in [
            "besok aku jemput kamu jam 7 ya",
            "besok kita pulang bareng jam 5 sore",
        ] {
            assert_eq!(
                noted(&b("Marla", t), n(t, "Pulang bareng", "", "Kos")).len(),
                1,
                "{t}"
            );
        }
        // neither its quotation nor its title was written by anybody
        assert!(noted(
            &b("Marla", "besok jam 3 rapat ya"),
            n("ketemu Peter", "Ketemu Peter", "15:00", "KFC")
        )
        .is_empty());
    }

    #[test]
    fn somebody_who_is_late_moves_nothing() {
        let b = Batch {
            owner: "Dedy".into(),
            now: line("", "").at,
            new: vec![line(
                "Saya",
                "Pak Andi, mohon maaf besok saya telat 10 menit.",
            )],
            known: vec![Item {
                id: "ab12".into(),
                kind: Kind::Plan,
                title: "Rapat proposal".into(),
                date: "2026-12-26".into(),
                time: "10:00".into(),
                ..Item::default()
            }],
            ..Batch::default()
        };
        let note = |act: &str, id: &str| json!({"catatan": [{"kutipan": "besok saya telat 10 menit", "aksi": act, "id": id, "jenis": "jadwal", "judul": "Rapat proposal", "tanggal": "2026-12-26", "jam": "10:10"}]});
        assert!(answer(&b, &note("ubah", "ab12")).0.is_empty());
        assert!(answer(&b, &note("baru", "")).0.is_empty());
    }

    #[test]
    fn what_is_asked_of_others() {
        let b = Batch {
            owner: "Dedy".into(),
            group: true,
            now: line("", "").at,
            new: vec![Line {
                me: true,
                ..line("Pak RT", "Mohon Pak Hendra siapkan tenda untuk Sabtu ya")
            }],
            ..Batch::default()
        };
        let one = |who: &str, kind: &str| {
            answer(&b, &json!({"catatan": [{"kutipan": "siapkan tenda untuk Sabtu", "aksi": "baru", "jenis": kind, "judul": "Siapkan tenda", "batas": "2026-12-26", "siapa": who}]})).0.len()
        };
        assert_eq!(
            (
                one("Pak Hendra", "tugas"),
                one("Pak RT", "tugas"),
                one("", "urusan orang lain")
            ),
            (0, 1, 0)
        );
    }
}
