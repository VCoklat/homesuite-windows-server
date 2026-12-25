//! Dates and times as people here write them in a chat. Small models reason well about what is meant and badly about
//! the calendar, so where a message says it in plain words ("besok", "Selasa depan", "tgl 3", "jam 7 malem") the date is
//! worked out here.
use std::sync::OnceLock;

use regex_lite::Regex;

use crate::util::{civil, date_of, local_offset, now_secs};

pub const DAYS: [&str; 7] = [
    "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu", "Minggu",
];
pub const MONTHS: [&str; 12] = [
    "Januari",
    "Februari",
    "Maret",
    "April",
    "Mei",
    "Juni",
    "Juli",
    "Agustus",
    "September",
    "Oktober",
    "November",
    "Desember",
];

/// a moment on this PC's clock: days since 1970, minutes since midnight
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct At {
    pub day: i64,
    pub min: i64,
}

impl At {
    pub fn now() -> At {
        At::ms(now_secs() as i64 * 1000)
    }

    pub fn ms(ms: i64) -> At {
        let m = ms.div_euclid(60_000) + local_offset();
        At {
            day: m.div_euclid(1440),
            min: m.rem_euclid(1440),
        }
    }

    /// "2026-12-25 09:10" (or the date alone: midnight)
    pub fn read(s: &str) -> Option<At> {
        let s = s.trim();
        Some(At {
            day: day_of(s.get(..10)?)?,
            min: match s.get(11..) {
                Some(t) if !t.is_empty() => minutes(t)?,
                _ => 0,
            },
        })
    }

    pub fn total(self) -> i64 {
        self.day * 1440 + self.min
    }

    pub fn clock(self) -> String {
        format!("{:02}:{:02}", self.min / 60, self.min % 60)
    }
}

/// "2026-12-25" > days since 1970; nothing for a date that does not exist
pub fn day_of(s: &str) -> Option<i64> {
    let mut p = s.trim().splitn(3, '-');
    let (y, m, d): (i64, u32, u32) = (
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
    );
    from_civil(y, m, d)
}

