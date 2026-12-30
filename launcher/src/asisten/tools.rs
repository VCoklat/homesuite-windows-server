//! What the assistant can do besides talking (alat.json tells the model): look into its lists and into old chats, look
//! things up on the web, count, and make files.
use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use hyper::Method;
use serde_json::{json, Value};

use super::dates::{self, At};
use super::lists::{Item, Kind, Memory};
use super::read::by_the_words;
use super::{docs, link, Asisten, OWN};
use crate::email::matrix::{enc, As};

pub const TOOLS: &str = include_str!("alat.json");
/// what goes to a service on the internet only with leave, and what a secret talk does without
pub const PRIVATE: &[&str] = &[
    "lihat_catatan",
    "cari_chat",
    "baca_chat",
    "ingat",
    "lupakan",
    "periksa_laptop",
    // the person may be signed in there
    "browser",
    "kirim_chat",
    "kirim_email",
    "layanan",
    "cari_dokumen",
];
pub const OUTSIDE: &[&str] = &[
    "cari_web",
    "buka_halaman",
    "browser",
    "tanya_ai_online",
    "layanan",
];

/// The day that a model wrote down, where the person said "hari ini" or "kemarin": models get the year wrong
fn day_meant(day: String, asked: &str) -> String {
    let a = asked.to_lowercase();
    let today = At::now().day;
    let has = |w: &str| a.contains(w);
    let (now, last) = (
        has("hari ini") || has("tadi") || has("barusan"),
        has("kemarin"),
    );
    if now != last && !has("sampai") && !has("sejak") {
        return crate::util::date_of(today - i64::from(last));
    }
    match dates::day_of(&day) {
        // a year that the person did not write, and that is not this or the last one
        Some(d) if (today - d) > 370 && !a.contains(&day[..4]) => {
            let this = format!("{}{}", &crate::util::date_of(today)[..4], &day[4..]);
            dates::day_of(&this).map_or(day, |_| this)
        }
        _ => day,
    }
}

/// how much of an answer goes back to the model
const MOST: usize = 7000;

/// "chat wa pak andi" > the words that name somebody, and the net it is on
fn name_in(want: &str) -> (Vec<&str>, &'static str) {
    let all: Vec<&str> = want.split(|c: char| !c.is_alphanumeric()).collect();
    let net = if all.iter().any(|w| ["wa", "whatsapp"].contains(w)) {
        "WhatsApp"
    } else if all.iter().any(|w| ["ig", "instagram", "dm"].contains(w)) {
        "Instagram"
    } else if all
        .iter()
        .any(|w| ["email", "imel", "gmail", "yahoo"].contains(w))
    {
        "Email"
    } else {
        ""
    };
    const NOT: &[&str] = &[
        "pak",
        "bapak",
        "bu",
        "ibu",
        "mas",
        "mbak",
        "kak",
        "bang",
        "chat",
        "grup",
        "group",
        "wa",
        "whatsapp",
        "ig",
        "instagram",
        "dm",
        "email",
        "imel",
        "gmail",
        "yahoo",
        "dari",
        "sama",
        "dengan",
        "di",
        "ke",
        "yang",
        "si",
    ];
    let l = all
        .into_iter()
        .filter(|w| w.chars().count() > 1 && !NOT.contains(w))
        .collect();
    (l, net)
}

/// which kind of chat these words name, if any
pub(super) fn net_in(want: &str) -> &'static str {
    name_in(want).1
}

/// "yang WA": the kind of chat, and no name
pub(super) fn only_net(want: &str) -> bool {
    let (words, net) = name_in(want);
    words.is_empty() && !net.is_empty()
}

/// does all of what somebody is called stand in this name? Both in small letters.
pub(super) fn fits(who: &str, name: &str) -> bool {
    let (words, _) = name_in(who);
    if words.is_empty() {
        // "Ibu": a name that is a title elsewhere
        let w = who.split(" (").next().unwrap_or("").trim();
        return !w.is_empty() && name.split(|c: char| !c.is_alphanumeric()).any(|x| x == w);
    }
    words.iter().all(|w| called(w, name))
}

/// "Pak Andi rapat": the words that name a chat, and the others; without "pak", "chat" and the like
fn whose<'a>(word: &'a str, is_name: impl Fn(&str) -> bool) -> (Vec<&'a str>, Vec<&'a str>) {
    word.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !name_in(&w.to_lowercase()).0.is_empty())
        .partition(|w| is_name(w))
}

/// Is this word a part of the name? Short ones have to be a whole word or its beginning.
fn called(word: &str, name: &str) -> bool {
    let n = word.chars().count();
    name.split(|c: char| !c.is_alphanumeric())
        .any(|x| x == word || n >= 3 && x.starts_with(word))
        || n >= 5 && name.contains(word)
}

/// what the person sees while it works
pub fn doing(name: &str, a: &Value) -> String {
    let s = |k: &str| {
        a[k].as_str()
            .unwrap_or("")
            .chars()
            .take(60)
            .collect::<String>()
    };
    match name {
        "cari_web" => format!("Mencari \"{}\"…", s("kata")),
        "buka_halaman" => format!(
            "Membaca {}…",
            s("alamat")
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_start_matches("www.")
        ),
        "tanya_ai_online" => "Bertanya ke AI online…".into(),
        "pakai_skill" => format!("Membaca skill {}…", s("nama")),
        "layanan" => format!("Membuka {}…", s("nama")),
        n if n.contains("__") => format!("Bekerja di {}…", n.split("__").next().unwrap_or("")),
        "cari_chat" => format!("Mencari \"{}\" di chat…", s("kata")),
        "baca_chat" if s("chat").is_empty() => "Melihat siapa yang mengirim pesan…".into(),
        "baca_chat" => format!("Membaca chat {}…", s("chat")),
        "buat_dokumen" => format!("Membuat {}…", s("nama")),
        "buat_gambar" => "Menggambar…".into(),
        "berita" => "Membaca berita sampai habis. Ini bisa semenit…".into(),
        "cari_dokumen" => "Membaca dokumen Anda…".into(),
        "cari_gambar" => format!("Mencari gambar \"{}\"…", s("apa")),
        "lihat_catatan" => "Melihat catatan…".into(),
        "periksa_laptop" => "Memeriksa laptop…".into(),
        "kirim_chat" => format!("Menulis pesan untuk {}…", s("chat")),
        "kirim_email" => format!("Menulis email untuk {}…", s("ke")),
        "browser" => match s("aksi").as_str() {
            "buka" => format!(
                "Membuka {}…",
                s("alamat")
                    .trim_start_matches("https://")
                    .trim_start_matches("www.")
            ),
            "isi" => "Mengisi…".into(),
            "klik" => "Mengeklik…".into(),
            _ => "Melihat halaman…".into(),
        },
        _ => String::new(),
    }
}

/// "oke, makasih ya": the talk is over, and nobody waits
pub(super) fn ends_it(text: &str) -> bool {
    static END: std::sync::OnceLock<regex_lite::Regex> = std::sync::OnceLock::new();
    END.get_or_init(|| regex_lite::Regex::new(r"(?i)^\W*(?:(?:ok|oke|okay|okey|okee+|sip|siap|siapp+|baik|noted|iya|ya|yup|sama-sama|sama2|makasih|makasi|terima ?kasih|trims|thanks|thx|tq|mantap|aman|amin|aamiin|haha\w*|wkwk\w*|kak|pak|bu|mas|mbak|bang|dok|banyak|juga|deh|dong|nanti|besok)\b\W*)+$|^\W*$|^\[stiker\]$").unwrap())
        .is_match(text)
}

fn by_a_machine(who: &str) -> bool {
    let w = who.to_lowercase();
    [
        "noreply",
        "no-reply",
        "no_reply",
        "donotreply",
        "newsletter",
        "notification",
        "notifikasi",
        "mailer-daemon",
        "promo",
        "marketing",
        "info@",
    ]
    .iter()
    .any(|m| w.contains(m))
}

trait IsChat {
    fn id(&self) -> &str;
}
impl IsChat for (i64, String) {
    fn id(&self) -> &str {
        &self.1
    }
}
impl IsChat for (i64, String, &'static str) {
    fn id(&self) -> &str {
        &self.1
    }
}

impl Asisten {
    /// `asked`: what the person wrote; the days and times in it count more than what a model makes of them
    pub(super) async fn tool(
        self: &Arc<Self>,
        room: &str,
        name: &str,
        a: &Value,
        asked: &str,
    ) -> String {
        let s = |k: &str| a[k].as_str().unwrap_or("").trim().to_string();
        let r = match name {
            "lihat_catatan" => Ok(self.look(&s("jenis"), &s("dari"), &s("sampai"), &s("kata"))),
            "catat" => self.write_down(a, asked),
            "ubah_catatan" => self.change(a, asked),
            "ingat" => match s("hal") {
                h if h.is_empty() => Err("tidak ada yang diingat".into()),
                h => Ok(match self.remember(&h, "obrolan") {
                    Some(id) => format!("Diingat: [{id}] {h}"),
                    None => "Sudah diingat sejak dulu.".into(),
                }),
            },
            "lupakan" => {
                let id = s("id");
                let n = self.with(|d| {
                    let n = d.memory.len();
                    d.memory.retain(|m| m.id != id);
                    n - d.memory.len()
                });
                self.save();
                if n > 0 {
                    Ok("Sudah dilupakan.".into())
                } else {
                    Err("tidak ada ingatan dengan id itu".into())
                }
            }
            "cari_chat" => self.search_chats(&s("kata"), &s("chat")).await,
            "baca_chat" => {
                let day = |k: &str| {
                    Some(s(k))
                        .filter(|d| !d.is_empty())
                        .map_or(String::new(), |d| day_meant(d, asked))
                };
                self.read_chat(&s("chat"), &day("dari"), &day("sampai"))
                    .await
            }
            "pakai_skill" => {
                let n = a["bagian"]
                    .as_u64()
                    .or_else(|| s("bagian").parse().ok())
                    .unwrap_or(1);
                super::skills::read(&self.skills(), &s("nama"), &s("berkas"), n as usize)
            }
            "cari_web" => self.search_web(&s("kata")).await,
            // Reddit turns programs away; Redlib here has the replies too
            "buka_halaman" if super::news::thread_in(&s("alamat")).is_some() => {
                self.news(room, "reddit", &s("alamat"), "", 1, asked).await
            }
            "buka_halaman" => {
                let url = s("alamat");
                tokio::task::spawn_blocking(move || open_page(&url))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            }
            "hitung" => count(&s("rumus")).map(|v| number(v)),
            "periksa_laptop" => {
                let mut part = s("bagian");
                if part.is_empty() || part == "semua" {
                    part = crate::laptop::Laptop::part_of(asked).into();
                }
                let l = self.laptop.clone();
                tokio::task::spawn_blocking(move || l.told(&part))
                    .await
                    .map(|t| format!("{t}\n\nKamu tidak bisa mengubahnya sendiri. Pemilik mematikan atau mengembalikan sesuatu di halaman Laptop: {}/#laptop", super::page::HERE))
                    .map_err(|e| e.to_string())
            }
            "berita" => {
                self.news(
                    room,
                    &s("dari"),
                    &s("subreddit"),
                    &s("topik"),
                    a["jumlah"].as_u64().unwrap_or(0),
                    asked,
                )
                .await
            }
            "cari_dokumen" => self.in_papers(room, &s("kata"), &s("berkas"), asked).await,
            "cari_gambar" => {
                // who or what it is was asked as well: a small model takes one tool, and is done
                let tell = super::shown::and_who(asked);
                self.show_pictures(room, &s("apa"), tell).await
            }
            "buat_gambar" => {
                let shape = s("bentuk");
                let file = asked.to_lowercase().contains("html");
                self.make_picture(room, &s("nama"), &s("html"), &shape, file)
                    .await
            }
            "buat_dokumen" => {
                self.make_file(room, &s("jenis"), &s("nama"), &s("isi"))
                    .await
            }
            _ => Err(format!("alat {name} tidak ada")),
        };
        match r {
            Ok(t) => docs::cut(&t, MOST),
            Err(e) => format!("Gagal: {e}"),
        }
    }

    // ------------------------------------------------------------------------------------------- lists
    fn look(&self, kind: &str, from: &str, to: &str, word: &str) -> String {
        let (from, to) = (dates::day_of(from), dates::day_of(to));
        let word = word.to_lowercase();
        let today = At::now().day;
        self.with(|d| {
            let mut l: Vec<&Item> = d
                .items
                .iter()
                .filter(|i| i.open())
                .filter(|i| Kind::read(kind).map_or(true, |k| k == i.kind))
                .filter(|i| {
                    let day = i.day();
                    let end = dates::day_of(&i.until_date).or(day);
                    from.map_or(true, |f| end.is_some_and(|e| e >= f))
                        && to.map_or(true, |t| day.is_some_and(|x| x <= t))
                })
                // what is over is only shown when asked for
                .filter(|i| {
                    from.is_some() || i.kind != Kind::Plan || i.day().map_or(true, |x| x >= today)
                })
                .filter(|i| {
                    word.is_empty() || {
                        let all =
                            format!("{} {} {} {} {}", i.title, i.place, i.who, i.note, i.client)
                                .to_lowercase();
                        word.split_whitespace().any(|w| all.contains(w))
                    }
                })
                .collect();
            l.sort_by_key(|i| (i.day().unwrap_or(i64::MAX), i.time.clone()));
            let mut head = "";
            if l.is_empty() && !word.is_empty() {
                // the word may have been the model's own: then it sees what there is
                l = d
                    .items
                    .iter()
                    .filter(|i| i.open() && Kind::read(kind).map_or(true, |k| k == i.kind))
                    .filter(|i| i.kind != Kind::Plan || i.day().map_or(true, |x| x >= today))
                    .collect();
                l.sort_by_key(|i| (i.day().unwrap_or(i64::MAX), i.time.clone()));
                l.truncate(12);
                head = "Tidak ada yang cocok dengan kata itu. Yang ada:\n";
            }
            if l.is_empty() {
                return "Tidak ada catatan yang cocok.".into();
            }
            let l: String = l
                .iter()
                .take(40)
                .map(|i| {
                    format!(
                        "- [{}] {}{}{}{}\n",
                        i.id,
                        i.line(),
                        if i.note.is_empty() {
                            String::new()
                        } else {
                            format!(". {}", i.note)
                        },
                        if i.link.is_empty() {
                            String::new()
                        } else {
                            format!(". {}", i.link)
                        },
                        i.source
                            .as_ref()
                            .map_or(String::new(), |s| format!(" (dari chat {})", s.chat))
                    )
                })
                .collect();
            format!("{head}{l}")
        })
    }