pub fn from_civil(y: i64, m: u32, d: u32) -> Option<i64> {
    if !(1900..2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let yy = if m <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * (i64::from(m) + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(d) - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    (civil(days) == (y, m, d)).then_some(days)
}

/// the same day a month later, or the last one of a shorter month
pub fn month_later(day: i64) -> i64 {
    let (y, m, d) = civil(day);
    let (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (0..4)
        .find_map(|less| from_civil(y, m, d.saturating_sub(less)))
        .unwrap_or(day + 30)
}

/// "19:00", "7.30", "19" > minutes since midnight
pub fn minutes(s: &str) -> Option<i64> {
    let (h, m) = s.trim().split_once([':', '.']).unwrap_or((s.trim(), "0"));
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
}

/// 0 is Monday
pub fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

/// "Jumat, 25 Desember 2026"
pub fn long(day: i64) -> String {
    let (y, m, d) = civil(day);
    format!("{}, {d} {} {y}", DAYS[weekday(day)], MONTHS[m as usize - 1])
}

/// "Jum 25 Des"
pub fn short(day: i64) -> String {
    let (_, m, d) = civil(day);
    let cut = |s: &str| s.chars().take(3).collect::<String>();
    format!(
        "{} {d} {}",
        cut(DAYS[weekday(day)]),
        cut(MONTHS[m as usize - 1])
    )
}

/// "hari ini", "besok", "lusa", "3 hari lagi", "kemarin"
pub fn away(day: i64, today: i64) -> String {
    match day - today {
        0 => "hari ini".into(),
        1 => "besok".into(),
        2 => "lusa".into(),
        -1 => "kemarin".into(),
        n if n > 0 => format!("{n} hari lagi"),
        n => format!("{} hari yang lalu", -n),
    }
}

/// the next three weeks, for a model that cannot count days
pub fn calendar(today: i64) -> String {
    let mut out = String::new();
    for d in today..today + 22 {
        let say = match d - today {
            0 => " (hari ini)",
            1 => " (besok)",
            2 => " (lusa)",
            _ => "",
        };
        out.push_str(&format!("{} {}{say}\n", DAYS[weekday(d)], date_of(d)));
    }
    out
}

fn re(cell: &'static OnceLock<Regex>, s: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(s).unwrap())
}

const DAY_WORDS: &str = "senin|senen|selasa|rabu|kamis|jumat|jum'at|jum’at|sabtu|minggu|ahad|monday|tuesday|wednesday|thursday|friday|saturday|sunday";

fn day_word(w: &str) -> usize {
    match w {
        "senin" | "senen" | "monday" => 0,
        "selasa" | "tuesday" => 1,
        "rabu" | "wednesday" => 2,
        "kamis" | "thursday" => 3,
        "sabtu" | "saturday" => 5,
        "minggu" | "ahad" | "sunday" => 6,
        _ => 4,
    }
}

fn month_word(w: &str) -> Option<u32> {
    let w: String = w.chars().take(3).collect();
    [
        "jan", "feb", "mar", "apr", "mei", "jun", "jul", "agu", "sep", "okt", "nov", "des",
    ]
    .iter()
    .position(|m| *m == w)
    .or(match w.as_str() {
        "may" => Some(4),
        "aug" | "ags" => Some(7),
        "oct" => Some(9),
        "dec" => Some(11),
        "nop" => Some(10),
        _ => None,
    })
    .map(|i| i as u32 + 1)
}

fn once(all: &mut Vec<i64>, x: i64) {
    if !all.contains(&x) {
        all.push(x);
    }
}

/// every day a text names in plain words, seen from the day it was written
pub fn days_in(text: &str, written: i64) -> Vec<i64> {
    static NEAR: OnceLock<Regex> = OnceLock::new();
    static NAMED: OnceLock<Regex> = OnceLock::new();
    static DATED: OnceLock<Regex> = OnceLock::new();
    static NUMBERS: OnceLock<Regex> = OnceLock::new();
    static AFTER: OnceLock<Regex> = OnceLock::new();
    let mut t = format!(" {} ", text.to_lowercase());
    // "sat jam 9", "fri malem": short English days, where a time follows
    static SHORT: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = re(
        &SHORT,
        r"[^a-z](mon|tue|wed|thu|fri|sat|sun)[,.]?\s+(?:jam|jm|pukul|pkl|at|pagi|siang|sore|malam|malem|night|morning)",
    )
    .captures(&t)
    {
        let w = c.get(1).unwrap();
        let long = match w.as_str() {
            "mon" => "monday",
            "tue" => "tuesday",
            "wed" => "wednesday",
            "thu" => "thursday",
            "fri" => "friday",
            "sat" => "saturday",
            _ => "sunday",
        };
        t = format!("{}{long}{}", &t[..w.start()], &t[w.end()..]);
    }
    let mut got: Vec<i64> = vec![];
    // 3 januari, tgl 3 jan 2027, 3-5 januari (the first), tanggal 3
    let months = "jan|feb|mar|apr|mei|may|jun|jul|agu|ags|aug|sep|okt|oct|nov|nop|des|dec";
    let mut dated = false;
    for c in re(
        &DATED,
        &format!(r"(\d{{1,2}})(?:\s*(?:-|–|s/d|sampai|sd|&|dan)\s*\d{{1,2}})?\s*(?:{months})[a-z]*\.?(?:\s*,?\s*(20\d\d))?"),
    )
    .captures_iter(&t)
    {
        let whole = c.get(0).unwrap().as_str();
        let word: String = whole
            .trim_start_matches(|x: char| !x.is_alphabetic())
            .to_string();
        // the word right after the number(s)
        let word = word
            .strip_prefix("s/d")
            .or(word.strip_prefix("sampai"))
            .or(word.strip_prefix("sd"))
            .or(word.strip_prefix("dan"))
            .map(|w| {
                w.trim_start_matches(|x: char| !x.is_alphabetic())
                    .to_string()
            })
            .unwrap_or(word);
        let (Ok(d), Some(m)) = (c[1].parse::<u32>(), month_word(&word)) else {
            continue;
        };
        let (y0, _, _) = civil(written);
        let day = match c.get(2).and_then(|y| y.as_str().parse().ok()) {
            Some(y) => from_civil(y, m, d),
            // the next one of that name; a week ago may still be meant as past
            None => (y0..y0 + 2)
                .filter_map(|y| from_civil(y, m, d))
                .find(|x| *x >= written - 7),
        };
        if let Some(day) = day {
            dated = true;
            once(&mut got, day);
        }
    }
    // 03/01/2027, 3/1, 2027-01-03
    for c in re(
        &NUMBERS,
        r"(?:^|[^\d/.-])(?:(20\d\d)-(\d{1,2})-(\d{1,2})|(\d{1,2})/(\d{1,2})(?:/(20\d\d|\d\d))?)(?:[^\d/]|$)",
    )
    .captures_iter(&t)
    {
        let n = |i: usize| c.get(i).and_then(|x| x.as_str().parse::<i64>().ok());
        let day = if let (Some(y), Some(m), Some(d)) = (n(1), n(2), n(3)) {
            from_civil(y, m as u32, d as u32)
        } else if let (Some(d), Some(m)) = (n(4), n(5)) {
            let (y0, _, _) = civil(written);
            match n(6) {
                Some(y) => from_civil(if y < 100 { 2000 + y } else { y }, m as u32, d as u32),
                None => (y0..y0 + 2)
                    .filter_map(|y| from_civil(y, m as u32, d as u32))
                    .find(|x| *x >= written - 7),
            }
        } else {
            None
        };
        if let Some(d) = day {
            dated = true;
            once(&mut got, d);
        }
    }
    if !dated {
        static ONLY: OnceLock<Regex> = OnceLock::new();
        for c in re(
            &ONLY,
            r"(?:tgl|tanggal|tggl)\.?\s*(\d{1,2})(?:[^\d:.]|[.:]\D|$)",
        )
        .captures_iter(&t)
        {
            let Ok(d) = c[1].parse::<u32>() else { continue };
            let (mut y, mut m, _) = civil(written);
            for _ in 0..3 {
                if let Some(x) = from_civil(y, m, d).filter(|x| *x >= written) {
                    dated = true;
                    once(&mut got, x);
                    break;
                }
                m += 1;
                if m > 12 {
                    (y, m) = (y + 1, 1);
                }
            }
        }
    }
    // a date says more than the name of its day: "Sabtu, 9 Januari" is one day
    if !dated {
        for c in re(
            &NAMED,
            &format!(r"[^a-z](?:hari\s+)?({DAY_WORDS})(?:\s*(?:malam|malem|pagi|siang|sore)?\s*(depan|dpn|besok|bsk|ini|kemarin|kmrn|lalu))?(?:[^a-z]|$)"),
        )
        .captures_iter(&t)
        {
            let word = &c[1];
            let at = c.get(1).unwrap();
            let before = &t[..at.start()];
            let how = c.get(2).map_or("", |x| x.as_str());
            // "minggu depan", "2 minggu", "minggu ini", "tiap Senin" name no day
            if word == "minggu" {
                let hari = before.trim_end().ends_with("hari");
                if !hari && (matches!(how, "depan" | "dpn" | "ini" | "kemarin" | "kmrn" | "lalu")
                    || before.trim_end().ends_with(|x: char| x.is_ascii_digit())
                    || ["se", "per", "tiap", "setiap", "akhir", "awal", "beberapa"].iter().any(|w| before.trim_end().ends_with(w)))
                {
                    continue;
                }
            }
            if ["tiap", "setiap"].iter().any(|w| before.trim_end().trim_end_matches("hari").trim_end().ends_with(w))
                || matches!(how, "kemarin" | "kmrn" | "lalu")
            {
                continue;
            }
            let mut d = (day_word(word) as i64 - weekday(written) as i64).rem_euclid(7);
            if d == 0 && how != "ini" {
                d = 7;
            }
            let next_week = matches!(how, "depan" | "dpn") || re(&AFTER, r"(?:minggu|pekan) (?:depan|dpn)").is_match(&t);
            if next_week {
                // the one in the week after this one
                let monday = written - weekday(written) as i64 + 7;
                d = monday + day_word(word) as i64 - written;
            }
            once(&mut got, written + d);
        }
    }
    if got.is_empty() {
        for c in re(
            &NEAR,
            r"[^a-z](hari ini|malam ini|malem ini|ntar malem|ntar malam|nanti malam|nanti malem|nanti sore|ntar sore|sore ini|siang ini|pagi ini|nanti siang|besok lusa|besok|besuk|bsk|besoknya|esok|lusa|tomorrow|tonight)(?:[^a-z]|$)",
        )
        .captures_iter(&t)
        {
            once(&mut got, written
                + match &c[1] {
                    "lusa" | "besok lusa" => 2,
                    "besok" | "besuk" | "bsk" | "esok" | "tomorrow" => 1,
                    "besoknya" => continue,
                    _ => 0,
                });
        }
    }
    got
}

/// every time of day a text names, in minutes: "jam 7 malem", "pukul 19.30", "setengah 8 pagi", "15:00 WIB"
pub fn times_in(text: &str) -> Vec<i64> {
    static AT: OnceLock<Regex> = OnceLock::new();
    static PLAIN: OnceLock<Regex> = OnceLock::new();
    let t = format!(" {} ", text.to_lowercase());
    let mut got: Vec<i64> = vec![];
    let part = |m: i64, w: &str| -> i64 {
        // 7 malam = 19, 12 siang = 12, 12 malam = 0, 1 siang = 13, 3 sore = 15; "jam 2 malam" = 2
        match w {
            "malam" | "malem" | "mlm" | "pm" => match m / 60 {
                12 if w == "pm" => m,
                12 => m - 720,
                1..=3 if w != "pm" => m,
                h if h < 12 => m + 720,
                _ => m,
            },
            "sore" | "petang" if m < 720 => m + 720,
            "siang" if (60..=300).contains(&m) => m + 720,
            "am" | "pagi" | "subuh" if m >= 720 && m < 780 => m - 720,
            _ => m,
        }
    };
    for c in re(
        &AT,
        r"(?:jam|jm|pukul|pkl|pk|pkul|at)\.?\s*(setengah|stgh|½)?\s*(\d{1,2})(?:[.:](\d{2}))?\s*(lewat \d+|kurang \d+|lebih)?\s*(?:an\s+)?(pagi|subuh|siang|sore|petang|malam|malem|mlm|am|pm)?",
    )
    .captures_iter(&t)
    {
        let h: i64 = c[2].parse().unwrap_or(99);
        // "2 jam 30 menit", "jam 24"
        if h > 24 || t[c.get(0).unwrap().end()..].trim_start().starts_with("menit") {
            continue;
        }
        let mut m = h % 24 * 60 + c.get(3).map_or(0, |x| x.as_str().parse().unwrap_or(0));
        if c.get(1).is_some() {
            m -= 30;
        }
        if let Some((w, n)) = c.get(4).and_then(|x| x.as_str().split_once(' ')) {
            let n: i64 = n.parse().unwrap_or(0);
            m += if w == "lewat" { n } else { -n };
        }
        once(&mut got, part(m, c.get(5).map_or("", |x| x.as_str())));
    }
    if got.is_empty() {
        let b = t.as_bytes();
        for c in re(
            &PLAIN,
            r"(\d{1,2})[.:](\d{2})\s*(wib|wita|wit|am|pm|pagi|siang|sore|malam|malem|-|–|s/d|sampai)?",
        )
        .captures_iter(&t)
        {
            let (from, to) = (c.get(1).unwrap().start(), c.get(2).unwrap().end());
            let digit = |x: Option<&u8>| x.is_some_and(|x| x.is_ascii_digit());
            if matches!(b.get(from - 1), Some(b'.' | b':' | b'/' | b'0'..=b'9')) || digit(b.get(to)) {
                continue;
            }
            let (h, m): (i64, i64) = (c[1].parse().unwrap_or(99), c[2].parse().unwrap_or(99));
            let word = c.get(3).map_or("", |x| x.as_str());
            // "12.50" alone may be a price
            if h > 23 || m > 59 || word.is_empty() && b[to - 3] != b':' {
                continue;
            }
            once(&mut got, part(h * 60 + m, word));
        }
    }
    got
}

/// 0 to 9 in words
fn unit(w: &str) -> Option<i64> {
    let l = [
        "nol", "satu", "dua", "tiga", "empat", "lima", "enam", "tujuh", "delapan", "sembilan",
    ];
    l.iter().position(|u| *u == w).map(|n| n as i64)
}

/// the number that begins at a word, and how many words it takes: "dua puluh lima" is 25
fn number_at(w: &[String]) -> Option<(i64, usize)> {
    let at = |n: usize| w.get(n).map_or("", |s| s.as_str());
    let (mut n, mut used) = match at(0) {
        "sepuluh" => return Some((10, 1)),
        "sebelas" => return Some((11, 1)),
        "seratus" => (100, 1),
        u => {
            let u = unit(u)?;
            match at(1) {
                "belas" if u > 1 => return Some((10 + u, 2)),
                "ratus" if u > 1 => (u * 100, 2),
                "puluh" if u > 1 => {
                    return Some(match unit(at(2)).filter(|x| *x > 0) {
                        // "dua puluh satu", but not "dua puluh dua belas"
                        Some(x) if !matches!(at(3), "belas" | "puluh" | "ratus") => (u * 10 + x, 3),
                        _ => (u * 10, 2),
                    });
                }
                _ => return Some((u, 1)),
            }
        }
    };
    if let Some((m, k)) = w.get(used..).and_then(number_at).filter(|(m, _)| *m < 100) {
        n += m;
        used += k;
    }
    Some((n, used))
}

/// Numbers that were spoken, as people write them: "jam tujuh tiga puluh" is "jam 7.30", "dua puluh menit lagi" is
/// "20 menit lagi". Only where a number is meant: "salah satu" stays.
pub fn digits(text: &str) -> String {
    let parts: Vec<&str> = text.split(' ').collect();
    // the word itself, and what stands around it ("tujuh," or "(tujuh")
    let core = |p: &str| {
        p.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    let words: Vec<String> = parts.iter().map(|p| core(p)).collect();
    let end = |p: &str| -> String {
        p.chars()
            .rev()
            .take_while(|c| !c.is_alphanumeric())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    };
    let begin = |p: &str| -> String { p.chars().take_while(|c| !c.is_alphanumeric()).collect() };
    // a number does not go on behind a comma
    let whole = |from: usize, n: usize| (from..from + n - 1).all(|i| end(parts[i]).is_empty());
    let clock = ["jam", "pukul", "setengah", "lewat", "kurang"];
    let before = ["tanggal", "tgl", "nomor", "no", "sebanyak", "umur", "usia"];
    let after = [
        "menit",
        "jam",
        "hari",
        "minggu",
        "bulan",
        "tahun",
        "orang",
        "ribu",
        "juta",
        "miliar",
        "persen",
        "kali",
        "kilo",
        "kg",
        "kilometer",
        "km",
        "meter",
        "rupiah",
        "malam",
        "porsi",
        "lembar",
        "halaman",
        "kamar",
        "buah",
        "tiket",
        "januari",
        "februari",
        "maret",
        "april",
        "mei",
        "juni",
        "juli",
        "agustus",
        "september",
        "oktober",
        "november",
        "desember",
    ];
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i < parts.len() {
        let prev = if i > 0 { words[i - 1].as_str() } else { "" };
        if words[i] == "seperempat" && matches!(prev, "lewat" | "kurang") {
            out.push(format!("15{}", end(parts[i])));
            i += 1;
            continue;
        }
        let Some((n, mut used)) = number_at(&words[i..]).filter(|(_, k)| whole(i, *k)) else {
            out.push(parts[i].into());
            i += 1;
            continue;
        };
        let next = words.get(i + used).map_or("", |s| s.as_str());
        let of_clock = clock.contains(&prev)
            // "dua jam setengah" is a length
            && !(prev == "setengah" && !(i > 1 && matches!(words[i - 2].as_str(), "jam" | "pukul")));
        let meant = of_clock
            || before.contains(&prev)
            || after.contains(&next) && prev != "salah"
            || used > 1
            || n >= 10;
        if !meant {
            out.push(parts[i].into());
            i += 1;
            continue;
        }
        let mut t = n.to_string();
        if matches!(prev, "jam" | "pukul") && n <= 24 && end(parts[i + used - 1]).is_empty() {
            // the minutes, spoken right behind the hour
            if let Some((m, k)) = number_at(&words[i + used..])
                .filter(|(m, k)| (5..60).contains(m) && whole(i + used, *k))
            {
                if words.get(i + used + k).map_or(true, |w| {
                    !matches!(w.as_str(), "menit" | "orang" | "ribu" | "juta")
                }) {
                    t = format!("{n}.{m:02}");
                    used += k;
                }
            }
        }
        out.push(format!(
            "{}{t}{}",
            begin(parts[i]),
            end(parts[i + used - 1])
        ));
        i += used;
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calendar() {
        let d = day_of("2026-12-25").unwrap();
        assert_eq!(long(d), "Jumat, 25 Desember 2026");
        assert_eq!(short(d + 9), "Min 3 Jan");
        assert_eq!(date_of(d), "2026-12-25");
        assert!(day_of("2026-02-30").is_none() && day_of("2028-02-29").is_some());
        assert!(calendar(d).starts_with("Jumat 2026-12-25 (hari ini)\nSabtu 2026-12-26 (besok)\n"));
        assert_eq!(At::read("2026-12-25 09:10").unwrap().clock(), "09:10");
    }

    #[test]
    fn days_as_people_write_them() {
        // a Friday
        let d = day_of("2026-12-25").unwrap();
        let on = |s: &str| {
            days_in(s, d)
                .into_iter()
                .map(date_of)
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (s, want) in [
            ("besok jadi ya jam 3", "2026-12-26"),
            ("lusa aja gimana", "2026-12-27"),
            ("besok lusa ya", "2026-12-27"),
            ("ntar malem makan yuk", "2026-12-25"),
            ("Sabtu jam 7", "2026-12-26"),
            ("selasa depan meeting", "2026-12-29"),
            ("hari Selasa minggu depan", "2026-12-29"),
            ("hari minggu jam 9", "2026-12-27"),
            ("minggu depan aja", ""),
            ("2 minggu lagi", ""),
            ("tiap senin rapat", ""),
            ("jumat ini", "2026-12-25"),
            ("jumat", "2027-01-01"),
            ("tgl 3 ya", "2027-01-03"),
            ("tanggal 28", "2026-12-28"),
            ("Sabtu, 9 Januari 2027", "2027-01-09"),
            ("pendaftaran 10-20 Januari", "2027-01-10"),
            ("batas 31/01/2027", "2027-01-31"),
            ("deadline 15/1", "2027-01-15"),
            ("senin kemarin", ""),
            ("halo apa kabar", ""),
            ("Senin atau Rabu bisa?", "2026-12-28 2026-12-30"),
            ("bro sat jam 9 gym yok", "2026-12-26"),
            ("harga per sat 5000", ""),
        ] {
            assert_eq!(on(s), want, "{s}");
        }
    }

    #[test]
    fn times_as_people_write_them() {
        let at = |s: &str| {
            times_in(s)
                .into_iter()
                .map(|m| format!("{:02}:{:02}", m / 60, m % 60))
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (s, want) in [
            ("jam 7 malem", "19:00"),
            ("jam 7", "07:00"),
            ("setengah 8 pagi", ""),
            ("jam setengah 8 pagi", "07:30"),
            ("pukul 19.30 WIB", "19:30"),
            ("pkl. 15.00", "15:00"),
            ("10:00 - 12:00 WIB", "10:00 12:00"),
            ("jam 1 siang", "13:00"),
            ("jam 12 siang", "12:00"),
            ("jam 12 malam", "00:00"),
            ("jam 3 sore", "15:00"),
            ("jam 8 kurang 15 malam", "19:45"),
            ("harganya 12.500", ""),
            ("perjalanan 2 jam 30 menit", ""),
        ] {
            assert_eq!(at(s), want, "{s}");
        }
    }

    #[test]
    fn numbers_that_were_spoken() {
        for (s, want) in [
            (
                "Ingatkan besok jam tujuh pagi bayar listrik.",
                "Ingatkan besok jam 7 pagi bayar listrik.",
            ),
            ("jam tujuh tiga puluh ya", "jam 7.30 ya"),
            ("Jam dua belas siang", "Jam 12 siang"),
            ("jam dua lima belas", "jam 2.15"),
            ("jam dua puluh satu tiga puluh.", "jam 21.30."),
            ("jam setengah delapan malam", "jam setengah 8 malam"),
            ("jam delapan kurang seperempat", "jam 8 kurang 15"),
            (
                "dua puluh menit lagi angkat jemuran",
                "20 menit lagi angkat jemuran",
            ),
            ("tanggal dua puluh sembilan Desember", "tanggal 29 Desember"),
            ("tiga Januari, jam sepuluh", "3 Januari, jam 10"),
            ("harganya tiga ratus lima puluh ribu", "harganya 350 ribu"),
            ("salah satu teman", "salah satu teman"),
            ("salah satu hari", "salah satu hari"),
            ("satu, dua, tiga", "satu, dua, tiga"),
            (
                "kita berdua aja, jam tujuh, lima orang",
                "kita berdua aja, jam 7, 5 orang",
            ),
            ("seratus dua puluh lima ribu", "125 ribu"),
            (
                "empat ratus delapan puluh tujuh ribu lima ratus",
                "487 ribu 500",
            ),
            (
                "rapat jam 10 dengan dua klien",
                "rapat jam 10 dengan dua klien",
            ),
            ("jam delapan lima orang datang", "jam 8 5 orang datang"),
        ] {
            assert_eq!(digits(s), want, "{s}");
        }
    }
}