    fn write_down(&self, a: &Value, asked: &str) -> Result<String, String> {
        let s = |k: &str| a[k].as_str().unwrap_or("").trim().to_string();
        let kind = Kind::read(&s("jenis")).ok_or("jenisnya tidak dikenal")?;
        let day = |k: &str| -> Result<String, String> {
            let t = s(k);
            if t.is_empty() {
                return Ok(t);
            }
            dates::day_of(&t)
                .map(crate::util::date_of)
                .ok_or(format!("{k} {t} bukan YYYY-MM-DD yang benar"))
        };
        let time = s("jam");
        if !time.is_empty() && dates::minutes(&time).is_none() {
            return Err(format!("jam {time} bukan HH:MM"));
        }
        let mut i = Item {
            kind,
            title: s("judul"),
            date: day("tanggal")?,
            time: dates::minutes(&time).map_or(String::new(), |m| At { day: 0, min: m }.clock()),
            due: day("batas")?,
            place: s("lokasi"),
            who: s("siapa"),
            link: s("tautan"),
            note: s("keterangan"),
            hand: true,
            ..Item::default()
        };
        if i.title.is_empty() {
            return Err("judulnya kosong".into());
        }
        by_the_words(&mut i, asked, At::now().day);
        // an address that nobody wrote
        if !asked.contains(i.link.trim_end_matches('/')) && i.link.contains("example") {
            i.link.clear();
        }
        if kind == Kind::Plan && i.date.is_empty() {
            return Err("jadwal perlu tanggal; tanyakan dulu".into());
        }
        let now = crate::email::now_ms();
        let line = self.with(|d| {
            let id = d.new_id();
            let i = Item {
                id: id.clone(),
                made: now,
                changed: now,
                ..i
            };
            let line = format!("[{id}] {}", i.line());
            d.items.push(i);
            line
        });
        self.save();
        Ok(format!("Tersimpan: {line}"))
    }

    fn change(&self, a: &Value, asked: &str) -> Result<String, String> {
        let s = |k: &str| a[k].as_str().unwrap_or("").trim().to_string();
        let id = s("id").trim_matches(['[', ']']).to_string();
        for k in ["tanggal", "batas"] {
            if !s(k).is_empty() && dates::day_of(&s(k)).is_none() {
                return Err(format!("{k} {} bukan YYYY-MM-DD yang benar", s(k)));
            }
        }
        if !s("jam").is_empty() && dates::minutes(&s("jam")).is_none() {
            return Err(format!("jam {} bukan HH:MM", s("jam")));
        }
        let r = self.with(|d| {
            if s("status") == "hapus" {
                let n = d.items.len();
                d.items.retain(|i| i.id != id);
                return (n != d.items.len()).then(|| "Dihapus.".to_string());
            }
            let i = d.item(&id)?;
            match s("status").as_str() {
                "selesai" => i.state = "selesai".into(),
                "batal" => i.state = "batal".into(),
                _ => {}
            }
            let was = (i.date.clone(), i.time.clone(), i.due.clone());
            for (f, k) in [
                (&mut i.title, "judul"),
                (&mut i.date, "tanggal"),
                (&mut i.due, "batas"),
                (&mut i.place, "lokasi"),
                (&mut i.note, "keterangan"),
            ] {
                if !s(k).is_empty() {
                    *f = s(k);
                }
            }
            if let Some(m) = dates::minutes(&s("jam")) {
                i.time = At { day: 0, min: m }.clock();
            }
            if !s("tanggal").is_empty() || !s("jam").is_empty() || !s("batas").is_empty() {
                by_the_words(i, asked, At::now().day);
            }
            if was != (i.date.clone(), i.time.clone(), i.due.clone()) {
                i.reminded.clear();
            }
            i.hand = true;
            i.changed = crate::email::now_ms();
            Some(format!(
                "Sekarang: {}{}",
                i.line(),
                if i.open() {
                    String::new()
                } else {
                    format!(" ({})", i.state)
                }
            ))
        });
        self.save();
        r.ok_or("tidak ada catatan dengan id itu; lihat dulu dengan lihat_catatan".into())
    }

    /// keeps something about the person: its id, or nothing if it is known already
    pub(super) fn remember(&self, text: &str, from: &str) -> Option<String> {
        let text: String = text.trim().chars().take(400).collect();
        if text.is_empty() {
            return None;
        }
        let plain = |s: &str| -> String {
            s.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect()
        };
        let now = crate::email::now_ms();
        let id = self.with(|d| {
            if d.memory.iter().any(|m| plain(&m.text) == plain(&text)) {
                return None;
            }
            let id = d.new_id();
            d.memory.push(Memory {
                id: id.clone(),
                text,
                at: now,
                from: from.into(),
            });
            Some(id)
        })?;
        self.save();
        Some(id)
    }

    // ------------------------------------------------------------------------------------------- chats
    /// chats whose name has these words, the one with the newest message first
    pub(super) fn chats_named(&self, name: &str) -> Vec<(String, String)> {
        let want = name.to_lowercase();
        let (words, net) = name_in(&want);
        let ids: Vec<(String, i64)> = self
            .rooms
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, r)| !r.talk && (net.is_empty() || r.net == net))
            .map(|(id, r)| (id.clone(), r.last))
            .collect();
        let mut l: Vec<(usize, i64, String, String)> = ids
            .into_iter()
            .filter_map(|(id, last)| {
                let n = self.name_of(&id);
                let low = n.to_lowercase();
                // what the person calls it on the page counts as well ("pasangan", a client)
                let c = self.with(|d| d.chat(&id));
                let more = format!("{low} {} {}", c.kind, c.client.to_lowercase());
                let hits = words.iter().filter(|w| called(w, &more)).count();
                // "chat PZ (WA)" is the chat PZ, and not the group "PZ dan teman"
                let whole = low == want || !words.is_empty() && name_in(&low).0 == words;
                (hits > 0 || !want.is_empty() && low.contains(&want)).then_some((
                    hits + usize::from(whole) * 9,
                    last,
                    id,
                    n,
                ))
            })
            .collect();
        l.sort_by_key(|x| std::cmp::Reverse((x.0, x.1)));
        let best = l.first().map_or(0, |x| x.0);
        l.into_iter()
            .filter(|x| x.0 == best)
            .map(|x| (x.2, x.3))
            .collect()
    }

    async fn search_chats(&self, word: &str, chat: &str) -> Result<String, String> {
        // "chat terakhir" is no word that stands there: the chat itself is meant
        let nothing = word.to_lowercase().split_whitespace().all(|w| {
            [
                "chat", "pesan", "terakhir", "terbaru", "terkini", "semua", "*",
            ]
            .contains(&w)
        });
        if nothing && !chat.is_empty() {
            return self.read_chat(chat, "", "").await;
        }
        if word.is_empty() {
            return Err("kata yang dicari kosong".into());
        }
        // the name of a chat or of somebody, and no word: then that chat is meant
        if chat.is_empty() {
            let same = |n: &str| {
                let n = n.to_lowercase();
                let n = n.split(" (").next().unwrap_or("").trim().to_string();
                let w = word.to_lowercase();
                n == w || w.split_whitespace().count() > 1 && n.starts_with(&w)
            };
            if self.chats_named(word).iter().any(|c| same(&c.1)) {
                return self.read_chat(word, "", "").await;
            }
        }
        let of = |name: &str| -> Vec<String> {
            let l = self.chats_named(name);
            l.into_iter().map(|r| r.0).collect()
        };
        // all words together, then each alone
        let apart = |w: &str| -> Vec<String> {
            let mut l = vec![w.to_string()];
            if w.split_whitespace().count() > 1 {
                let long = w.split_whitespace().filter(|w| w.chars().count() > 3);
                l.extend(long.map(String::from));
            }
            l
        };
        // in which chats, and for what
        let mut tries: Vec<(Vec<String>, String)> = vec![];
        let mut named = String::new();
        if !chat.is_empty() {
            let rooms = of(chat);
            if rooms.is_empty() {
                return Err(format!("tidak ada chat bernama {chat}"));
            }
            tries.extend(apart(word).into_iter().map(|w| (rooms.clone(), w)));
            named = chat.into();
        } else {
            let (names, rest) = whose(word, |w| !of(w).is_empty());
            if !names.is_empty() && !rest.is_empty() {
                named = names.join(" ");
                let rooms = of(&named);
                let l = apart(&rest.join(" ")).into_iter();
                tries.extend(l.map(|w| (rooms.clone(), w)));
            }
            // everywhere but in the talks with the assistant itself: this very question stands there
            let rooms: Vec<String> = {
                let l = self.rooms.lock().unwrap();
                let l = l.iter().filter(|(_, r)| !r.talk);
                l.map(|(id, _)| id.clone()).collect()
            };
            tries.extend(apart(word).into_iter().map(|w| (rooms.clone(), w)));
        }
        let ask = |rooms: &[String], w: &str| {
            json!({"search_categories": {"room_events": {"search_term": w, "order_by": "recent",
                   "filter": {"limit": 25, "types": ["m.room.message"], "rooms": rooms},
                   "event_context": {"before_limit": 1, "after_limit": 1, "include_profile": true}}}})
        };
        let owner = self.owner();
        let mut found: Vec<Value> = vec![];
        for (rooms, w) in tries.into_iter().filter(|t| !t.0.is_empty()) {
            let v = self
                .mx
                .call(
                    As::Person(&owner),
                    Method::POST,
                    "/_matrix/client/v3/search",
                    Some(ask(&rooms, &w)),
                )
                .await
                .map_err(|e| e.to_string())?;
            found = v["search_categories"]["room_events"]["results"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if !found.is_empty() {
                break;
            }
        }
        let mut out = String::new();
        for f in found {
            let room = f["result"]["room_id"].as_str().unwrap_or("").to_string();
            if self
                .rooms
                .lock()
                .unwrap()
                .get(&room)
                .is_some_and(|r| r.talk)
            {
                continue; // what was said to the assistant itself
            }
            let name = self.name_of(&room);
            let people = f["context"]["profile_info"].clone();
            // the chat server does not always say who they are
            let there = {
                let l = self.rooms.lock().unwrap();
                l.get(&room).map(|r| r.people.clone()).unwrap_or_default()
            };
            let line = |e: &Value| {
                let who = e["sender"].as_str().unwrap_or("");
                let told = people[who]["displayname"].as_str();
                let n = told.filter(|n| !n.is_empty()).map(str::to_string);
                let n = n.or_else(|| there.get(who).cloned()).unwrap_or_default();
                let names = std::collections::BTreeMap::from([(who.to_string(), n)]);
                self.line(e, who, &owner, &names).map(|l| {
                    format!(
                        "  {}: {}\n",
                        l.who,
                        l.text.chars().take(400).collect::<String>()
                    )
                })
            };
            let at = At::ms(f["result"]["origin_server_ts"].as_i64().unwrap_or(0));
            out.push_str(&format!(
                "[{name}, {} {}] {}\n",
                dates::long(at.day),
                at.clock(),
                link(&room, f["result"]["event_id"].as_str().unwrap_or(""))
            ));
            for e in f["context"]["events_before"]
                .as_array()
                .into_iter()
                .flatten()
                .rev()
            {
                out.extend(line(e));
            }
            out.extend(line(&f["result"]));
            for e in f["context"]["events_after"]
                .as_array()
                .into_iter()
                .flatten()
            {
                out.extend(line(e));
            }
        }
        if out.is_empty() {
            // the word is the model's own: what was written there says it in others
            if !named.is_empty() {
                if let Ok(t) = self.read_chat(&named, "", "").await {
                    return Ok(format!(
                        "Tidak ada pesan dengan kata \"{word}\". Isi chat itu seminggu terakhir:\n{t}"
                    ));
                }
            }
            return Ok(format!(
                "Tidak ada pesan dengan kata \"{word}\". Coba satu kata lain, atau baca_chat."
            ));
        }
        Ok(out)
    }

    /// a chat's newest messages, beside what was known of the chat
    async fn newest_in<T: IsChat>(&self, owner: &str, chat: T, most: usize) -> (T, Option<Value>) {
        let p = format!(
            "/_matrix/client/v3/rooms/{}/messages?dir=b&limit={most}",
            enc(chat.id())
        );
        let r = self.mx.call(As::Person(owner), Method::GET, &p, None).await;
        (chat, r.ok())
    }

    /// Those who wrote last in the chats it reads by itself, and got no answer yet: people, not groups. And new emails.
    pub(super) async fn who_waits(&self) -> Option<String> {
        if !self.with(|d| d.settings.waits) {
            return None;
        }
        let (now, owner) = (At::now(), self.owner());
        let mut l: Vec<(i64, String, &'static str)> = {
            let rooms = self.rooms.lock().unwrap();
            rooms
                .iter()
                .filter(|(_, r)| !r.talk && !r.net.is_empty() && At::ms(r.last).day >= now.day - 2)
                .map(|(id, r)| (r.last, id.clone(), r.net))
                .collect()
        };
        l.retain(|x| self.with(|d| d.may_read(&x.1)));
        l.sort_by_key(|x| std::cmp::Reverse(x.0));
        let (mut chats, mut mails): (Vec<String>, Vec<String>) = (vec![], vec![]);
        // eight chats at a time, in their order
        let mut asks = vec![];
        for x in l.into_iter().take(60) {
            asks.push(self.newest_in(&owner, x, 15));
        }
        let mut l = futures_util::stream::iter(asks).buffered(8);
        while let Some(((_, id, net), got)) = l.next().await {
            let Some(v) = got else { continue };
            let people = {
                let l = self.rooms.lock().unwrap();
                l.get(&id).map(|r| r.people.clone()).unwrap_or_default()
            };
            let events: Vec<&Value> = v["chunk"].as_array().into_iter().flatten().collect();
            let others: std::collections::BTreeSet<&str> = events
                .iter()
                .filter(|e| e["type"] == "m.room.message")
                .filter_map(|e| e["sender"].as_str())
                .filter(|s| *s != owner)
                .collect();
            // the newest that is a message of its own
            let last = events.iter().find_map(|e| {
                let by = e["sender"].as_str()?;
                (e["content"]["m.relates_to"]["rel_type"] != "m.replace").then_some(())?;
                Some((
                    At::ms(e["origin_server_ts"].as_i64()?),
                    self.line(e, by, &owner, &people)?,
                    by == owner,
                ))
            });
            let Some((t, line, own)) = last.filter(|x| !x.2) else {
                continue;
            };
            debug_assert!(!own);
            let text = line.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let when = if t.day == now.day {
                t.clock()
            } else {
                format!("{} {}", dates::short(t.day), t.clock())
            };
            let one = format!(
                "- **{}** ({when}): {}\n",
                self.name_of(&id).replace('*', ""),
                docs::cut(&text, 140).replace(['*', '\n'], " ")
            );
            if net == "Email" {
                if t.day >= now.day - 1 && !by_a_machine(&line.who) {
                    mails.push(one);
                }
            } else if others.len() == 1 && people.len() <= 4 && !ends_it(&text) {
                chats.push(one);
            }
        }
        let part = |head: &str, l: Vec<String>| {
            let more = l.len().saturating_sub(8);
            let mut t = format!("**{head}**\n{}", l.into_iter().take(8).collect::<String>());
            if more > 0 {
                t.push_str(&format!("- dan {more} lagi\n"));
            }
            t
        };
        let mut out = vec![];
        if !chats.is_empty() {
            out.push(part("Belum dibalas", chats));
        }
        if !mails.is_empty() {
            out.push(part("Email baru", mails));
        }
        (!out.is_empty()).then(|| out.join("\n").trim_end().to_string())
    }

    /// Who wrote to the person in these days, in all chats or in those of one net: the newest first. Without days: today.
    /// Of emails, what stands in them as well
    async fn who_wrote(&self, net: &str, from: &str, to: &str) -> Result<String, String> {
        let today = At::now().day;
        let from = dates::day_of(from).unwrap_or(today);
        let to = dates::day_of(to).unwrap_or(today.max(from));
        let owner = self.owner();
        let mut l: Vec<(i64, String)> = {
            let rooms = self.rooms.lock().unwrap();
            let l = rooms.iter().filter(|(_, r)| !r.talk);
            l.filter(|(_, r)| At::ms(r.last).day >= from && (net.is_empty() || r.net == net))
                .map(|(id, r)| (r.last, id.clone()))
                .collect()
        };
        // the chat server's own room
        l.retain(|x| !self.name_of(&x.1).ends_with("Admin Room"));
        l.sort_by_key(|x| std::cmp::Reverse(x.0));
        let more = l.len().saturating_sub(60);
        let mut out: Vec<(i64, String)> = vec![];
        let long = if net == "Email" {
            (6000 / l.len().max(1)).clamp(150, 700)
        } else {
            90
        };
        // eight chats at a time, in their order
        let mut asks = vec![];
        for x in l.into_iter().take(60) {
            asks.push(self.newest_in(&owner, x, 100));
        }
        let mut l = futures_util::stream::iter(asks).buffered(8);
        while let Some(((_, id), got)) = l.next().await {
            let Some(v) = got else { continue };
            let people = {
                let l = self.rooms.lock().unwrap();
                l.get(&id).map(|r| r.people.clone()).unwrap_or_default()
            };
            let (mut n, mut last, mut who) = (0, None, vec![]);
            for e in v["chunk"].as_array().into_iter().flatten() {
                let at = e["origin_server_ts"].as_i64().unwrap_or(0);
                let t = At::ms(at);
                let by = e["sender"].as_str().unwrap_or("");
                if t.day < from
                    || t.day > to
                    || by == owner
                    || e["content"]["m.relates_to"]["rel_type"] == "m.replace"
                {
                    continue;
                }
                let Some(l) = self.line(e, by, &owner, &people) else {
                    continue;
                };
                n += 1;
                if !who.contains(&l.who) {
                    who.push(l.who.clone());
                }
                last.get_or_insert((at, t, l));
            }
            let Some((at, t, l)) = last else { continue };
            let by = if who.len() > 1 {
                who.truncate(5);
                format!(", dari {}", who.join(", "))
            } else {
                String::new()
            };
            out.push((
                at,
                format!(
                    "- {} ({}): {n}{} pesan{by}. Terakhir {} {}, {}: {}",
                    self.name_of(&id),
                    self.kind_of(&id),
                    // no more than one page of it was looked at
                    if v["chunk"].as_array().is_some_and(|c| c.len() >= 100) {
                        "+"
                    } else {
                        ""
                    },
                    dates::short(t.day),
                    t.clock(),
                    l.who,
                    docs::cut(&l.text.replace('\n', " / "), long)
                ),
            ));
        }
        let days = if from == to {
            crate::util::date_of(from)
        } else {
            format!(
                "{} sampai {}",
                crate::util::date_of(from),
                crate::util::date_of(to)
            )
        };
        if out.is_empty() {
            return Ok(format!("Tidak ada yang mengirim pesan pada {days}."));
        }
        out.sort_by_key(|x| std::cmp::Reverse(x.0));
        let l: Vec<String> = out.into_iter().map(|x| x.1).collect();
        let mut t = format!(
            "Yang mengirim pesan pada {days}: {} chat.\n{}",
            l.len(),
            l.join("\n")
        );
        if more > 0 {
            t.push_str(&format!("\n({more} chat lain belum diperiksa)"));
        }
        Ok(t)
    }

    async fn read_chat(&self, chat: &str, from: &str, to: &str) -> Result<String, String> {
        let low = chat.to_lowercase();
        if chat.is_empty() || ["semua", "semua chat"].contains(&low.as_str()) {
            return self.who_wrote("", from, to).await;
        }
        // "email", "wa": all of that kind
        if let ([], net @ ("Email" | "WhatsApp" | "Instagram")) =
            (&name_in(&low).0[..], name_in(&low).1)
        {
            return self.who_wrote(net, from, to).await;
        }
        let l = self.chats_named(chat);
        let Some((id, name)) = l.first().cloned() else {
            return Err(format!("tidak ada chat bernama {chat}"));
        };
        let today = At::now().day;
        // without days: the last week, and never less than the last messages, however old
        let open = dates::day_of(from).is_none();
        let from = dates::day_of(from).unwrap_or(today - 7);
        let to = dates::day_of(to).unwrap_or(today);
        let owner = self.owner();
        let people = self
            .rooms
            .lock()
            .unwrap()
            .get(&id)
            .map(|r| r.people.clone())
            .unwrap_or_default();
        let mut lines: Vec<String> = vec![];
        let mut at = String::new();
        'more: for _ in 0..12 {
            let mut p = format!(
                "/_matrix/client/v3/rooms/{}/messages?dir=b&limit=100",
                enc(&id)
            );
            if !at.is_empty() {
                p.push_str(&format!("&from={}", enc(&at)));
            }
            let v = self
                .mx
                .call(As::Person(&owner), Method::GET, &p, None)
                .await
                .map_err(|e| e.to_string())?;
            for e in v["chunk"].as_array().into_iter().flatten() {
                let t = At::ms(e["origin_server_ts"].as_i64().unwrap_or(0));
                if t.day < from && (!open || lines.len() >= 20) {
                    break 'more;
                }
                if t.day > to {
                    continue;
                }
                let who = e["sender"].as_str().unwrap_or("");
                if e["content"]["m.relates_to"]["rel_type"] == "m.replace" {
                    continue;
                }
                if let Some(l) = self.line(e, who, &owner, &people) {
                    lines.push(format!(
                        "[{} {}] {}: {}",
                        dates::short(t.day),
                        t.clock(),
                        l.who,
                        l.text
                            .replace('\n', " / ")
                            .chars()
                            .take(500)
                            .collect::<String>()
                    ));
                }
            }
            match v["end"].as_str() {
                Some(e) if e != at => at = e.into(),
                _ => break,
            }
        }
        if lines.is_empty() {
            return Ok(format!(
                "Tidak ada pesan di chat {name} antara {} dan {}.",
                crate::util::date_of(from),
                crate::util::date_of(to)
            ));
        }
        // where it is too much, the newest stay
        let (mut size, mut keep) = (0, 0);
        for l in &lines {
            size += l.chars().count() + 1;
            if size > MOST - 600 {
                break;
            }
            keep += 1;
        }
        let left = lines.len() - keep;
        lines.truncate(keep);
        lines.reverse();
        let mut out = format!("Chat {name} (pesan terbaru paling bawah):\n");
        if left > 0 {
            out.push_str(&format!(
                "({left} pesan yang lebih lama tidak ikut; pakai dari dan sampai untuk itu)\n"
            ));
        }
        if l.len() > 1 {
            out.push_str(&format!(
                "(ada {} chat dengan nama mirip: {})\n",
                l.len(),
                l.iter()
                    .map(|x| x.1.as_str())
                    .take(5)
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        out.push_str(&lines.join("\n"));
        Ok(out)
    }

    // --------------------------------------------------------------------------------------------- web
    pub(super) async fn search_web(&self, word: &str) -> Result<String, String> {
        if word.is_empty() {
            return Err("kata kuncinya kosong".into());
        }
        // with Google, by the online model that helps; where that fails, as without it
        match self.search_online(word).await {
            Some(Ok(t)) => {
                self.may_search_again();
                return Ok(t);
            }
            Some(Err(e)) => {
                println!("the online helper could not search: {e}");
                // seen on the page, too: nobody reads the log
                self.could_not_search(&e);
            }
            None => {}
        }
        let (port, w) = (self.search, word.to_string());
        let l = tokio::task::spawn_blocking(move || super::search::find(port, &w))
            .await
            .unwrap_or_else(|e| Err(e.to_string()))?;
        let mut out = String::new();
        for (i, h) in l.iter().take(8).enumerate() {
            out.push_str(&format!(
                "{}. {}{}\n   {}\n   {}\n",
                i + 1,
                h.title,
                if h.when.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", h.when)
                },
                h.url,
                h.about
                    .chars()
                    .take(super::search::ABOUT)
                    .collect::<String>()
            ));
        }
        Ok(out)
    }

    // ------------------------------------------------------------------------------------------- files
    /// a picture out of HTML and CSS; with the file itself, if it was asked for
    async fn make_picture(
        &self,
        room: &str,
        name: &str,
        html: &str,
        shape: &str,
        file: bool,
    ) -> Result<String, String> {
        if !html.contains('<') {
            return Err("html-nya kosong. Tulis halaman lengkap dengan <style>".into());
        }
        let (w, h) = match shape {
            "tegak" => (1080, 1620),
            "lebar" => (1600, 900),
            _ => (1080, 1080),
        };
        let name: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " -_".contains(c) {
                    c
                } else {
                    ' '
                }
            })
            .take(60)
            .collect();
        let name = match name.trim() {
            "" => "gambar",
            n => n,
        };
        let (b, own) = (
            self.painter.clone(),
            self.with(|d| d.settings.browser.clone()),
        );
        let page = html.to_string();
        let p = tokio::task::spawn_blocking(move || {
            let r = b.paint(&own, &page, w, h);
            b.close();
            r
        })
        .await
        .map_err(|e| e.to_string())??;
        // PNG says its size itself
        let at = |i: usize| {
            p.get(i..i + 4)
                .map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()))
        };
        let info = json!({"mimetype": "image/png", "size": p.len(), "w": at(16), "h": at(20)});
        let mut send = vec![(format!("{name}.png"), "image/png", "m.image", info, p)];
        if file {
            let b = html.as_bytes().to_vec();
            let info = json!({"mimetype": "text/html", "size": b.len()});
            send.push((format!("{name}.html"), "text/html", "m.file", info, b));
        }
        for (f, mime, kind, info, b) in send {
            let mxc = self.mx.upload(&self.bot(), &f, mime, b).await?;
            self.mx
                .send(
                    &self.bot(),
                    room,
                    "m.room.message",
                    &crate::util::random_token(12),
                    json!({"msgtype": kind, "body": f, "filename": f, "url": mxc, "info": info, OWN: {"text": false}}),
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(format!(
            "Gambarnya{} sudah dikirim ke chat ini.",
            if file { " dan file HTML-nya" } else { "" }
        ))
    }

    pub(super) async fn make_file(
        &self,
        room: &str,
        kind: &str,
        name: &str,
        md: &str,
    ) -> Result<String, String> {
        let (file, mime, b) = docs::make(kind, name, md)?;
        let size = b.len();
        let mxc = self.mx.upload(&self.bot(), &file, mime, b).await?;
        self.mx
            .send(
                &self.bot(),
                room,
                "m.room.message",
                &crate::util::random_token(12),
                json!({"msgtype": "m.file", "body": file, "filename": file, "url": mxc, "info": {"mimetype": mime, "size": size}, OWN: {"text": false}}),
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(format!("File {file} sudah dikirim ke chat ini."))
    }
}

/// is this an address on the open internet? Not this PC, and not something at home: a page or a message could ask for it
pub(super) fn open_to_all(host: &str, port: u16) -> bool {
    let Ok(l) = (host, port).to_socket_addrs() else {
        return false;
    };
    let mut any = false;
    for a in l {
        any = true;
        let bad = match a.ip().to_canonical() {
            IpAddr::V4(v) => {
                let o = v.octets();
                v.is_private()
                    || v.is_loopback()
                    || v.is_link_local()
                    || v.is_unspecified()
                    || v.is_multicast()
                    || v.is_broadcast()
                    || o[0] == 100 && (64..128).contains(&o[1])
                    || o[0] == 0
            }
            IpAddr::V6(v) => {
                v.is_loopback()
                    || v.is_unspecified()
                    || v.is_multicast()
                    || (v.segments()[0] & 0xfe00) == 0xfc00
                    || (v.segments()[0] & 0xffc0) == 0xfe80
            }
        };
        if bad {
            return false;
        }
    }
    any
}

pub(super) fn host_of(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let port = match scheme {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    if let Some(h) = host.strip_prefix('[') {
        return Some((h.split(']').next()?.into(), port));
    }
    match host.split_once(':') {
        Some((h, p)) => Some((h.into(), p.parse().ok()?)),
        None => Some((host.into(), port)),
    }
}

/// where a short address leads, without opening the page
pub fn leads_to(url: &str) -> Option<String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(true)
        .timeout(Duration::from_secs(12))
        .build();
    let mut url = url.to_string();
    for _ in 0..4 {
        let (host, port) = host_of(&url)?;
        if std::env::var_os("HTTPS_PROXY").is_none() && !open_to_all(&host, port) {
            return None;
        }
        let r = agent.get(&url).call().ok()?;
        match r.header("location") {
            Some(to) if (300..400).contains(&r.status()) => url = join(&url, to),
            _ => break,
        }
    }
    Some(url)
}

fn open_page(url: &str) -> Result<String, String> {
    let mut url = url.trim().to_string();
    if !url.contains("://") {
        url = format!("https://{url}");
    }
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(true)
        .timeout(Duration::from_secs(30))
        .build();
    for _ in 0..6 {
        let (host, port) = host_of(&url).ok_or("alamatnya tidak benar")?;
        // behind a proxy the name is looked up there
        if std::env::var_os("HTTPS_PROXY").is_none() && !open_to_all(&host, port) {
            return Err("alamat ini bukan halaman di internet".into());
        }
        let r = match agent
            .get(&url)
            .set("user-agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0.0.0 Safari/537.36")
            .set("accept-language", "id,en;q=0.8")
            .call()
        {
            Ok(r) => r,
            Err(ureq::Error::Status(c, _)) => return Err(format!("halamannya menjawab {c}")),
            Err(e) => return Err(e.to_string()),
        };
        if (300..400).contains(&r.status()) {
            let to = r
                .header("location")
                .ok_or("halamannya pindah tanpa alamat baru")?;
            url = join(&url, to);
            continue;
        }
        let kind = r.content_type().to_string();
        let mut b = vec![];
        r.into_reader()
            .take(8 << 20)
            .read_to_end(&mut b)
            .map_err(|e| e.to_string())?;
        let name = if kind.contains("pdf") {
            "a.pdf"
        } else if kind.contains("html") || kind.contains("xml") {
            "a.html"
        } else {
            "a.txt"
        };
        let head = if name == "a.html" {
            let t = String::from_utf8_lossy(&b);
            t.split_once("<title")
                .and_then(|t| t.1.split_once('>'))
                .and_then(|t| t.1.split_once('<'))
                .map(|t| format!("Judul: {}\n", t.0.trim()))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let text = docs::read(name, &b, 40_000)?;
        // menus and footers are many short lines; what is worth reading is longer
        let good: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| l.chars().count() > 45 || l.contains("Rp") || l.starts_with('|'))
            .collect();
        let text = if name == "a.html" && good.iter().map(|l| l.len()).sum::<usize>() > 1200 {
            good.join("\n")
        } else {
            text
        };
        return Ok(format!("{head}Alamat: {url}\n{text}"));
    }
    Err("halamannya terus pindah".into())
}

pub(super) fn join(base: &str, to: &str) -> String {
    if to.contains("://") {
        return to.into();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    let host = rest.split('/').next().unwrap_or("");
    if let Some(t) = to.strip_prefix("//") {
        return format!("{scheme}://{t}");
    }
    if to.starts_with('/') {
        return format!("{scheme}://{host}{to}");
    }
    let dir = base.split(['?', '#']).next().unwrap_or(base);
    let dir = dir.rsplit_once('/').map_or(dir, |d| d.0);
    format!("{dir}/{to}")
}

// ------------------------------------------------------------------------------------------- counting
/// sums as people and models write them: 17,5% * 48.250.000, (3+4)^2, akar(2), 15% dari 200000
pub fn count(s: &str) -> Result<f64, String> {
    let mut t = s
        .to_lowercase()
        .replace("rp", "")
        .replace(['×', 'x'], "*")
        .replace(['÷', ':'], "/")
        .replace("**", "^")
        .replace(" dari ", " * ")
        .replace(" of ", " * ")
        .replace("sqrt", "akar");
    if let Some((_, r)) = t.split_once('=') {
        // "hasil = 3*4"
        t = r.to_string();
    }
    let c: Vec<char> = t.chars().filter(|c| !c.is_whitespace()).collect();
    let mut p = Sum { c, i: 0 };
    let v = p.plus()?;
    if p.i < p.c.len() {
        return Err(format!(
            "tidak mengerti \"{}\"",
            p.c[p.i..].iter().collect::<String>()
        ));
    }
    if v.is_finite() {
        Ok(v)
    } else {
        Err("hasilnya tidak terhingga".into())
    }
}

struct Sum {
    c: Vec<char>,
    i: usize,
}

impl Sum {
    fn at(&self) -> char {
        self.c.get(self.i).copied().unwrap_or('\0')
    }

    fn plus(&mut self) -> Result<f64, String> {
        let mut v = self.times()?;
        while matches!(self.at(), '+' | '-' | '−') {
            let op = self.at();
            self.i += 1;
            let from = self.i;
            let w = self.times()?;
            // 200000 + 10%: ten percent of what is before
            let pct = self.c[from..self.i].last() == Some(&'%')
                && !self.c[from..self.i - 1]
                    .iter()
                    .any(|c| "+-*/^(".contains(*c));
            let w = if pct { v * w } else { w };
            v = if op == '+' { v + w } else { v - w };
        }
        Ok(v)
    }

    fn times(&mut self) -> Result<f64, String> {
        let mut v = self.power()?;
        while matches!(self.at(), '*' | '/') {
            let op = self.at();
            self.i += 1;
            let w = self.power()?;
            v = if op == '*' { v * w } else { v / w };
        }
        Ok(v)
    }

    fn power(&mut self) -> Result<f64, String> {
        let v = self.sign()?;
        if self.at() == '^' {
            self.i += 1;
            return Ok(v.powf(self.power()?));
        }
        Ok(v)
    }

    fn sign(&mut self) -> Result<f64, String> {
        match self.at() {
            '-' | '−' => {
                self.i += 1;
                Ok(-self.sign()?)
            }
            '+' => {
                self.i += 1;
                self.sign()
            }
            _ => self.one(),
        }
    }

    fn one(&mut self) -> Result<f64, String> {
        let mut v = if self.at() == '(' {
            self.i += 1;
            let v = self.plus()?;
            if self.at() != ')' {
                return Err("kurungnya tidak ditutup".into());
            }
            self.i += 1;
            v
        } else if self.at().is_ascii_digit() || self.at() == '.' {
            let from = self.i;
            while self.at().is_ascii_digit() || matches!(self.at(), '.' | ',') {
                self.i += 1;
            }
            let n: String = self.c[from..self.i].iter().collect();
            let n = n.trim_end_matches([',', '.']);
            // Indonesian way first; a plain 0.05 or 1234.5 is taken as it is
            n.parse::<f64>()
                .ok()
                .filter(|_| {
                    let (a, b) = n.split_once('.').unwrap_or((n, ""));
                    b.len() != 3 || a.len() > 3 || a.starts_with('0')
                })
                .or_else(|| docs::number(n).map(|x| x.0))
                .ok_or(format!("{n} bukan angka"))?
        } else {
            let from = self.i;
            while self.at().is_alphabetic() {
                self.i += 1;
            }
            let w: String = self.c[from..self.i].iter().collect();
            match w.as_str() {
                "pi" => std::f64::consts::PI,
                "akar" | "abs" | "bulat" | "round" | "log" | "ln" => {
                    let x = self.one()?;
                    match w.as_str() {
                        "akar" => x.sqrt(),
                        "abs" => x.abs(),
                        "log" => x.log10(),
                        "ln" => x.ln(),
                        _ => x.round(),
                    }
                }
                _ => {
                    return Err(format!(
                        "tidak mengerti \"{}\"",
                        if w.is_empty() {
                            self.at().to_string()
                        } else {
                            w
                        }
                    ))
                }
            }
        };
        while self.at() == '%' {
            self.i += 1;
            v /= 100.0;
        }
        for (w, by) in [
            ("ribu", 1e3),
            ("rb", 1e3),
            ("juta", 1e6),
            ("jt", 1e6),
            ("miliar", 1e9),
            ("triliun", 1e12),
        ] {
            let l: Vec<char> = w.chars().collect();
            if self.c[self.i.min(self.c.len())..].starts_with(&l) {
                self.i += l.len();
                v *= by;
                break;
            }
        }
        Ok(v)
    }
}

/// 8443750 > "8.443.750"; 0.1 + 0.2 > "0,3"
pub fn number(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    let s = format!("{:.6}", r.abs());
    let (a, b) = s.split_once('.').unwrap_or((&s, ""));
    let mut whole = String::new();
    for (i, c) in a.chars().enumerate() {
        if i > 0 && (a.len() - i) % 3 == 0 {
            whole.push('.');
        }
        whole.push(c);
    }
    let b = b.trim_end_matches('0');
    format!(
        "{}{whole}{}",
        if r < 0.0 { "-" } else { "" },
        if b.is_empty() {
            String::new()
        } else {
            format!(",{b}")
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_meant() {
        assert_eq!(name_in("chat wa pak andi"), (vec!["andi"], "WhatsApp"));
        assert_eq!(name_in("grup alumni ui"), (vec!["alumni", "ui"], ""));
        assert_eq!(name_in("dm rina"), (vec!["rina"], "Instagram"));
        assert!(called("andi", "pak andi (maju jaya)") && called("and", "pak andi"));
        assert!(called("ui", "alumni ui 2015") && !called("ui", "suite kerja"));
        assert!(!called("an", "rina andriani") && called("jaya", "cv jayabaya"));
    }

    #[test]
    fn whose_chat_and_what_in_it() {
        let is = |w: &str| ["andi", "sinta"].contains(&w.to_lowercase().as_str());
        assert_eq!(whose("Pak Andi rapat", is), (vec!["Andi"], vec!["rapat"]));
        assert_eq!(
            whose("chat wa Sinta, kado natal", is),
            (vec!["Sinta"], vec!["kado", "natal"])
        );
        assert_eq!(whose("rapat", is), (vec![], vec!["rapat"]));
        assert_eq!(whose("Pak Andi", is), (vec!["Andi"], vec![]));
    }

    #[test]
    fn sums() {
        for (s, want) in [
            ("17,5% * 48.250.000", "8.443.750"),
            ("(12500*3)*1.11", "41.625"),
            ("(487.500-200.000)/2", "143.750"),
            ("0.1+0.2", "0,3"),
            ("2^10", "1.024"),
            ("akar(2)", "1,414214"),
            ("15% dari 200000", "30.000"),
            ("200000 + 10%", "220.000"),
            ("Rp 45 juta / 12", "3.750.000"),
            ("-3 + 5 x 2", "7"),
            ("1.5*2", "3"),
            ("100/3", "33,333333"),
        ] {
            assert_eq!(count(s).map(number).as_deref(), Ok(want), "{s}");
        }
        for s in ["", "halo", "1/0", "(1+2", "rm -rf"] {
            assert!(count(s).is_err(), "{s}");
        }
    }

    #[test]
    fn only_the_open_internet() {
        for h in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "100.100.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "::1",
            "fd7a:115c:a1e0::1",
        ] {
            assert!(!open_to_all(h, 80), "{h}");
        }
        assert!(open_to_all("1.1.1.1", 443));
        assert_eq!(
            host_of("https://a@b.id:8443/x?y"),
            Some(("b.id".into(), 8443))
        );
        assert_eq!(host_of("file:///etc/passwd"), None);
        assert_eq!(join("https://a.id/b/c?d=1", "e"), "https://a.id/b/e");
        assert_eq!(join("https://a.id/b/c", "/e"), "https://a.id/e");
    }

    #[test]
    fn the_tools_are_well_formed() {
        let v: Value = serde_json::from_str(TOOLS).unwrap();
        let names: Vec<&str> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap())
            .collect();
        for n in PRIVATE.iter().chain(OUTSIDE) {
            assert!(names.contains(n), "{n}");
        }
    }
}
