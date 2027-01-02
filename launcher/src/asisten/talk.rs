//! Talking with the person. Short orders are done at once (orders.rs); anything else goes to the model with what was
//! said before. It answers, or reaches for a tool first, and the answer grows in the chat while it is written.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hyper::Method;
use regex_lite::Regex;
use serde_json::{json, Value};

use super::browser::Password;
use super::dates::{self, At};
use super::engine::Phase;
use super::lists::{Change, Item, Kind, Online, Source};
use super::llm::{self, Bit, Call, Mind, Said};
use super::orders::{self, Order};
use super::read::{self, Batch, Line};
use super::tools::{doing, OUTSIDE, PRIVATE, TOOLS};
use super::{docs, page, text_of, Asisten, OWN};
use crate::email::matrix::{enc, As};

const RULES: &str = include_str!("bicara.txt");
const SECRET: &str = "- Obrolan ini rahasia: tidak ada internet, dan tidak ada yang diingat dari sini. Kalau butuh internet, katakan bahwa mode rahasia sedang menyala.\n";
/// who made this program, and what else: only told where it is asked about
const MAKER: &str = include_str!("pembuat.txt");

fn asks_who_made_it(asked: &str) -> bool {
    static MADE: OnceLock<Regex> = OnceLock::new();
    MADE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:dedy|hauten|wrappli|homesuite|vh\s*suite|vh\s*ai|vhai)\b|\b(?:siapa|sapa|who)\b.{0,30}\b(?:buat|bikin|cipta|ciptakan|kembangkan|pembuat|pencipta|pengembang|developer|made|created|built)\w*.{0,25}\b(?:kamu|kau|anda|you|asisten|aplikasi\s+ini|program\s+ini)\b|\b(?:pembuat|pencipta|pengembang)(?:mu|\s+kamu|\s+anda)\b")
            .unwrap()
    })
    .is_match(asked)
}

const NOT_KNOWN: &str = "- Di obrolan ini kamu tidak tahu apa-apa tentang jadwal, chat, atau ingatan tentang {nama}. Kalau ia menanyakannya, sarankan bertanya di obrolan yang memakai AI di laptopnya sendiri (ketik /lokal).\n";

/// a file in a message
#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub mxc: String,
    pub name: String,
    /// "gambar", "file", "suara", "video"
    pub kind: &'static str,
    /// bytes, as the sender's app says
    pub size: u64,
}

/// something that was said in a talk
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Turn {
    /// by the assistant
    pub mine: bool,
    pub text: String,
    pub files: Vec<File>,
}

pub fn file_in(c: &Value) -> Option<File> {
    let kind = match c["msgtype"].as_str()? {
        "m.image" => "gambar",
        "m.file" => "file",
        "m.audio" => "suara",
        "m.video" => "video",
        _ => return None,
    };
    Some(File {
        mxc: c["url"].as_str()?.into(),
        name: c["filename"]
            .as_str()
            .or(c["body"].as_str())
            .unwrap_or("")
            .into(),
        kind,
        size: c["info"]["size"].as_u64().unwrap_or(0),
    })
}

/// spoken into the microphone, and not a recording that was sent as a file
fn is_voice(c: &Value) -> bool {
    c["msgtype"] == "m.audio" && c.get("org.matrix.msc3245.voice").is_some()
}

/// The talk so far, out of a chat's events (the newest first): the oldest first, and never the same one twice in a row,
/// which some models do not take.
///
/// `knows`: may what is asked now know the person's notes? If not, neither may it see the lists of them.
pub fn turns(
    events: &[Value],
    bot: &str,
    owner: &str,
    knows: bool,
    name: &dyn Fn(&str) -> String,
) -> Vec<Turn> {
    let mut out: Vec<Turn> = vec![];
    for t in messages(events, bot, owner, knows, name) {
        match out.last_mut() {
            Some(o) if o.mine == t.mine => {
                o.text.push('\n');
                o.text.push_str(&t.text);
                o.files.extend(t.files);
            }
            None if t.mine => {}
            _ => out.push(t),
        }
    }
    out
}

/// each message by itself, the oldest first
fn messages(
    events: &[Value],
    bot: &str,
    owner: &str,
    knows: bool,
    name: &dyn Fn(&str) -> String,
) -> Vec<Turn> {
    let mut edits: HashMap<&str, &Value> = HashMap::new();
    // what was heard in a voice message stands in the assistant's note under it
    let mut heard: HashMap<&str, &str> = HashMap::new();
    // and what was done at once, without the model
    let mut settled: Vec<&str> = vec![];
    let mut l: Vec<Turn> = vec![];
    for e in events {
        if e["type"] != "m.room.message" {
            continue;
        }
        let c = &e["content"];
        let of = &c["m.relates_to"];
        if of["rel_type"] == "m.replace" {
            if let Some(id) = of["event_id"].as_str() {
                // the newest change comes first
                edits.entry(id).or_insert(&c["m.new_content"]);
            }
            continue;
        }
        let c = edits
            .get(e["event_id"].as_str().unwrap_or(""))
            .copied()
            .unwrap_or(c);
        let who = e["sender"].as_str().unwrap_or("");
        if who == bot {
            let own = &c[OWN];
            if own["new"] == true {
                break;
            }
            if let (Some(id), Some(w)) = (own["heard"].as_str(), own["words"].as_str()) {
                heard.insert(id, w);
            }
            settled.extend(own["did"].as_str());
            if let Some(t) = own["notes"].as_str() {
                if knows {
                    l.push(Turn {
                        mine: true,
                        text: t.into(),
                        files: vec![],
                    });
                } else {
                    settled.extend(own["asked"].as_str());
                }
                continue;
            }
            let text = match &own["text"] {
                Value::String(t) => t.clone(),
                Value::Bool(false) => continue,
                _ => c["body"].as_str().unwrap_or("").to_string(),
            };
            if !text.trim().is_empty() {
                l.push(Turn {
                    mine: true,
                    text,
                    files: vec![],
                });
            }
            continue;
        }
        let Some(mut text) = text_of(c) else { continue };
        if e["event_id"].as_str().is_some_and(|i| settled.contains(&i)) {
            continue;
        }
        let mut file = file_in(c);
        if let Some(w) = heard.get(e["event_id"].as_str().unwrap_or("")) {
            text = if is_voice(c) {
                w.to_string()
            } else {
                format!("[rekaman suara: {w}]")
            };
            file = None;
        }
        let now = At::ms(e["origin_server_ts"].as_i64().unwrap_or(0));
        // what was an order is done, and not part of the talk
        if who == owner
            && !matches!(
                orders::read(&text, now),
                None | Some(
                    Order::Note(_)
                        | Order::Done(_)
                        | Order::Cancel(_)
                        | Order::Move(..)
                        | Order::List(..)
                )
            )
        {
            continue;
        }
        let when = format!("[{} {}]", dates::short(now.day), now.clock());
        l.push(Turn {
            mine: false,
            text: if who == owner {
                format!("{when} {text}")
            } else {
                format!("{when} {}: {text}", name(who))
            },
            files: file.into_iter().collect(),
        });
    }
    l.reverse();
    l
}

/// about how many tokens a text is, rather too many than too few
fn tokens(v: &Value) -> usize {
    match v {
        Value::String(s) if s.starts_with("data:") => 800,
        Value::String(s) => s.len() * 10 / 29 + 1,
        Value::Array(l) => l.iter().map(tokens).sum::<usize>() + 4,
        Value::Object(o) => o.values().map(tokens).sum::<usize>() + 4,
        _ => 1,
    }
}

/// makes a talk short enough: old results of tools first, then what was said long ago
fn fit(msgs: &mut Vec<Value>, most: usize) {
    let all = |m: &[Value]| m.iter().map(tokens).sum::<usize>();
    let last = msgs.len().saturating_sub(1);
    for i in 0..last {
        if all(msgs) <= most {
            return;
        }
        if msgs[i]["role"] == "tool" {
            let t = docs::cut(msgs[i]["content"].as_str().unwrap_or(""), 600);
            msgs[i]["content"] = json!(t);
        }
    }
    forget_old(msgs, most);
    // one message too long by itself (a document): its middle goes
    if all(msgs) > most {
        let over = (all(msgs) - most) * 3;
        if let Some(m) = msgs.last_mut() {
            if let Some(t) = m["content"].as_str().map(str::to_string) {
                m["content"] = json!(docs::cut(&t, t.len().saturating_sub(over).max(2000)));
            }
        }
    }
}

/// the oldest of a talk goes, until the rest takes no more than this
fn forget_old(msgs: &mut Vec<Value>, most: usize) {
    while msgs.iter().map(tokens).sum::<usize>() > most && msgs.len() > 3 {
        // the first pair after the rules; what follows must begin with the person again
        msgs.remove(1);
        while msgs.len() > 2 && msgs[1]["role"] != "user" {
            msgs.remove(1);
        }
    }
}

/// A talk that got too long loses its older half at once and begins there from then on (`begin`). One message less with
/// each question would have the model read all of it again each time.
fn keep_from(msgs: &mut Vec<Value>, most: usize, begin: &mut Option<String>) {
    // (its time stands in front: no two are the same)
    let mark = |m: &Value| -> String { words_of(m).chars().take(80).collect() };
    let first = begin.as_ref().and_then(|b| {
        (1..msgs.len()).find(|i| msgs[*i]["role"] == "user" && mark(&msgs[*i]) == *b)
    });
    if let Some(i) = first {
        msgs.drain(1..i);
    }
    let rules = msgs.first().map_or(0, tokens);
    if msgs.iter().map(tokens).sum::<usize>() > most {
        forget_old(msgs, rules + most.saturating_sub(rules) * 11 / 20);
        *begin = msgs.get(1).map(mark);
    } else if first.is_none() {
        *begin = None;
    }
}

/// a call that a model wrote as text: hitung(rumus="2*3"), {"name": "cari_web", "arguments": {...}}
pub fn call_in(text: &str, tools: &[Value]) -> Option<Call> {
    let t = text.trim().trim_matches('`').trim();
    let t = t
        .strip_prefix("json")
        .or(t.strip_prefix("tool_code"))
        .or(t.strip_prefix("python"))
        .unwrap_or(t)
        .trim();
    let known = |n: &str| {
        let n = n.to_lowercase();
        tools
            .iter()
            .find(|t| t["function"]["name"].as_str() == Some(n.as_str()))
            .map(|t| (n.clone(), &t["function"]["parameters"]))
    };
    if t.starts_with('{') {
        let v = llm::object_in(t)?;
        let v = if v["function"].is_object() {
            v["function"].clone()
        } else {
            v
        };
        let (name, _) = known(v["name"].as_str()?)?;
        let args = match &v["arguments"] {
            Value::String(s) => serde_json::from_str(s).ok()?,
            Value::Null => v["parameters"].clone(),
            a => a.clone(),
        };
        return Some(Call {
            id: "teks".into(),
            name,
            args,
        });
    }
    static FN: OnceLock<Regex> = OnceLock::new();
    static ARG: OnceLock<Regex> = OnceLock::new();
    // hitung(rumus="2*3"), call:cari_web{kata:<|"|>harga emas<|"|>}, also behind a sentence
    let c = FN
        .get_or_init(|| {
            Regex::new(
                r"(?s)(?:^|\n)\s*(?:print\(|call:)?([A-Za-z_]{4,20})\s*[({](.*)[)}]\s*;?[\s`]*$",
            )
            .unwrap()
        })
        .captures(t)?;
    let (name, params) = known(&c[1])?;
    let inside = c[2].trim();
    let mut args = serde_json::Map::new();
    for a in ARG
        .get_or_init(|| {
            Regex::new(
                r#"(?s)"?([a-z_]+)"?\s*[=:]\s*(?:<\|"\|>(.*?)<\|"\|>|"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|([^,()"'<]+))"#,
            )
            .unwrap()
        })
        .captures_iter(inside)
    {
        if params["properties"][&a[1]].is_object() {
            let v = (2..6).find_map(|i| a.get(i)).map_or("", |v| v.as_str());
            args.insert(
                a[1].into(),
                json!(v.trim().replace("\\n", "\n").replace("\\\"", "\"")),
            );
        }
    }
    if args.is_empty() && !inside.is_empty() {
        // only the words: they are what it needs most
        let first = params["required"][0].as_str()?;
        args.insert(first.into(), json!(inside.trim_matches(['"', '\'']).trim()));
    }
    Some(Call {
        id: "teks".into(),
        name,
        args: Value::Object(args),
    })
}

/// does this beginning look like such a call? Then it is not shown
fn may_be_call(text: &str) -> bool {
    let t = text.trim_start().trim_start_matches('`');
    if t.starts_with("{\"") || t.starts_with("{ \"") || t == "{" {
        return true;
    }
    let word: String = t
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '_')
        .collect();
    let rest = &t[word.len()..];
    word.contains('_') && (rest.is_empty() || rest.starts_with(['(', '{']))
        || ["hitung", "catat", "ingat", "lupakan"].contains(&word.to_lowercase().as_str())
            && rest.starts_with(['(', '{'])
        || t.starts_with("call:")
}

/// What a model says, ready to be shown: without the time in front that it copies from the person's messages; and a call
/// that it wrote as text is a call.
pub fn settle(said: &mut Said, tools: &[Value]) {
    if said.calls.is_empty() {
        if let Some(c) = call_in(&said.text, tools) {
            said.text.clear();
            said.calls.push(c);
        }
    }
    said.text = without_times(&said.text);
}

pub(super) fn without_times(t: &str) -> String {
    static AT: OnceLock<Regex> = OnceLock::new();
    AT.get_or_init(|| {
        Regex::new(r"(?m)^\[(?:[A-Z][a-z]{2} \d{1,2} [A-Z][a-z]{2} |\d{4}-\d\d-\d\d )?\d{1,2}[:.]\d\d\][ :]*")
            .unwrap()
    })
    .replace_all(t, "")
    .trim()
    .to_string()
}

/// Is this about something that changes, so that no model knows it by itself? Small ones answer from what they learned
/// long ago all the same; they are told.
pub fn needs_the_web(text: &str) -> bool {
    static YES: OnceLock<Regex> = OnceLock::new();
    static NO: OnceLock<Regex> = OnceLock::new();
    let t = text.to_lowercase();
    // what stands in his own chats and notes is not on the internet
    let own = NO.get_or_init(|| {
        Regex::new(r"\b(?:lomba|beasiswa|tugas|wishlist|bilang|chat|pesan|pesannya|wa|whatsapp|email|imel|kata pak|kata bu|catatan|jadwalku|rapat|file|dokumen|lampiran|terjemahkan|tuliskan|buatkan|bikinin|buatin)\b|^\W*\[(?:foto|video|file|rekaman)").unwrap()
    });
    let yes = YES.get_or_init(|| {
        Regex::new(r"\b(?:harga|harganya|kurs|cuaca|cuacanya|berita|skor|klasemen|gempa|macet|terbaru|terkini)\b|\bsiapa\b.*\b(?:presiden|wapres|menteri|gubernur|wali ?kota|bupati|ceo|direktur|rektor|ketua|juara|pemenang|kapolri|panglima)\b|\b(?:presiden|menteri|gubernur|ceo|juara)\b.*\bsiapa\b|\b(?:jam buka|buka jam|kapan rilis|kapan tayang|versi berapa|cari di (?:internet|web|google)|googling|carikan|cariin)\b|\brekomendasi (?:tempat|resto|restoran|kafe|cafe|hotel|kuliner)\b").unwrap()
    });
    yes.is_match(&t) && !own.is_match(&t)
}

/// Is it about this PC, how it does or what runs on it?
pub fn about_the_pc(text: &str) -> bool {
    static PC: OnceLock<Regex> = OnceLock::new();
    static HOW: OnceLock<Regex> = OnceLock::new();
    let t = text.to_lowercase();
    PC.get_or_init(|| {
        Regex::new(r"\b(?:laptop|laptopku|laptopnya|pc|pcku|komputer|komputerku|windows|os)\b")
            .unwrap()
    })
    .is_match(&t)
        && HOW
            .get_or_init(|| {
                Regex::new(r"\b(?:lemot|lambat|lelet|berat|panas|kipas|boros|baterai|batre|batere|ram|memori|cpu|prosesor|disk|servis|service|services|layanan|startup|background|latar belakang|jalan sendiri|menyala sendiri|dimatikan|matikan|dimatiin|matiin|debloat|enteng|ringan|optimal|optimalkan|optimasi|performa|sehat|kencang|kenceng|spek|spesifikasi|driver|driverku|vga|gpu|kartu grafis|antivirus|virus|defender|malware|aman|koneksi|bocor|ssd|hdd)\b").unwrap()
            })
            .is_match(&t)
}

/// the text of a message, without its pictures
fn words_of(m: &Value) -> String {
    match m["content"].as_array() {
        Some(l) => l.iter().filter_map(|p| p["text"].as_str()).collect(),
        None => m["content"].as_str().unwrap_or("").to_string(),
    }
}

/// Is there next to nothing on this page?
fn thin(got: &str) -> bool {
    got.starts_with("Gagal")
        || got
            .lines()
            .filter(|l| !l.starts_with("Judul:") && !l.starts_with("Alamat:"))
            .map(|l| l.trim().chars().count())
            .sum::<usize>()
            < 200
}

fn has(tools: &[Value], n: &str) -> bool {
    tools.iter().any(|t| t["function"]["name"] == n)
}

/// is this very address in the text, or the beginning of one there?
fn linked(url: &str, text: &str) -> bool {
    let u = bare_address(url);
    text.match_indices(&u).any(|(i, _)| {
        let c = text[..i].chars().next_back();
        let next = text[i + u.len()..].chars().next();
        (!c.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '.')
            || text[..i].ends_with("www."))
            && !next.is_some_and(|c| c.is_alphanumeric() || "-_%=.".contains(c) && c != '.')
    })
}

/// An answer without the addresses that the model made up, and those. `known`: all that it can have them from, in small
/// letters. What stands in code is left alone.
pub fn without_made_up(said: &str, known: &str) -> (String, Vec<String>) {
    static LINK: OnceLock<Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| {
        Regex::new(r#"\[([^\]\n]*)\]\((https?://[^\s)]+)\)|https?://[^\s<>()\[\]"'`*]+"#).unwrap()
    });
    let mut gone: Vec<String> = vec![];
    let parts: Vec<String> = said
        .split("```")
        .enumerate()
        .map(|(i, part)| {
            if i % 2 == 1 {
                return part.to_string();
            }
            link.replace_all(part, |c: &regex_lite::Captures| {
                let all = &c[0];
                let bare = all.trim_end_matches(['.', ',', ';', ':', '!', '?']);
                let url = c.get(2).map_or(bare, |u| u.as_str());
                if url.starts_with(super::page::HERE) || linked(url, known) {
                    return all.to_string();
                }
                if !gone.iter().any(|g| g == url) {
                    gone.push(url.to_string());
                }
                match c.get(1).map(|l| l.as_str()) {
                    Some(l) if !l.contains("://") => l.to_string(),
                    _ => format!(
                        "(tautan dihapus){}",
                        if c.get(2).is_some() {
                            ""
                        } else {
                            &all[bare.len()..]
                        }
                    ),
                }
            })
            .into_owned()
        })
        .collect();
    (parts.join("```"), gone)
}

/// what the browser showed before is not looked at again: its first lines are enough
fn forget_pages(msgs: &mut [Value]) {
    for m in msgs
        .iter_mut()
        .filter(|m| m["role"] == "tool" && m["name"] == "browser")
    {
        let t = m["content"].as_str().unwrap_or("");
        if t.chars().count() > 400 {
            let head: Vec<&str> = t.lines().take(3).collect();
            m["content"] = json!(format!("{}\n(isinya sudah berganti)", head.join("\n")));
        }
    }
}

/// "https://www.Detik.com/a/" > "detik.com/a"
fn bare_address(url: &str) -> String {
    let u = url.trim().to_lowercase();
    let u = u.split_once("://").map_or(u.as_str(), |x| x.1);
    let u = u.split('#').next().unwrap_or(u);
    u.trim_start_matches("www.")
        .trim_end_matches('/')
        .to_string()
}

/// Does this address stand in a text, on its own and not as a part of another word?
fn named_in(url: &str, text: &str) -> bool {
    let (u, t) = (bare_address(url), text.to_lowercase());
    u.contains('.')
        && t.match_indices(&u).any(|(i, _)| {
            let c = t[..i].chars().next_back();
            // "www." stands in front of it, or the "//" of its scheme
            !c.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '.')
                || t[..i].ends_with("www.")
        })
}

/// said behind the person's words
fn add(msg: Option<&mut Value>, more: &str) {
    let Some(m) = msg else { return };
    let at = if m["content"].is_array() {
        &mut m["content"][0]["text"]
    } else {
        &mut m["content"]
    };
    if let Some(t) = at.as_str() {
        *at = json!(format!("{t}{more}"));
    }
}

/// tools that change nothing
pub const LOOKS: &[&str] = &[
    "lihat_catatan",
    "cari_chat",
    "baca_chat",
    "cari_web",
    "buka_halaman",
    "hitung",
    "periksa_laptop",
    "berita",
    "tanya_ai_online",
    "pakai_skill",
    "layanan",
    "cari_gambar",
    "cari_dokumen",
];

pub const NOT_DONE: &str = "[Pesan sistem, bukan dari pemilik: kamu belum memanggil alat apa pun, jadi itu belum terjadi. Kalau ia memang memintanya, panggil alatnya sekarang. Kalau tidak, tulis ulang jawabanmu dengan benar.]";
pub const ONLY_SAID: &str = "[Pesan sistem, bukan dari pemilik: kamu baru menulis apa yang akan dilakukan, tapi belum melakukannya. Jangan bertanya dulu: panggil alatnya sekarang. Kalau memang tidak perlu alat, tulis jawabannya langsung.]";
pub const NOT_ORDERED: &str = "[Pesan sistem, bukan dari pemilik: di halaman itu belum ada tombol kirim, pesan, atau daftar yang ditekan, jadi itu belum terjadi. Lanjutkan dengan alat browser sampai tombolnya ditekan, atau katakan dengan jujur bahwa belum selesai dan kenapa.]";
/// a password that stands among other things on a page is no reason to stop
pub const NO_SIGN_IN: &str = "[Pesan sistem, bukan dari pemilik: halaman itu tidak minta masuk. Lewati isian kata sandinya dan lanjutkan dengan alat browser: isi yang lain, lalu tekan tombolnya. Pemilik ditanya dulu secara otomatis.]";
/// what it was told is still to be filled in, it hands on to the person
pub const FILL_IT: &str = "[Pesan sistem, bukan dari pemilik: kamu yang mengisi halaman itu, bukan pemilik. Isi sekarang dengan alat browser dari permintaannya, lalu tekan tombolnya. Hanya kalau datanya memang tidak ia sebut: tanyakan data itu saja.]";
pub const IN_PAPERS: &str =
    "\n[Petunjuk: panggil cari_dokumen sekarang, dengan kata kunci Indonesia dan Inggris.]";
/// what it says is nowhere in what it read, or it read nothing
pub const CHECK_IT: &str = "[Pesan sistem, bukan dari pemilik: jawabanmu menyebut fakta dari ingatanmu yang bisa salah. Periksa dulu: panggil cari_web sekarang, lalu jawab dari hasilnya.]";
pub const READ_NEWS: &str =
    "\n[Petunjuk: panggil berita sekarang; ia membaca RSS dan Reddit di PC ini.]";
pub const SHOW_IT: &str =
    "\n[Petunjuk: kamu bisa menampilkan gambar dari internet. Panggil cari_gambar sekarang.]";
pub const DRAW_IT: &str =
    "\n[Petunjuk: kamu bisa membuat gambar. Panggil buat_gambar dengan HTML-nya sekarang.]";
/// addresses that stand nowhere in what was read
pub const ASK_ONLINE: &str = "[Pesan sistem, bukan dari pemilik: kamu ragu, padahal ada AI online yang bisa membantu. Panggil tanya_ai_online dengan pertanyaan yang lengkap, lalu jawab dari hasilnya.]";
/// stands in what an online model brought from the web (helper::told), in small letters
const ONLINE_SAID: &str = "dicari di web oleh ";
pub const MADE_UP: &str =
    "[Pesan sistem, bukan dari pemilik: tautan ini kamu karang, tidak ada di hasil yang kamu baca:";
pub const NOTHING_FOUND: &str = "[Pesan sistem, bukan dari pemilik: pencariannya sedang gagal. Katakan begitu, dan bahwa bisa dicoba lagi nanti.";
/// for a model that falls silent once a tool has answered
pub const SAY_IT: &str = "[Pesan sistem, bukan dari pemilik: jawabanmu kosong. Tulis sekarang jawabannya untuk pemilik, dari hasil alat di atas. Kalau tidak ada hasilnya, katakan begitu.]";
pub const LOOK_AT_IT: &str =
    "\n[Petunjuk: kalau ini tentang laptop pemilik sendiri, panggil periksa_laptop dulu.]";
pub const FIND_IT: &str =
    "\n[Petunjuk: cari dulu di chat pemilik dengan cari_chat atau baca_chat, baru jawab dari isinya.]";
pub const READ_ALL: &str =
    "\n[Petunjuk: panggil baca_chat tanpa nama chat. Itu memberi daftar semua yang mengirim pesan; sebutkan semuanya.]";
pub const READ_MAIL: &str =
    "\n[Petunjuk: panggil baca_chat dengan chat \"email\" (hari ini kalau tanpa tanggal), lalu jawab dari isinya: yang penting dulu, promosi cukup disebut. Kalau ia minta jadwalnya dimasukkan, panggil catat untuk tiap jadwal sesudah membacanya.]";
pub const READ_IT: &str =
    "\n[Petunjuk: baca chat itu dengan baca_chat, cukup nama orangnya, lalu jawab dari isinya. Pesan terbaru ada di paling bawah, juga yang ditulis pemilik sendiri (Saya). Jangan minta kata kunci.]";
pub const SEE_THE_NOTES: &str =
    "\n[Petunjuk: lihat dulu catatan pemilik dengan lihat_catatan, baru jawab dari isinya.]";
pub const SEND_IT: &str =
    "\n[Petunjuk: panggil kirim_chat sekarang. Jangan bertanya dulu apakah isinya benar: pemilik otomatis ditanya sebelum terkirim.]";
pub const MAIL_IT: &str =
    "\n[Petunjuk: panggil kirim_email sekarang. Jangan bertanya dulu apakah isinya benar: pemilik otomatis ditanya sebelum terkirim.]";
pub const OPEN_IT: &str =
    "\n[Petunjuk: baca dulu halaman itu dengan buka_halaman, jangan menebak isinya.]";
pub const USE_IT: &str =
    "\n[Petunjuk: kerjakan ini dengan alat browser, mulai dengan aksi buka, lalu lanjut sampai selesai.]";
pub const LOOK_IT_UP: &str =
    "\n[Petunjuk: jawabannya bisa berubah, jadi panggil cari_web dulu, jangan jawab dari ingatan.]";

/// it can look on the web itself, and tells the person to
const LOOK_YOURSELF: &str = "[Pesan sistem, bukan dari pemilik: jangan menyuruh ia mencari sendiri di internet. Panggil cari_web sekarang, lalu jawab dari hasilnya.]";

/// "Saya sarankan untuk mencari informasi ini di internet."
pub fn sends_him_to_look(text: &str) -> bool {
    static IT: OnceLock<Regex> = OnceLock::new();
    text.chars().count() < 600
        && IT
            .get_or_init(|| {
                Regex::new(r"(?i)\b(?:sarankan|disarankan|coba|silakan|sebaiknya|bisa|perlu)\b[^.!?\n]{0,60}\b(?:cari|mencari\w*|cek|mengecek|periksa|memeriksa|telusuri|googling)\b[^.!?\n]{0,60}\b(?:internet|web|google|online|daring|mesin pencari)\b").unwrap()
            })
            .is_match(text)
}

/// Does it say that it did something? If no tool was called, that is not true.
pub fn claims(text: &str) -> bool {
    static DID: OnceLock<Regex> = OnceLock::new();
    // an explanation or a letter may say of anything that it is kept or changed
    text.chars().count() < 420
        && DID.get_or_init(|| {
            Regex::new(r"(?i)\b(?:sudah|udah|telah|berhasil|oke,?|baik,?|siap,?)\s+(?:saya\s+|aku\s+|ku\s*)?(?:di|ter|men?|ku)?(?:catat|ingat|simpan|hapus|ubah|pindah|tandai|jadwal|jadwalkan|perbarui|perbaharui|buatkan|kirimkan|batalkan)\w*\b|\b(?:tugas|jadwal|catatan|rapat|janji|pengingat|acara)\w*\b[^.?!\n]{0,80}\b(?:(?:sudah|udah)\s+(?:saya\s+|aku\s+)?(?:selesai|di\w+)|dibatalkan|diubah|dipindah|dipindahkan|dijadwalkan ulang|ditandai|dicatat|disimpan|dihapus|diperbarui)\b|^\W*(?:dibatalkan|diubah|dipindah|dipindahkan|ditandai|dicatat|disimpan|dihapus|diperbarui)\b").unwrap()
        })
        .is_match(text)
}

/// "Pesannya sudah saya kirim", where he asked for a message to be sent. In a letter that he asked for, it may stand.
pub fn says_sent(text: &str, asked: &str) -> bool {
    static ASK: OnceLock<Regex> = OnceLock::new();
    static SENT: OnceLock<Regex> = OnceLock::new();
    static ONLY: OnceLock<Regex> = OnceLock::new();
    let a = asked.to_lowercase();
    ASK.get_or_init(|| Regex::new(r"\b(?:kirim|balas|bales)\w*\b").unwrap())
        .is_match(&a)
        && !ONLY
            .get_or_init(|| {
                Regex::new(r"\b(?:tulis|buat|bikin|susun|draf|draft|rangkai)\w*\b").unwrap()
            })
            .is_match(&a)
        && SENT
            .get_or_init(|| {
                Regex::new(r"(?i)\b(?:sudah|udah|telah|berhasil)\s+(?:saya\s+|aku\s+)?(?:di|ter|me)?(?:kirim|ngirim|balas)\w*\b").unwrap()
            })
            .is_match(text)
}

/// the last thing that the assistant wrote and that is worth sending on
fn answer_in(l: &[Turn]) -> Option<String> {
    for t in l.iter().rev() {
        if !t.mine {
            if !t.files.is_empty() {
                return None;
            }
            continue;
        }
        let x = t.text.trim();
        if x.chars().count() >= 25 && !super::send::about_sending(x) {
            return Some(x.to_string());
        }
    }
    None
}

/// is this answer the message itself that was to be sent, and no question or excuse?
fn is_a_message(text: &str, asked: &str) -> bool {
    static NO: OnceLock<Regex> = OnceLock::new();
    let t = text.trim();
    t.chars().count() >= 40
        && !t.ends_with('?')
        && !says_sent(t, asked)
        && !super::send::about_sending(t)
        && !NO
            .get_or_init(|| {
                Regex::new(r"(?i)^\W*(?:maaf|mohon maaf,? (?:saya|aku)|saya (?:tidak|belum|akan)|aku (?:tidak|belum|akan)|belum|tidak (?:ada|bisa|ketemu)|sebentar)\b|\b(?:tidak|belum) (?:bisa|dapat) (?:saya |aku )?(?:di|me|mem)?(?:kirim|baca|buka|temukan)\w*|\bkirim_chat\b").unwrap()
            })
            .is_match(t)
}

/// the web page that a person names, "tokopedia.com" or a whole address
fn names_a_page(text: &str) -> bool {
    if !super::browser::home_addresses(text).is_empty() {
        return true;
    }
    static PAGE: OnceLock<Regex> = OnceLock::new();
    PAGE.get_or_init(|| {
        Regex::new(r"(?i)https?://\S|(?:^|[\s(])(?:[a-z0-9][a-z0-9-]*\.)+(?:com|net|org|id|io|ai|dev|app|me|info|xyz|shop|store|tv|gov|edu|co|sg|my|us|uk|jp|news|site|online|blog|cloud)(?:[/\s,?!.)]|$)").unwrap()
    })
    .is_match(text)
}

/// Is a page to be opened, and not only to be noted down? With what: the browser where something is to be done on it
fn about_a_page(a: &str) -> Option<&'static [&'static str]> {
    static NOTE: OnceLock<Regex> = OnceLock::new();
    static BROWSER: OnceLock<Regex> = OnceLock::new();
    static USE: OnceLock<Regex> = OnceLock::new();
    static OPEN: OnceLock<Regex> = OnceLock::new();
    let browser = BROWSER
        .get_or_init(|| {
            Regex::new(r"\b(?:pakai|pake|lewat|di|buka|bukain|bukakan)\s+(?:browser|chrome|brave|edge|firefox)\w*\b").unwrap()
        })
        .is_match(a);
    if !browser && !names_a_page(a)
        || NOTE
            .get_or_init(|| {
                Regex::new(r"\b(?:catat|catet|simpan|simpen|masukin|masukkan|tambahin|tambahkan|ingat|ingatkan|ingetin)\w*\b").unwrap()
            })
            .is_match(a)
    {
        return None;
    }
    let uses = USE
        .get_or_init(|| {
            Regex::new(r"(?:^\W*|,\s*|\b(?:terus|trus|lalu|dan|kemudian|tolong|coba|bantu)\s+)(?:pesan|pesankan|pesenin|beli|belikan|beliin|checkout|isi|isikan|isiin|klik|pencet|daftar|daftarkan|daftarin|login|masuk|pilih|pilihkan|pilihin|bayar|bayarin|booking)\b").unwrap()
        })
        .is_match(a);
    if browser || uses {
        return Some(&["browser"]);
    }
    (a.contains('?')
        || OPEN
            .get_or_init(|| {
                Regex::new(r"\b(?:buka|bukain|bukakan|cek|cekin|lihat|liat|lihatin|liatin|baca|bacain|bacakan|rangkum|rangkumin|ringkas|kunjungi|coba|isinya|beneran|penipuan|menurut|jelaskan|jelasin)\b").unwrap()
            })
            .is_match(a))
    .then_some(&["buka_halaman", "browser"])
}

/// Is it about what others wrote to the person, or the person to them?
fn about_a_chat(a: &str) -> bool {
    static SAID: OnceLock<Regex> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    SAID.get_or_init(|| {
        Regex::new(r"\b(?:bilang|ngomong|cerita|nulis|nanya|nanyain|minta|janji|kirim|ngirim|jawab|bales|balas)\s+(?:apa|gimana|kapan|berapa)\b|\b(?:lalu|kemarin|kemaren|semalam|tempo hari|terakhir)\b.*\b(?:di|ng|mem)?(?:bahas|bahasnya|omongin|obrolin)\s+apa\b|\b(?:di|ng|mem)?(?:bahas|omongin|obrolin)\s+apa\b.*\b(?:lalu|kemarin|kemaren|semalam|terakhir)\b|\bapa\s+(?:kata|jawaban|balasan)\b|\b(?:rangkum|rangkumin|rangkuman|ringkas|ringkasin|ringkasan|cari|cariin|carikan|cek|lihat|liat|baca)\b.*\b(?:chat|chatku|obrolan|percakapan|wa|whatsapp|dm|inbox|email|imel)\b").unwrap()
    })
    .is_match(a)
        // what to say to somebody, and this very talk
        && !NOT
            .get_or_init(|| {
                Regex::new(r"\b(?:harus|mesti|sebaiknya|enaknya|baiknya|perlu|mau)\s+(?:bilang|ngomong|nulis|jawab|bales|balas|minta|kirim)\b|\b(?:obrolan|chat|percakapan)\s+(?:ini|kita)\b").unwrap()
            })
            .is_match(a)
}

/// "apa chat terakhir dari Jeany?": no word to look for, the chat itself is read
fn about_the_last(a: &str) -> bool {
    static LAST: OnceLock<Regex> = OnceLock::new();
    LAST.get_or_init(|| {
        Regex::new(r"\b(?:chat|chatnya|pesan|pesannya|wa|whatsapp|dm|email|imel)\s+(?:\w+\s+){0,5}(?:terakhir|terakhirnya|terbaru|barusan)\b|\bbaca(?:in|kan)?\s+(?:isi\s+)?(?:chat|wa|whatsapp|dm)\b|\b(?:terakhir|terbaru|barusan)\s+(?:\w+\s+){0,2}(?:chat|bilang|ngomong|nulis|kirim|pesan|wa|email)\b").unwrap()
    })
    .is_match(a)
}

/// "rangkum email hari ini", "ada email penting?": all that came, and not those of one person
fn about_the_mail(a: &str) -> bool {
    static MAIL: OnceLock<Regex> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    MAIL.get_or_init(|| {
        Regex::new(r"\b(?:rangkum|rangkumin|ringkas|ringkasin|rangkuman|ringkasan|summary|cek|cekin|baca|bacain|bacakan|lihat|liat|ada|apa|masukkan|masukin|catat)\b.*\b(?:email|e-mail|imel|surel)\b").unwrap()
    })
    .is_match(a)
        && !NOT
            .get_or_init(|| Regex::new(r"\b(?:email|e-mail|imel|surel)\w*\s+(?:dari|sama)\b|@").unwrap())
            .is_match(a)
}

/// "siapa saja yang mengirimkan pesan ke saya hari ini?"
fn about_all_chats(a: &str) -> bool {
    static WHO: OnceLock<Regex> = OnceLock::new();
    WHO.get_or_init(|| {
        Regex::new(r"\b(?:siapa|sapa)\b.*\b(?:mengirim\w*|ngirim\w*|kirim\w*|nge?chat|chat|wa|dm|menghubungi|hubungi|ngehubungin|email)\b|\b(?:ada|apa)\s+(?:chat|pesan|wa|dm|email)\s+(?:baru|masuk)\b|\b(?:chat|pesan|wa|dm|email)\s+(?:yang\s+)?(?:masuk|baru)\b.*\b(?:hari ini|kemarin|tadi|apa|siapa)\b").unwrap()
    })
    .is_match(a)
}

/// Is it about a contest, a scholarship or a place that was noted? A small model looks for it on the internet otherwise,
/// and finds those of others.
fn about_the_notes(a: &str) -> bool {
    static NOTED: OnceLock<Regex> = OnceLock::new();
    static ASKS: OnceLock<Regex> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    NOTED
        .get_or_init(|| {
            Regex::new(r"\b(?:lomba|beasiswa|lowongan|hackathon|peluang|wishlist)(?:ku|nya)?\b").unwrap()
        })
        .is_match(a)
        && (a.contains('?')
            || ASKS
                .get_or_init(|| {
                    Regex::new(r"^\W*(?:apa|kapan|ada|mana|di ?mana|berapa|kamu|ingat|inget|lihat|liat|tampilkan|tunjukkan|sebutkan)\b").unwrap()
                })
                .is_match(a))
        // to be written down, looked for elsewhere, or a word of advice
        && !NOT
            .get_or_init(|| {
                Regex::new(r"\b(?:catat|catet|simpan|simpen|tambah\w*|masukkan|masukin|hapus\w*|ubah|ganti|batal\w*|pindah\w*|tandai\w*|buat\w*|bikin\w*|tulis\w*|terjemah\w*|translate|internet|web|google|googling|online|carikan|cariin|rekomendasi|terbaru|menurut\w*|cara|tips|strategi|supaya|biar)\b").unwrap()
            })
            .is_match(a)
}

/// A message was asked for and did not go out. Does this short answer belong to that? Then both together say what is to
/// be done.
fn goes_on(before: &str, now: &str) -> Option<String> {
    let short = now.split_whitespace().count() <= 14 && !now.contains('?');
    (short && !super::browse::no(now) && needs_tool(now).is_none())
        .then(|| format!("{before}\n{now}"))
}

/// the tools of which it takes one, or this cannot be done; the fitting one first
pub fn needs_tool(asked: &str) -> Option<&'static [&'static str]> {
    static DOC: OnceLock<Regex> = OnceLock::new();
    static DRAW: OnceLock<Regex> = OnceLock::new();
    static SUM: OnceLock<Regex> = OnceLock::new();
    static MAIL: OnceLock<Regex> = OnceLock::new();
    let a = asked.to_lowercase();
    if DOC
        .get_or_init(|| {
            Regex::new(r"\b(?:buat|buatkan|buatin|bikin|bikinin|bikinkan|susun|susunkan|ekspor|export|jadikan|jadiin)\b.*\b(?:word|docx?|pdf|excel|xlsx|spreadsheet|pptx?|powerpoint|presentasi|slide|slides)\b").unwrap()
        })
        .is_match(&a)
    {
        return Some(&["buat_dokumen"]);
    }
    if super::shown::wants_to_see(&a) {
        return Some(&["cari_gambar"]);
    }
    if DRAW
        .get_or_init(|| {
            Regex::new(r"\b(?:buat|buatkan|buatin|bikin|bikinin|bikinkan|gambar|gambarkan|gambarin|desain|desainkan)\b.*\b(?:gambar|poster|kartu|banner|spanduk|infografis|logo|stiker|undangan|html|screenshot|tangkapan layar)\b|^\W*(?:tolong\s+)?(?:gambarkan|gambarin)\b").unwrap()
        })
        .is_match(&a)
    {
        return Some(&["buat_gambar"]);
    }
    let sends = super::send::wants(&a);
    if sends {
        return Some(
            if MAIL
                .get_or_init(|| Regex::new(r"\b(?:email|e-mail|imel|surel)\b|\S@\S+\.\w").unwrap())
                .is_match(&a)
            {
                &["kirim_email", "kirim_chat"]
            } else {
                &["kirim_chat"]
            },
        );
    }
    if super::papers::about_papers(&a) {
        return Some(&["cari_dokumen"]);
    }
    if super::news::about_news(&a) {
        return Some(&["berita", "cari_web"]);
    }
    if about_the_mail(&a) {
        return Some(&["baca_chat", "cari_chat"]);
    }
    if let Some(t) = about_a_page(&a) {
        return Some(t);
    }
    if about_the_pc(asked) {
        return Some(&["periksa_laptop"]);
    }
    if SUM
        .get_or_init(|| {
            Regex::new(r"\b(?:berapa|hitung|hitungin|hitungkan)\b.*\d[\d.,]*\s*(?:%|persen|x|\*|/|\+|kali|dikali|dibagi|bagi|ditambah|tambah|dikurangi|kurang|pangkat)\s*(?:dari\s+)?(?:rp\.?\s*)?\d").unwrap()
        })
        .is_match(&a)
    {
        return Some(&["hitung"]);
    }
    if about_all_chats(&a) || about_the_last(&a) {
        return Some(&["baca_chat", "cari_chat"]);
    }
    if about_a_chat(&a) {
        return Some(&["cari_chat", "baca_chat"]);
    }
    if about_the_notes(&a) {
        // the poster itself was read when it was noted: the chat alone does not tell what stands on it
        return Some(&["lihat_catatan"]);
    }
    needs_the_web(asked).then_some(&["cari_web", "buka_halaman", "browser"])
}

/// What only looks something up is taken at once where the question plainly asks for it: Gemma E2B otherwise says first that it
/// will, is told to, and the person waits for both (29 and 30 of its 32 tasks, else 27). The larger ones did no better with it (28
/// and 27, else 30 and 29), and choose by themselves. ASISTEN_ALAT=0/1: for the trial
pub fn at_once(
    model: &str,
    asked: &str,
    round: usize,
    offered: impl Fn(&str) -> bool,
) -> Option<Value> {
    static SET: OnceLock<Option<bool>> = OnceLock::new();
    let m = model.to_lowercase();
    let on = SET
        .get_or_init(|| std::env::var("ASISTEN_ALAT").ok().map(|v| v != "0"))
        .unwrap_or(m.contains("gemma4-e2b") || m.contains("gemma-4-e2b"));
    if !on || round > 0 {
        return None;
    }
    let l: Vec<Value> = needs_tool(asked)?
        .iter()
        .filter(|t| LOOKS.contains(t) && offered(t))
        .map(|t| json!({"type": "function", "function": {"name": t}}))
        .collect();
    (!l.is_empty()).then(
        || json!({"type": "allowed_tools", "allowed_tools": {"mode": "required", "tools": l}}),
    )
}

/// a message that is to go out: its words are no work of their own
fn sends_only(asked: &str) -> bool {
    matches!(needs_tool(asked), Some(["kirim_chat" | "kirim_email", ..]))
}

/// what is put behind a question for a small model: the tool that it takes, which it forgets otherwise
pub fn hint(asked: &str, offered: impl Fn(&str) -> bool) -> Option<&'static str> {
    let first = needs_tool(asked)?[0];
    match first {
        _ if !offered(first) => None,
        "kirim_chat" => Some(SEND_IT),
        "kirim_email" => Some(MAIL_IT),
        "browser" => Some(USE_IT),
        "buka_halaman" => Some(OPEN_IT),
        "periksa_laptop" => Some(LOOK_AT_IT),
        "buat_gambar" => Some(DRAW_IT),
        "cari_gambar" => Some(SHOW_IT),
        "berita" => Some(READ_NEWS),
        "cari_dokumen" => Some(IN_PAPERS),
        "cari_chat" => Some(FIND_IT),
        "baca_chat" if about_the_mail(&asked.to_lowercase()) => Some(READ_MAIL),
        "baca_chat" if about_all_chats(&asked.to_lowercase()) => Some(READ_ALL),
        "baca_chat" => Some(READ_IT),
        "lihat_catatan" => Some(SEE_THE_NOTES),
        "cari_web" => Some(LOOK_IT_UP),
        _ => None,
    }
}

/// "Memeriksa laptop sekarang.", "Mau saya cari di chat?": it says what comes next and stops there, as small models do
pub fn announces(text: &str, at_the_browser: bool) -> bool {
    static SAYS: OnceLock<Regex> = OnceLock::new();
    static ASKS: OnceLock<Regex> = OnceLock::new();
    static STEP: OnceLock<Regex> = OnceLock::new();
    const FRONT: &str = r"(?i)^\W*(?:(?:oke|ok|okay|baik|siap|sip|tentu|boleh|sebentar|bentar|tunggu)\b[\s,.!]*(?:(?:ya|dulu|sebentar)\b)?[\s,.!]*)*(?:(?:saya|aku|kita)\s+)?(?:(?:akan|sedang|lagi|coba|bantu|mau|mari|langsung|perlu)\s+)*";
    let t = text.trim();
    let n = t.chars().count();
    n > 0
        && n < 200
        && (SAYS
            .get_or_init(|| {
                Regex::new(&format!(r"{FRONT}(?:cari|carikan|mencari|cek|mengecek|ngecek|periksa|memeriksa|membuka|buka\s+(?:halaman|situs|web|website|link|tautan|browser|https?|www|[\w-]+\.[a-z])|melihat|baca|membaca|memanggil|menjalankan|memproses|mengerjakan|memesan|mengirim|mengakses|akses|mengunjungi|kunjungi)\w*\b")).unwrap()
            })
            .is_match(t)
            || ASKS
                .get_or_init(|| {
                    Regex::new(r"(?i)\b(?:mau|perlu|boleh|apa perlu)\s+(?:aku|saya|ku)\s*(?:cari|cek|periksa|buka|lihat|carikan|cekkan|bukakan|lihatkan)\w*\b[^.!]*\?\s*$").unwrap()
                })
                .is_match(t)
            || at_the_browser
                && STEP
                    .get_or_init(|| {
                        Regex::new(&format!(r"{FRONT}(?:klik|mengklik|isi|mengisi|pilih|memilih|tekan|menekan|ketik|mengetik|buka|gulir|menggulir|lanjut|melanjutkan|cari)\b")).unwrap()
                    })
                    .is_match(t))
}

/// "Pesanannya sudah dikirim.", of a page
pub fn says_ordered(text: &str) -> bool {
    static DONE: OnceLock<Regex> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    DONE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:sudah|udah|telah|berhasil)\s+(?:saya\s+|aku\s+)?(?:(?:di|ter|me|mem|men)?(?:pesan|beli|kirim|daftar|bayar|booking|isi dan (?:di)?kirim)\w*|di\s*order|selesai)\b|\b(?:pesanan|pembelian|pendaftaran|formulir)(?:nya|mu)?\b[^.!?\n]{0,60}\b(?:berhasil|sudah|telah|diterima|terkirim|dikonfirmasi)\b").unwrap()
    })
    .is_match(text)
        && !NOT
            .get_or_init(|| {
                Regex::new(r"(?i)\b(?:belum|tidak jadi|batal|gagal|dibatalkan)\b").unwrap()
            })
            .is_match(text)
}

/// "Halamannya minta login, jadi tidak bisa saya lanjutkan."
pub fn blames_a_sign_in(text: &str) -> bool {
    static WHY: OnceLock<Regex> = OnceLock::new();
    WHY.get_or_init(|| {
        Regex::new(r"(?i)\b(?:login|log ?in|sign ?in|kata sandi|sandinya|password)\b|\b(?:minta|meminta|diminta|harus|perlu|mesti|wajib|butuh|belum)\s+(?:anda\s+|kamu\s+|untuk\s+)?(?:masuk|akun)\b").unwrap()
    })
    .is_match(text)
}

/// "Tolong isi kolom yang kosong": what the person asked for is handed back to them
pub fn hands_back(text: &str) -> bool {
    static BACK: OnceLock<Regex> = OnceLock::new();
    !text.contains('?')
        && BACK
            .get_or_init(|| {
                Regex::new(r"(?i)\b(?:tolong|silakan|silahkan|mohon|coba)\s+(?:\w+\s+){0,2}(?:isi|lengkapi|pilih|tekan|klik)\b|\b(?:harus|perlu|wajib|belum)\s+(?:\w+\s+)?(?:diisi|dilengkapi|dipilih)\b").unwrap()
            })
            .is_match(text)
}

/// Names and numbers in an answer that stand neither in what was read (`read`, small letters) nor in the question. A small
/// model knows them from long ago and says them all the same: "Presiden Indonesia saat ini adalah Joko Widodo."
pub fn unread(said: &str, asked: &str, read: &str) -> Vec<String> {
    static LINK: OnceLock<Regex> = OnceLock::new();
    static NUMBER: OnceLock<Regex> = OnceLock::new();
    static CLOCK: OnceLock<Regex> = OnceLock::new();
    // written large, and no name
    const PLAIN: &[&str] = &[
        "anda",
        "indonesia",
        "wikipedia",
        "google",
        "internet",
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
        "senin",
        "selasa",
        "rabu",
        "kamis",
        "jumat",
        "sabtu",
        "minggu",
        "maaf",
        "sumber",
        // units: "20 sampai 28 derajat Celsius" was right, and sent back three times over
        "celsius",
        "fahrenheit",
        "rupiah",
        "dolar",
        "gram",
        "kilogram",
        "meter",
        "kilometer",
    ];
    let said = LINK
        .get_or_init(|| Regex::new(r"\]\([^)]*\)|https?://\S+").unwrap())
        .replace_all(said, " ");
    let known = format!("{} {read}", asked.to_lowercase());
    let mut out: Vec<String> = vec![];
    for part in said.split([
        '.', '!', '?', ':', ';', '\n', '(', ')', '[', ']', '"', ',', '*', '•', '|',
    ]) {
        let mut run: Vec<&str> = vec![];
        let words: Vec<&str> = part.split_whitespace().collect();
        for i in 0..=words.len() {
            let w = words
                .get(i)
                .map_or("", |w| w.trim_matches(|c: char| !c.is_alphanumeric()));
            let name = w.chars().count() > 2
                && w.chars().next().is_some_and(char::is_uppercase)
                && w.chars().skip(1).any(char::is_lowercase)
                && w.chars()
                    .all(|c| c.is_alphabetic() || c == '\'' || c == '-');
            if name {
                run.push(w);
                continue;
            }
            // the first word of a sentence is written large anyway
            if let Some(last) = run.last().filter(|_| run.len() > 1 || i > run.len()) {
                let low = last.to_lowercase();
                if !PLAIN.contains(&low.as_str()) && !known.contains(&low) {
                    out.push(run.join(" "));
                }
            }
            run.clear();
        }
    }
    let number = NUMBER.get_or_init(|| Regex::new(r"\d[\d.,]*\d").unwrap());
    let clock = CLOCK.get_or_init(|| Regex::new(r"^\d{1,2}\.\d\d$").unwrap());
    let bare = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
    let there: Vec<String> = number.find_iter(&known).map(|m| bare(m.as_str())).collect();
    for m in number.find_iter(&said) {
        let n = bare(m.as_str());
        let year =
            n.len() == 4 && m.as_str().len() == 4 && (n.starts_with("19") || n.starts_with("20"));
        // rounded, or with its cents
        let same = |t: &String| t.contains(&n) || t.len() > 3 && n.contains(t.as_str());
        if n.len() > 3 && !year && !clock.is_match(m.as_str()) && !there.iter().any(same) {
            out.push(m.as_str().into());
        }
    }
    let mut once: Vec<String> = vec![];
    for x in out {
        if !once.contains(&x) {
            once.push(x);
        }
    }
    once.truncate(3);
    once
}

/// did it look something up on the web?
fn looked_up(used: &[String]) -> bool {
    used.iter()
        .any(|u| ["cari_web", "buka_halaman"].contains(&u.as_str()))
}

/// did something bring facts that the answer has to agree with?
fn rests_on(used: &[String]) -> bool {
    looked_up(used)
        || used
            .iter()
            .any(|u| ["cari_dokumen", "tanya_ai_online"].contains(&u.as_str()))
}

/// Does it ask for a name, a date or a number of the world, which a small model says with confidence and gets wrong?
pub fn a_fact(text: &str) -> bool {
    static YES: OnceLock<Regex> = OnceLock::new();
    static NO: OnceLock<Regex> = OnceLock::new();
    let t = text.to_lowercase();
    YES.get_or_init(|| Regex::new(r"\bsiapa(?:kah)?\b|\bkapan(?:kah)?\b|\b(?:tahun|tanggal|jam|umur|usia) berapa\b|\bberapa (?:jumlah|banyak|tinggi|luas|panjang|berat|jarak|umur|usia|populasi|penduduk|kecepatan|suhu|dosis|ukuran|kapasitas|lama|besar|kadar|titik)\b|\bdi ?mana (?:letak|lokasi|lahir)\b|\bpenemu\b|\bdidirikan\b").unwrap())
        .is_match(&t)
        && !NO
            .get_or_init(|| Regex::new(r"\b(?:saya|aku|ku|kamu|kita|namamu|dirimu|jadwal\w*|rapat|chat|pesan|catatan|hitung\w*|cerita|puisi|andai|misal\w*)\b|\d\s*(?:%|persen|x|\*|/|\+|kali|dibagi|ditambah|dikurangi)").unwrap())
            .is_match(&t)
}

/// what an answer can rest on
#[derive(Clone, Debug, Default)]
pub struct Read {
    /// all that the model was told and that the tools brought, in small letters; not what it said itself
    text: String,
    /// something came from the web
    web: bool,
}

impl Read {
    pub fn new(told: &str) -> Read {
        Read {
            text: told.to_lowercase() + "\n",
            web: false,
        }
    }

    pub fn add(&mut self, tool: &str, got: &str) {
        self.text.push_str(&got.to_lowercase());
        self.text.push('\n');
        self.web |= looked_up(&[tool.to_string()]) && !got.starts_with("Gagal");
    }
}

/// What a model is told that answers without having done what was asked, if that is so. `missing`: the tools of which it
/// takes one
pub fn nudge(
    asked: &str,
    missing: Option<&[&str]>,
    said: &str,
    used: &[String],
    did: bool,
    read: &Read,
) -> Option<String> {
    if let Some(t) = missing.filter(|t| !used.iter().any(|u| t.contains(&u.as_str()))) {
        return Some(format!("[Pesan sistem, bukan dari pemilik: kamu belum memanggil alat {}, jadi itu belum terjadi. Panggil alat itu sekarang, atau alat lain dulu kalau bahannya belum ada.]", t.join(" atau ")));
    }
    if !did && (claims(said) || says_sent(said, asked)) {
        return Some(NOT_DONE.into());
    }
    let browser = used.iter().any(|u| u == "browser");
    if (used.is_empty() || browser) && announces(said, browser) {
        return Some(ONLY_SAID.into());
    }
    if needs_the_web(asked) && looked_up(used) {
        let l = unread(said, asked, &read.text);
        if !l.is_empty() && !read.web {
            return Some(format!(
                "{NOTHING_FOUND} {} itu dari ingatanmu yang sudah lama, jadi jangan disebut.]",
                l.join(", ")
            ));
        }
        if !l.is_empty() {
            return Some(format!("[Pesan sistem, bukan dari pemilik: {} tidak ada di hasil yang kamu baca, jadi itu dari ingatanmu yang sudah lama. Buka salah satu hasilnya dengan buka_halaman, lalu jawab dari isinya. Kalau di situ juga tidak ada, katakan belum ketemu.]", l.join(", ")));
        }
    }
    None
}

/// what a tool says to the model, for a person: without the marks and the days in numbers
pub fn plainly(got: &str) -> String {
    static ID: OnceLock<Regex> = OnceLock::new();
    static DAY: OnceLock<Regex> = OnceLock::new();
    let t = ID
        .get_or_init(|| Regex::new(r"\[[a-z0-9]{4}\] ?").unwrap())
        .replace_all(got.lines().next().unwrap_or(""), "");
    DAY.get_or_init(|| Regex::new(r"\d{4}-\d\d-\d\d").unwrap())
        .replace_all(&t, |c: &regex_lite::Captures| {
            dates::day_of(&c[0]).map_or(c[0].to_string(), dates::short)
        })
        .into_owned()
}

/// Did the person ask for something to be done, and not only to know something?
pub fn wants_doing(text: &str) -> bool {
    static DO: OnceLock<Regex> = OnceLock::new();
    let t = text.trim();
    !t.ends_with('?')
        && DO
            .get_or_init(|| {
                Regex::new(r"(?i)\b(?:di)?(?:catat|catet|tandai|tandain|batal|batalin|batalkan|pindah|pindahin|pindahkan|ubah|ganti|hapus|hapusin|undur|majukan|majuin|jadwalkan|jadwalin|masukkan|masukin|tambahkan|tambahin|simpan|simpen|ingatkan|ingetin|ingat|lupakan|buatkan|buatin|bikinin|bikinkan|selesai|beres|kirim|kirimin|kirimkan|kirimi|balas|balasin|bales|balesin)\b").unwrap()
            })
            .is_match(t)
}

/// a message that grows
pub(super) struct Draft<'a> {
    a: &'a Asisten,
    room: &'a str,
    /// what it answers, in a group
    to: Option<String>,
    id: Option<String>,
    shown: String,
    next: Instant,
    gap: f32,
}

/// how much of a talk (tokens) is read again where the model reads slowly
const TALK_WHERE_SLOW: usize = 2000;
const THINKS: &str = "*Berpikir…*";
const READS: &str = "Membaca percakapan…";

/// "halo", and nothing else: what to say to it
fn greeting(t: &str) -> Option<&'static str> {
    let t = t.to_lowercase();
    let l: Vec<&str> = t
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !["asisten", "ai", "kak", "min"].contains(w))
        .collect();
    let day = |w: &str| ["pagi", "siang", "sore", "malam"].contains(&w);
    match l[..] {
        ["assalamualaikum" | "assalamu", ..] if l.len() <= 2 => {
            Some("Waalaikumsalam! Ada yang bisa saya bantu?")
        }
        ["halo" | "hallo" | "hai" | "hei" | "hey" | "hi" | "hello" | "tes" | "test"] => {
            Some("Halo! Ada yang bisa saya bantu?")
        }
        ["selamat", d] | ["halo" | "hai", d] | ["halo" | "hai", "selamat", d] if day(d) => {
            Some("Halo! Ada yang bisa saya bantu?")
        }
        _ => None,
    }
}

/// the answers of this bot that were never finished, from a page of a chat, the newest first
fn half_said(v: &Value, bot: &str) -> Vec<String> {
    let (mut seen, mut l) = (std::collections::HashSet::new(), vec![]);
    for e in v["chunk"].as_array().into_iter().flatten() {
        if e["sender"] != bot || e["type"] != "m.room.message" {
            continue;
        }
        let c = &e["content"];
        let (id, c) = if c["m.relates_to"]["rel_type"] == "m.replace" {
            (&c["m.relates_to"]["event_id"], &c["m.new_content"])
        } else {
            (&e["event_id"], c)
        };
        let (Some(id), Some(t)) = (id.as_str(), c["body"].as_str()) else {
            continue;
        };
        // the last of its changes is what stands there
        if seen.insert(id.to_string())
            && (t == THINKS || t.starts_with(READS) || t.ends_with(" …") || t.ends_with("aman…*"))
        {
            l.push(id.to_string());
        }
    }
    l
}

impl Draft<'_> {
    fn content(&self, md: &str, own: Value) -> Value {
        let mut c = json!({"msgtype": "m.text", "body": md, "format": "org.matrix.custom.html", "formatted_body": docs::html(md), OWN: own});
        if let Some(by) = c[OWN]["by"].as_str().map(str::to_string) {
            let small = format!(
                "<p><sub><span data-mx-color=\"#8696a0\">{}</span></sub></p>",
                crate::email::text::escape(&by)
            );
            let f = c["formatted_body"].as_str().unwrap_or("").to_string() + &small;
            c["formatted_body"] = json!(f);
        }
        c
    }

    async fn put(&mut self, c: Value) {
        let c = match &self.id {
            None => {
                let mut c = c;
                if let Some(to) = &self.to {
                    c["m.relates_to"] = json!({"m.in_reply_to": {"event_id": to}});
                }
                c
            }
            Some(id) => {
                json!({"msgtype": "m.text", "body": "…", "m.new_content": c, "m.relates_to": {"rel_type": "m.replace", "event_id": id}, OWN: {"text": false}})
            }
        };
        let r = self
            .a
            .mx
            .send(
                &self.a.bot(),
                self.room,
                "m.room.message",
                &crate::util::random_token(12),
                c,
                None,
            )
            .await;
        match r {
            Ok(id) => {
                self.id.get_or_insert(id);
            }
            Err(e) => println!("an answer could not be written: {e}"),
        }
    }

    /// a part of it, or what is being done; not more often than one can read
    pub(super) async fn show(&mut self, md: &str) {
        if md.trim().is_empty() || md == self.shown || Instant::now() < self.next {
            return;
        }
        self.shown = md.into();
        let c = self.content(md, json!({"text": false}));
        self.put(c).await;
        self.next = Instant::now() + Duration::from_secs_f32(self.gap);
        // the longer it gets, the more each change costs
        self.gap = (self.gap * 1.25).min(6.0);
    }

    async fn finish(&mut self, md: &str, own: Value) {
        let c = self.content(md, own);
        self.put(c).await;
    }

    /// what comes next stands below what was said meanwhile: this message stays as it is, with these words
    pub(super) async fn part(&mut self, md: &str) {
        if self.id.is_some() {
            self.finish(md, json!({"text": false})).await;
        }
        self.id = None;
        self.shown.clear();
        self.next = Instant::now();
        self.gap = 1.2;
    }
}

/// What the model is told before the talk: the same all day long, so that it is read once (the time stands in front of
/// each message instead). `known`: what it remembers, and what is near; nothing where it may not know that.
pub fn rules_of(me: &str, today: i64, known: Option<(String, String)>, secret: bool) -> String {
    let or = |s: String| {
        if s.is_empty() {
            "(belum ada)\n".into()
        } else {
            s
        }
    };
    let special = match (&known, secret) {
        (None, _) => NOT_KNOWN,
        (_, true) => SECRET,
        _ => "",
    };
    let rules = RULES
        .replace("{rahasia}\n", special)
        .replace("{kalender}\n", &dates::calendar(today));
    let rules = match known {
        Some((memory, near)) => rules
            .replace("{ingatan}\n", &or(memory))
            .replace("{dekat}\n", &or(near)),
        None => {
            let i = rules.find("YANG KAMU INGAT TENTANG").unwrap_or(rules.len());
            rules[..i].to_string()
        }
    };
    rules.replace("{nama}", me)
}

impl Asisten {
    /// a message of the person in a chat that the assistant is in
    pub(super) async fn hear(self: Arc<Self>, room: String, e: Value) {
        let c = &e["content"];
        let at = e["origin_server_ts"].as_i64().unwrap_or(0);
        if c["m.relates_to"]["rel_type"] == "m.replace" || crate::email::now_ms() - at > 30 * 60_000
        {
            return;
        }
        let id = e["event_id"].as_str().unwrap_or("").to_string();
        let Some(mut text) = text_of(c) else { return };
        let bot = self.bot();
        let to = c["m.relates_to"]["m.in_reply_to"]["event_id"]
            .as_str()
            .map(str::to_string);
        // what it answers to, if that is the assistant's
        let mine = match &to {
            Some(to) => self
                .mx
                .event(&bot, &room, to)
                .await
                .ok()
                .filter(|e| e["sender"] == bot.as_str()),
            None => None,
        };
        let group = self.mx.members(As::Ours(&bot), &room).await.len() > 2;
        if group {
            let named = text
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| w == super::BOT)
                || c["m.mentions"]["user_ids"]
                    .as_array()
                    .is_some_and(|l| l.iter().any(|u| *u == bot.as_str()));
            if !named && mine.is_none() {
                return;
            }
        }
        // seen: the person need not wonder
        let path = format!(
            "/_matrix/client/v3/rooms/{}/receipt/m.read/{}",
            enc(&room),
            enc(&id)
        );
        let _ = self
            .mx
            .call(As::Ours(&bot), Method::POST, &path, Some(json!({})))
            .await;
        let mut said = c["msgtype"] == "m.text";
        if said && !group {
            for h in super::browser::home_addresses(&text) {
                self.browser.allow(h);
            }
        }
        if let Some(f) = file_in(c).filter(|f| f.kind == "suara") {
            match self.listen(&room, &id, &f).await {
                Some(t) if is_voice(c) => {
                    text = t;
                    said = true;
                }
                Some(_) => {}
                None => return,
            }
        }
        // "1" to a message that proposed answers: those, whatever else is open
        if let (true, false, Some(m)) = (said, group, &mine) {
            if let Some(o) = self.offer_quoted(&text, m) {
                self.picks.lock().unwrap().remove(&room);
                self.edits.lock().unwrap().remove(&room);
                if let Some(a) = self.asks.lock().unwrap().remove(&room) {
                    let _ = a.send("tidak".into());
                }
                match o {
                    Ok(o) => {
                        self.taken.lock().unwrap().insert(room.clone(), o);
                        self.talk(&room, group, &id, &text).await
                    }
                    Err(e) => {
                        self.say(&room, &e, json!({"text": false})).await;
                    }
                }
                return;
            }
        }
        // it waits for a yes or a no
        let asks = self.asks.lock().unwrap().remove(&room);
        if let Some(a) = asks {
            let picks = self.picks.lock().unwrap().remove(&room);
            let edits = self.edits.lock().unwrap().remove(&room);
            let answer = super::browse::yes(&text)
                || super::browse::no(&text)
                || picks && text.split_whitespace().count() <= 6 && !text.contains('?')
                || edits && super::reply::a_change(&text);
            let _ = a.send(text.clone());
            // a word about something else is a no, and is answered in its turn
            if answer && orders::read(&text, At::now()) != Some(Order::Stop) {
                return;
            }
        }
        if let (Some(m), Some(word)) = (&mine, orders::word_for_note(&text)) {
            let ids: Vec<String> = m["content"][OWN]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect();
            if !ids.is_empty() {
                let say = self.mark(&ids, word);
                self.say(&room, &say, json!({"text": false})).await;
                return;
            }
        }
        if said && !group {
            // an answer to some other message means that one
            if let Some(o) = self.offer_meant(&text).filter(|_| to.is_none()) {
                self.taken.lock().unwrap().insert(room.clone(), o);
                return self.talk(&room, group, &id, &text).await;
            }
            self.offers_passed();
        }
        if said {
            if let Some(o) = orders::read(&text, At::now()) {
                if self.obey(&room, group, &id, o).await {
                    return;
                }
            }
        }
        self.talk(&room, group, &id, &text).await;
    }

    /// The words of a voice message or a recording. They are shown under it, so that one sees what was understood.
    async fn listen(self: &Arc<Self>, room: &str, id: &str, f: &File) -> Option<String> {
        let quiet = json!({"text": false});
        let typing = self.typing(room);
        let r = self.heard(f, super::senses::HEARD_HERE).await;
        drop(typing);
        let t = match r {
            Ok(t) if !t.is_empty() => t,
            Ok(_) => {
                self.say(room, "Tidak ada kata-kata yang terdengar di situ.", quiet)
                    .await;
                return None;
            }
            Err(e) => {
                let e = if self.can_hear() {
                    format!("Pesan suaranya tidak bisa saya dengar: {e}.")
                } else {
                    format!("Pesan suara belum bisa saya dengar. Balas *siapkan* untuk memasang pendengarannya (sekitar {}, sekali saja), atau tulis dulu pesannya.", super::engine::gb(super::engine::ears_here().size()))
                };
                self.say(room, &e, quiet).await;
                return None;
            }
        };
        let own = json!({"text": false, "heard": id, "words": docs::cut(&t, 12_000)});
        let shown = docs::cut(&t, 6000).replace(['*', '`', '_'], "");
        self.put(room, "m.notice", &format!("🎤 {shown}"), own)
            .await;
        // a recording of a meeting: all of it, to keep
        if t.chars().count() > 6000 {
            let name = format!("Transkrip {}", crate::util::date_of(At::now().day));
            if let Err(e) = self.make_file(room, "word", &name, &t).await {
                println!("the transcript could not be sent: {e}");
            }
        }
        Some(t)
    }

    /// crosses things off that were noted
    fn mark(&self, ids: &[String], word: &str) -> String {
        let mut names = vec![];
        self.with(|d| {
            for id in ids {
                if let Some(m) = d.memory.iter().find(|m| m.id == *id) {
                    names.push(m.text.clone());
                    d.memory.retain(|m| m.id != *id);
                    continue;
                }
                let Some(i) = d.items.iter_mut().find(|i| i.id == *id) else {
                    continue;
                };
                names.push(i.title.clone());
                if word == "hapus" {
                    // kept as crossed off: the same message must not bring it back
                    i.state = "hapus".into();
                } else {
                    i.state = word.into();
                }
                i.hand = true;
                i.changed = crate::email::now_ms();
            }
        });
        self.save();
        if names.is_empty() {
            return "Itu sudah tidak ada di catatan.".into();
        }
        let what = names.join(", ").replace('*', "");
        match word {
            "hapus" => format!("Dihapus: {what}."),
            "batal" => format!("Dibatalkan: {what}."),
            _ => format!("Selesai: {what}. 👍"),
        }
    }

    /// the one open thing that these words mean, if it is just one: otherwise the model looks into it
    fn meant(&self, what: &str) -> Option<Item> {
        let days: Vec<String> = dates::days_in(what, At::now().day)
            .into_iter()
            .map(crate::util::date_of)
            .collect();
        let what = read::without_days(what);
        self.with(|d| {
            let mut l: Vec<(f64, &Item)> = d
                .items
                .iter()
                .filter(|i| i.open())
                .filter(|i| days.is_empty() || days.contains(&i.date) || days.contains(&i.due))
                .map(|i| {
                    let all = format!("{} {} {} {}", i.title, i.client, i.who, i.place);
                    (read::alike(&what, &all), i)
                })
                .filter(|x| x.0 >= 0.6)
                .collect();
            l.sort_by(|a, b| b.0.total_cmp(&a.0));
            match l[..] {
                [(_, i)] => Some(i.clone()),
                [(a, i), (b, _), ..] if a > b => Some(i.clone()),
                _ => None,
            }
        })
    }

    /// moves something to the day and time that were said; its id, and what to say
    fn moved(&self, what: &str, to: &str) -> Option<(String, String)> {
        let now = At::now();
        let (days, times) = (dates::days_in(to, now.day), dates::times_in(to));
        if days.len() > 1 || times.len() > 1 || days.is_empty() && times.is_empty() {
            return None;
        }
        let was = self.meant(what).filter(|i| i.every.is_empty())?;
        let day = days.first().map(|d| crate::util::date_of(*d));
        let time = times.first().map(|m| {
            // "jam 1" is in the afternoon, unless it is said otherwise
            let early = *m < 7 * 60
                && !["pagi", "subuh", "malam", "malem", "dini"]
                    .iter()
                    .any(|w| to.contains(w));
            At {
                day: 0,
                min: if early { m + 720 } else { *m },
            }
            .clock()
        });
        let new = self.with(|d| {
            let i = d.item(&was.id)?;
            if let Some(day) = day {
                let at = if i.kind == Kind::Task || i.date.is_empty() {
                    &mut i.due
                } else {
                    &mut i.date
                };
                *at = day;
                i.until_date.clear();
            }
            if let Some(time) = time {
                i.time = time;
                i.until_time.clear();
            }
            i.reminded.clear();
            i.hand = true;
            i.changed = crate::email::now_ms();
            Some(i.clone())
        })?;
        self.save();
        let say = |i: &Item| i.human(now.day).replace('*', "");
        Some((
            new.id.clone(),
            format!("Dipindah: **{}**\nTadinya: {}", say(&new), say(&was)),
        ))
    }

    /// true: done, nothing more to say
    async fn obey(self: &Arc<Self>, room: &str, group: bool, event: &str, o: Order) -> bool {
        let quiet = json!({"text": false});
        match o {
            Order::Stop => {
                let run = self.answers.lock().unwrap().get(room).cloned();
                match run {
                    Some(s) => s.store(true, Ordering::SeqCst),
                    None => {
                        self.say(room, "Tidak ada yang sedang berjalan.", quiet)
                            .await;
                    }
                }
            }
            Order::Setup => {
                if self.model().is_some() && self.can_hear() {
                    return false;
                }
                if !self.engine.there() {
                    self.say(room, "Mesin AI-nya (bin\\llama) belum ada di folder HomeSuite. Jalankan Update.cmd sekali lagi.", quiet).await;
                    return true;
                }
                let have = self.model().is_some();
                let t = format!(
                    "Baik. {} Saya beri tahu kalau sudah siap. Kemajuannya terlihat di [halaman Asisten]({}/#model).",
                    if have {
                        "Saya pasang pendengaran untuk pesan suara."
                    } else {
                        "Saya unduh modelnya, lalu saya ukur kecepatannya di laptop ini. Sesudah itu pendengaran untuk pesan suara."
                    },
                    page::HERE
                );
                self.say(room, &t, quiet).await;
                let me = self.clone();
                tokio::spawn(async move {
                    if !have {
                        me.clone().find_model().await;
                    }
                    me.find_ears().await;
                });
            }
            Order::Help => {
                let t = format!(
                    "**Tulis saja seperti ke orang.** Contoh:\n\
                     - *ingatkan besok jam 7 bayar listrik*, *ingatkan tiap Senin jam 8 rapat*, *ingatkan 20 menit lagi angkat jemuran*\n\
                     - *jadwal minggu ini*, *besok ada apa*, *tugas*, *wishlist*, *lomba*\n\
                     - *ingat ya, aku tidak suka kopi asam*\n\
                     - *Pak Andi bilang apa soal harga?*, *rangkum chat Ko Max minggu ini*\n\
                     - *balas Rina tentang jam ketemu, tempat, dan kuenya*, *saran balasan untuk Rina*, *kirim rangkuman ini ke Rina*\n\
                     - *cari harga emas hari ini*, *buatkan surat izin dalam Word*, atau kirim foto, video, dan dokumen lalu tanya isinya\n\
                     - semuanya bisa juga diucapkan: tekan tombol mikrofon\n\n\
                     Balas catatan saya dengan *selesai*, *batal*, atau *hapus*.\n\n\
                     **Perintah**: /rahasia (tidak ke internet, tidak diingat), /online dan /lokal (pilih AI), /ulang (jalankan ulang AI), /laptop (periksa laptop ini), /belajar topik (belajar dari AI online), /baru (mulai obrolan baru), stop.\n\n\
                     Semua catatan, ingatan, dan pengaturan ada di [halaman Asisten]({}/).",
                    page::HERE
                );
                self.say(room, &t, quiet).await;
            }
            Order::Study(topic) => {
                let page = format!("[halaman Asisten]({}/#model)", page::HERE);
                let t = if self.with(|d| d.chat(room).secret) {
                    "Mode rahasia sedang menyala, jadi saya tidak bertanya ke AI online. Matikan dulu dengan /rahasia.".to_string()
                } else if self.helper().is_none() {
                    format!("Belum ada AI online yang membantu. Tambahkan dan pilih di {page}, lalu tulis lagi */belajar topiknya*.")
                } else if topic.is_empty() {
                    "Tulis topiknya, misalnya */belajar dasar fotografi*.".to_string()
                } else {
                    match self.study(&topic).await {
                        Ok(l) => format!("Sudah saya pelajari dan simpan {} catatan:\n- {}\n\nSaya pakai kalau Anda bertanya tentang itu. Bisa keliru, jadi periksa atau hapus yang salah di [Ingatan]({}/#ingatan).", l.len(), l.join("\n- "), page::HERE),
                        Err(e) => format!("Belum bisa belajar: {e}"),
                    }
                };
                self.say(room, &t, quiet).await;
            }
            Order::Laptop => {
                let l = self.laptop.clone();
                let t = tokio::task::spawn_blocking(move || l.said())
                    .await
                    .unwrap_or_else(|e| e.to_string());
                let t = format!("{t}\n\nSaya tidak mengubah apa pun sendiri. [Buka halaman Laptop]({}/#laptop) untuk mematikannya satu per satu; semuanya bisa dikembalikan.", page::HERE);
                self.say(room, &t, quiet).await;
            }
            Order::New => {
                self.unfinished.lock().unwrap().remove(room);
                self.to_send.lock().unwrap().remove(room);
                self.browser.forget_homes();
                self.say(
                    room,
                    "Obrolan baru. Yang sebelumnya tidak saya lihat lagi.",
                    json!({"text": false, "new": true}),
                )
                .await;
            }
            Order::Secret(want) => {
                let on = self.with(|d| {
                    let c = d.settings.chats.entry(room.into()).or_default();
                    c.secret = want.unwrap_or(!c.secret);
                    c.secret
                });
                self.save();
                let t = if on {
                    "🔒 **Mode rahasia menyala** di obrolan ini: hanya memakai AI di laptop ini, tidak ke internet, dan tidak ada yang diingat dari sini. Matikan dengan /rahasia."
                } else {
                    "Mode rahasia mati. Obrolan rahasia tadi tidak saya lihat lagi."
                };
                self.say(room, t, json!({"text": false, "new": true})).await;
            }
            Order::Local => {
                self.with(|d| {
                    if let Some(c) = d.settings.chats.get_mut(room) {
                        c.mind.clear();
                    }
                });
                self.save();
                let m = self.model().map(|m| self.engine.name_of(&m));
                let t = match m {
                    Some(m) => format!("Obrolan ini dijawab di laptop ini: **{m}**."),
                    None => format!("Obrolan ini dijawab di laptop ini, tapi modelnya belum siap. Lihat [halaman Asisten]({}/#model).", page::HERE),
                };
                self.say(room, &t, quiet).await;
            }
            Order::Restart => {
                let typing = self.typing(room);
                let t = match self.start_again().await {
                    Ok(t) => t,
                    Err(e) => format!("⚠️ AI belum bisa dijalankan ulang: {e}."),
                };
                drop(typing);
                self.say(room, &t, quiet).await;
            }
            Order::Online(name) => {
                let (all, secret) = self.with(|d| (d.settings.online.clone(), d.chat(room).secret));
                let t = if secret {
                    "Mode rahasia sedang menyala di obrolan ini, jadi AI online tidak dipakai. Matikan dulu dengan /rahasia.".to_string()
                } else if all.is_empty() {
                    format!("Belum ada AI online. Tambahkan dulu di [halaman Asisten]({}/#model) (Google AI Studio, OpenRouter, dan lainnya, dengan kunci Anda sendiri).", page::HERE)
                } else {
                    let hit: Vec<&Online> = all
                        .iter()
                        .filter(|o| {
                            let n = format!("{} {}", o.name, o.model).to_lowercase();
                            name.split_whitespace().all(|w| n.contains(w))
                        })
                        .collect();
                    match hit[..] {
                        [o] => {
                            self.with(|d| {
                                d.settings.chats.entry(room.into()).or_default().mind = o.id.clone()
                            });
                            self.save();
                            let t = format!(
                                "☁️ Mulai sekarang obrolan ini dijawab **{}** ({}) lewat internet. {}. Kembali dengan /lokal.",
                                o.name,
                                o.model,
                                if o.knows {
                                    "Ia boleh melihat catatan dan ingatan Anda, sesuai pengaturan"
                                } else {
                                    "Ia hanya melihat obrolan ini mulai dari sini, bukan catatan, chat lain, atau ingatan tentang Anda"
                                }
                            );
                            self.say(room, &t, json!({"text": false, "new": true}))
                                .await;
                            return true;
                        }
                        [] => format!(
                            "Tidak ada AI online bernama itu. Yang ada: {}.",
                            all.iter()
                                .map(|o| o.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        _ => format!(
                            "Yang mana? {}",
                            hit.iter()
                                .map(|o| format!("*/online {}*", o.name.to_lowercase()))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    }
                };
                self.say(room, &t, quiet).await;
            }
            Order::Remember(what) => {
                let secret = self.with(|d| d.chat(room).secret);
                if secret {
                    self.say(room, "Mode rahasia sedang menyala, jadi ini tidak saya ingat. Matikan dulu dengan /rahasia.", quiet).await;
                    return true;
                }
                let id = self.remember(&what, "kamu");
                let t = match &id {
                    Some(_) => format!("Saya ingat: {}", what.replace('*', "")),
                    None => "Itu sudah saya ingat sejak dulu.".into(),
                };
                let ids: Vec<String> = id.into_iter().collect();
                self.say(room, &t, json!({"text": false, "items": ids}))
                    .await;
            }
            Order::Remind(i) => {
                let now = crate::email::now_ms();
                let i = self.with(|d| {
                    let i = Item {
                        id: d.new_id(),
                        made: now,
                        changed: now,
                        ..*i
                    };
                    d.items.push(i.clone());
                    i
                });
                self.save();
                let t = format!(
                    "⏰ Saya ingatkan: **{}**",
                    i.human(At::now().day).replace('*', "")
                );
                self.say(room, &t, json!({"text": false, "items": [i.id]}))
                    .await;
            }
            Order::List(kind, days, head) => {
                if group {
                    return false;
                }
                let t = self.listed(kind, days, &head);
                let own = json!({"text": false, "notes": t.replace("**", ""), "asked": event});
                self.say(room, &t, own).await;
            }
            Order::Note(text) => return self.note_down(room, &text, event).await,
            Order::Done(what) | Order::Cancel(what) if self.meant(&what).is_none() => return false,
            Order::Done(what) => {
                let id = self.meant(&what).map_or(String::new(), |i| i.id);
                let t = self.mark(&[id.clone()], "selesai");
                self.say(
                    room,
                    &t,
                    json!({"text": false, "did": event, "items": [id]}),
                )
                .await;
            }
            Order::Cancel(what) => {
                let id = self.meant(&what).map_or(String::new(), |i| i.id);
                let t = self.mark(&[id.clone()], "batal");
                self.say(
                    room,
                    &t,
                    json!({"text": false, "did": event, "items": [id]}),
                )
                .await;
            }
            Order::Move(what, to) => {
                let Some((id, t)) = self.moved(&what, &to) else {
                    return false;
                };
                self.say(
                    room,
                    &t,
                    json!({"text": false, "did": event, "items": [id]}),
                )
                .await;
            }
        }
        true
    }

    fn listed(&self, kind: Option<Kind>, days: Option<(i64, i64)>, head: &str) -> String {
        let today = At::now().day;
        self.with(|d| {
            let of = |k: Kind| -> Vec<String> {
                let mut l: Vec<&Item> = d
                    .items
                    .iter()
                    .filter(|i| i.open() && i.kind == k)
                    .filter(|i| match (days, i.day()) {
                        (Some((a, b)), Some(x)) => {
                            let end = dates::day_of(&i.until_date).unwrap_or(x);
                            x <= b && end >= a
                        }
                        (Some(_), None) => false,
                        // what is over is not news
                        (None, Some(x)) => {
                            k != Kind::Plan || dates::day_of(&i.until_date).unwrap_or(x) >= today
                        }
                        (None, None) => true,
                    })
                    .collect();
                l.sort_by_key(|i| (i.day().unwrap_or(i64::MAX), i.time.clone()));
                l.iter()
                    .take(30)
                    .map(|i| format!("- {}", i.human(today).replace('*', "")))
                    .collect()
            };
            let mut out = String::new();
            match kind {
                Some(k) => {
                    let l = of(k);
                    if l.is_empty() {
                        return format!("**{head}**: belum ada.");
                    }
                    out = l.join("\n");
                }
                None => {
                    for (k, name) in [
                        (Kind::Plan, "Jadwal"),
                        (Kind::Task, "Tugas"),
                        (Kind::Chance, "Peluang"),
                        (Kind::Place, "Tempat"),
                    ] {
                        let l = of(k);
                        if !l.is_empty() {
                            out.push_str(&format!("**{name}**\n{}\n\n", l.join("\n")));
                        }
                    }
                    if out.is_empty() {
                        return format!("**{head}**: kosong.");
                    }
                }
            }
            format!("**{head}**\n\n{}", out.trim_end())
        })
    }

    /// "catat ...": read like a message in a chat, by the same rules and checks. False: nothing was in it, or no model
    async fn note_down(self: &Arc<Self>, room: &str, text: &str, event: &str) -> bool {
        let Some(model) = self.model() else {
            return false;
        };
        let now = crate::email::now_ms();
        let b = Batch {
            owner: self.person(),
            chat: "perintah".into(),
            order: true,
            now,
            new: vec![Line {
                at: now,
                who: "Saya".into(),
                text: text.into(),
                ..Line::default()
            }],
            ..Batch::default()
        };
        let _typing = self.typing(room);
        let (e, words) = (self.engine.clone(), read::ask(&b));
        let r = tokio::task::spawn_blocking(move || {
            let _talk = e.talking();
            let mind = e.ready(&model)?;
            llm::fill(
                &mind,
                words,
                "catatan",
                read::FORM,
                900,
                &AtomicBool::new(false),
            )
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let Ok((v, _)) = r else { return false };
        let (found, _) = read::answer(&b, &v);
        let ask = text.to_lowercase();
        let exact = ["ingatkan", "ingetin", "ingatin"]
            .iter()
            .any(|w| ask.contains(w));
        let today = At::now().day;
        let mut lines = vec![];
        let mut ids = vec![];
        self.with(|d| {
            for mut f in found {
                f.item.hand = true;
                f.item.exact = exact && !f.item.time.is_empty();
                let src = Source {
                    room: room.into(),
                    chat: "obrolan dengan asisten".into(),
                    who: "Saya".into(),
                    text: text.chars().take(300).collect(),
                    at: now,
                    ..Source::default()
                };
                let id = match d.put(f, src, "", now) {
                    Some(Change::Added(id) | Change::Changed(id) | Change::Cancelled(id)) => id,
                    None => continue,
                };
                if let Some(i) = d.items.iter().find(|i| i.id == id) {
                    let kind = match i.kind {
                        Kind::Plan => "Jadwal",
                        Kind::Place => "Tempat",
                        Kind::Chance => "Peluang",
                        Kind::Task => "Tugas",
                    };
                    lines.push(format!("{kind}: **{}**", i.human(today).replace('*', "")));
                    ids.push(id);
                }
            }
        });
        if lines.is_empty() {
            return false;
        }
        self.save();
        self.say(
            room,
            &format!("Dicatat · {}", lines.join("\n\n")),
            json!({"text": false, "did": event, "items": ids}),
        )
        .await;
        true
    }

    /// "Asisten sedang mengetik", until this is dropped
    fn typing(self: &Arc<Self>, room: &str) -> Typing {
        let on = Arc::new(AtomicBool::new(true));
        let (me, room, go) = (self.clone(), room.to_string(), on.clone());
        tokio::spawn(async move {
            let path = format!(
                "/_matrix/client/v3/rooms/{}/typing/{}",
                enc(&room),
                enc(&me.bot())
            );
            let mut n = 0;
            while go.load(Ordering::Relaxed) {
                if n % 80 == 0 {
                    let b = json!({"typing": true, "timeout": 30000});
                    let _ = me
                        .mx
                        .call(As::Ours(&me.bot()), Method::PUT, &path, Some(b))
                        .await;
                }
                n += 1;
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            let _ = me
                .mx
                .call(
                    As::Ours(&me.bot()),
                    Method::PUT,
                    &path,
                    Some(json!({"typing": false})),
                )
                .await;
        });
        Typing(on)
    }

    /// A greeting, or a message to somebody whose words are all there. false: it takes a model.
    async fn at_once(self: &Arc<Self>, room: &str, text: &str) -> bool {
        let plain = self.with(|d| d.chat(room).mind.is_empty() && d.settings.prompt.is_empty());
        if let Some(t) = greeting(text).filter(|_| plain) {
            self.say(room, t, json!({"text": t})).await;
            return true;
        }
        if self.brief_for(text).is_some() || !self.can_send(text) {
            return false;
        }
        self.unfinished.lock().unwrap().remove(room);
        self.to_send.lock().unwrap().remove(room);
        let mut draft = Draft {
            a: self,
            room,
            to: None,
            id: None,
            shown: String::new(),
            next: Instant::now(),
            gap: 1.2,
        };
        let Some(t) = self.send_straight(room, text, &mut draft).await else {
            return false;
        };
        let by = "langsung, tanpa model AI";
        draft.finish(&t, json!({"text": t, "by": by})).await;
        true
    }

    /// Answers that were being written when HomeSuite ended stand there as if somebody still thought about them.
    pub(super) async fn broken_off(self: Arc<Self>) {
        let Some(room) = self.home().await else {
            return;
        };
        let bot = self.bot();
        let p = format!(
            "/_matrix/client/v3/rooms/{}/messages?dir=b&limit=100",
            enc(&room)
        );
        let Ok(v) = self.mx.call(As::Ours(&bot), Method::GET, &p, None).await else {
            return;
        };
        for id in half_said(&v, &bot) {
            let t = "*(Terputus: VH Suite dimulai ulang sebelum saya selesai menjawab. Tanyakan sekali lagi.)*";
            let c = json!({"msgtype": "m.text", "body": t, "format": "org.matrix.custom.html", "formatted_body": docs::html(t), OWN: {"text": false}});
            let c = json!({"msgtype": "m.text", "body": "…", "m.new_content": c, "m.relates_to": {"rel_type": "m.replace", "event_id": id}, OWN: {"text": false}});
            let token = crate::util::random_token(12);
            let sent = self
                .mx
                .send(&bot, &room, "m.room.message", &token, c, None)
                .await;
            if let Err(e) = sent {
                println!("a broken answer could not be marked: {e}");
            }
        }
    }

    async fn talk(self: &Arc<Self>, room: &str, group: bool, event: &str, text: &str) {
        // what needs no model does not wait behind an answer that takes one minutes
        if !group && self.at_once(room, text).await {
            return;
        }
        // one after the other in a chat; the newest message is part of what is looked at anyway
        let turn = self
            .turns
            .lock()
            .unwrap()
            .entry(room.to_string())
            .or_default()
            .clone();
        let _turn = turn.lock().await;
        let stop = Arc::new(AtomicBool::new(false));
        self.answers
            .lock()
            .unwrap()
            .insert(room.into(), stop.clone());
        let typing = self.typing(room);
        let mut draft = Draft {
            a: self,
            room,
            to: group.then(|| event.to_string()),
            id: None,
            shown: String::new(),
            next: Instant::now(),
            gap: 1.2,
        };
        let r = self.think(room, group, text, &stop, &mut draft).await;
        self.answers.lock().unwrap().remove(room);
        match r {
            Ok((text, by)) => {
                draft.finish(&text, json!({"text": text, "by": by})).await;
            }
            Err(e) if stop.load(Ordering::SeqCst) => {
                // only what was said, and not what it was doing
                let had = draft.shown.strip_suffix(" …").unwrap_or("").to_string();
                let t = if had.is_empty() {
                    "Dihentikan.".to_string()
                } else {
                    format!("{had}\n\n*(dihentikan)*")
                };
                println!("stopped: {e}");
                draft.finish(&t, json!({"text": had})).await;
            }
            Err(e) => {
                println!("no answer: {e}");
                // what a program says of an address on this PC tells nobody anything
                let e = if e.contains("://127.0.0.1") {
                    "Mesin AI di laptop ini berhenti waktu menjawab. Balas *jalankan ulang ai* (atau /ulang), lalu tanyakan sekali lagi.".to_string()
                } else {
                    let mut c = e.chars();
                    c.next().map_or(String::new(), |f| {
                        f.to_uppercase().collect::<String>() + c.as_str()
                    })
                };
                draft
                    .finish(
                        &format!("Belum bisa saya jawab. {e}"),
                        json!({"text": false}),
                    )
                    .await;
            }
        }
        drop(typing);
        let secret = self.with(|d| d.chat(room).secret);
        if !secret && !group {
            self.learn(room, text).await;
        }
    }

    /// which model answers here
    pub(super) async fn mind_for(
        self: &Arc<Self>,
        room: &str,
    ) -> Result<(Mind, Option<Online>), String> {
        let online = self.with(|d| {
            let c = d.chat(room);
            if c.secret {
                return None;
            }
            d.settings
                .online
                .iter()
                .find(|o| o.id == c.mind && !c.mind.is_empty())
                .cloned()
        });
        if let Some(o) = online {
            let m = o.minds()?.into_iter().next();
            return Ok((m.ok_or("nama modelnya kosong")?, Some(o)));
        }
        let Some(model) = self.model() else {
            let doing = self.choosing.lock().unwrap().clone();
            let st = self.engine.state();
            return Err(match doing {
                Some(d) if st.phase == Phase::Fetching && st.size > 0 => {
                    format!("{d} ({} dari {} MB)", st.got >> 20, st.size >> 20)
                }
                Some(d) => d,
                None => format!(
                    "{}. Pengingat, daftar, dan ingatan tetap jalan tanpa itu (tulis *bantuan*).",
                    if self.engine.there() {
                        format!("model AI-nya belum ada. Balas *siapkan* untuk mengunduhnya sekali saja ({})", self.engine.how_much())
                    } else {
                        format!("mesin AI-nya (bin\\llama) belum ada di folder HomeSuite. Jalankan Update.cmd, atau pakai AI online di [halaman Asisten]({}/#model)", page::HERE)
                    }
                ),
            });
        };
        let e = self.engine.clone();
        let m = tokio::task::spawn_blocking(move || e.ready(&model))
            .await
            .unwrap_or_else(|e| Err(e.to_string()))?;
        Ok((m, None))
    }

    fn rules(&self, knows: bool, secret: bool) -> String {
        let today = At::now().day;
        let (memory, near) = self.with(|d| {
            let memory: String = d
                .memory
                .iter()
                .rev()
                .take(80)
                .map(|m| format!("- [{}] {}\n", m.id, m.text))
                .collect();
            let near: String = d
                .between(today, today + 14)
                .iter()
                .take(25)
                .map(|i| format!("- [{}] {}\n", i.id, i.line()))
                .collect();
            (memory, near)
        });
        let mut rules = rules_of(
            &self.person(),
            today,
            knows.then_some((memory, near)),
            secret,
        );
        let own = self.with(|d| d.settings.prompt.clone());
        if !own.is_empty() {
            rules.push_str(&format!(
                "\n\nPETUNJUK DARI {} SENDIRI (ikuti untuk gaya, peran, dan cara menjawab; alat tetap dipakai seperti di atas):\n{own}",
                self.person()
            ));
        }
        rules
    }

    async fn think(
        self: &Arc<Self>,
        room: &str,
        group: bool,
        asked: &str,
        stop: &Arc<AtomicBool>,
        draft: &mut Draft<'_>,
    ) -> Result<(String, String), String> {
        let _talk = self.engine.talking();
        // "ya", after it stopped halfway through a page: what was asked for before goes on
        let before = self.unfinished.lock().unwrap().remove(room);
        let before = before.filter(|_| super::browse::yes(asked));
        // "ke yang WhatsApp", "iya": the message that was asked for before is still to go out
        let waits = self.to_send.lock().unwrap().remove(room);
        let before = before.or_else(|| waits.and_then(|w| goes_on(&w, asked)));
        let asked = before.as_deref().unwrap_or(asked);
        let hush = self.with(|d| d.chat(room).secret);
        // who and what stand in the words themselves: no model is needed for it
        if !group {
            let taken = self.taken.lock().unwrap().remove(room);
            if let Some(o) = taken {
                let t = self.send_offer(room, o, stop, draft).await?;
                return Ok((t, "saran balasan".into()));
            }
            if let Some(r) = self.ideas_for(room, asked, stop, draft).await {
                return r.map(|t| (t, "saran balasan".into()));
            }
            if let Some(r) = self.reply_about(room, asked, stop, draft).await {
                return r.map(|t| (t, "ditulis model AI, dikirim sesudah Anda setuju".into()));
            }
            if let Some(t) = self.send_straight(room, asked, draft).await {
                return Ok((t, "langsung, tanpa model AI".into()));
            }
            if let Some(t) = self.send_above(room, asked, draft).await {
                return Ok((t, "langsung, tanpa model AI".into()));
            }
        }
        // a general question, and an online model that helps: it answers itself
        let by_itself = !group && !hush && self.with(|d| d.chat(room).mind.is_empty());
        if by_itself {
            if let Some(r) = self.by_helper(room, asked, draft).await {
                if stop.load(Ordering::SeqCst) {
                    return Err("stopped".into());
                }
                return Ok(r);
            }
        }
        // the other models of the same service, for when this one has had enough
        let mut others: Vec<Mind> = vec![];
        let (mut mind, online) = self.mind_for(room).await?;
        if let Some(o) = &online {
            others = o.minds()?.into_iter().skip(1).collect();
        }
        let secret = hush;
        let knows = !group && online.as_ref().map_or(true, |o| o.knows);
        let helper = self.helper().filter(|_| mind.local && !secret && !group);
        let skills = self.skills();
        let links = self.with(|d| {
            d.settings
                .links
                .iter()
                .filter(|l| !l.off)
                .cloned()
                .collect::<Vec<_>>()
        });
        let mut tools: Vec<Value> = serde_json::from_str::<Vec<Value>>(TOOLS)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|t| {
                let n = t["function"]["name"].as_str().unwrap_or("");
                (n != "tanya_ai_online" || helper.is_some())
                    && (n != "pakai_skill" || !skills.is_empty())
                    && (n != "layanan" || !links.is_empty())
                    && (knows || !PRIVATE.contains(&n))
                    && !(secret && (OUTSIDE.contains(&n) || ["ingat", "lupakan"].contains(&n)))
            })
            .collect();
        let ctx = if mind.local {
            self.engine.state().ctx.max(4096)
        } else {
            60_000
        };
        // the tools of the services that he names are there at once. They stand behind the others, and take no more than
        // a quarter of what fits
        let letters = ctx as usize / 4 * 3;
        if knows && !secret {
            for l in super::connect::named(&links, asked).into_iter().take(2) {
                tools.extend(super::connect::offer(l, asked, letters / 2).0);
            }
        }
        let mut room_for = ctx - ctx / 8 - tokens(&json!(tools));
        let mut rules = self.rules(knows, secret);
        rules.push_str(&self.aids_told(knows && !secret));
        // what only this question needs stands behind it: the beginning stays the same, and is not read again
        let mut aside = String::new();
        if knows && !secret {
            let l = self.with(|d| super::ways::asked_about(&d.ways, asked));
            if !l.is_empty() {
                aside = format!("\n\n[CHAT {} DENGAN MEREKA:\n{l}]", self.person());
            }
        }
        if asks_who_made_it(asked) {
            aside.push_str(&format!("\n\n[{}]", MAKER.trim()));
        }
        let mut msgs = vec![json!({"role": "system", "content": rules})];
        msgs.extend(self.said(room, room_for, mind.local, knows).await?);
        if msgs.len() < 2 {
            return Err("pesannya kosong".into());
        }
        if mind.local {
            // where it reads slowly, what was said long ago is not worth minutes of waiting
            let most = if self.engine.slow_reader() {
                room_for.min(tokens(&msgs[0]) + TALK_WHERE_SLOW)
            } else {
                room_for
            };
            let mut l = self.kept_from.lock().unwrap();
            let mut begin = l.remove(room);
            keep_from(&mut msgs, most, &mut begin);
            if let Some(b) = begin {
                l.insert(room.into(), b);
            }
        }
        // the person's own words, for what may be typed into a page without a question: not the time that stands in
        // front of them, and not what is put behind them here
        let words: String = msgs
            .iter()
            .filter(|m| m["role"] == "user")
            .map(|m| without_times(&words_of(m)))
            .collect::<Vec<_>>()
            .join("\n");
        add(msgs.last_mut(), &aside);
        if let Some(t) = hint(asked, |n| has(&tools, n)).filter(|_| mind.local) {
            add(msgs.last_mut(), t);
        }
        if let Some(g) = super::skills::guide(&skills, asked).filter(|_| !sends_only(asked)) {
            add(msgs.last_mut(), &format!("\n[{g}]"));
        }
        if mind.local {
            if let Some(k) = super::skills::named(&skills, asked) {
                add(
                    msgs.last_mut(),
                    &format!(
                        "\n[Petunjuk: panggil pakai_skill dengan nama \"{}\" dulu, lalu ikuti.]",
                        k.name
                    ),
                );
            }
            if let Some(t) = self.lessons_for(asked).filter(|_| !group) {
                add(msgs.last_mut(), &t);
            }
        }
        // what was read for this answer may be private; long addresses that were made short; and whether it asked for help
        let (mut sees, mut kept, mut consulted) = (false, vec![], false);
        // was anything written down, changed or made? And was it told already that it was not?
        let mut did = false;
        let mut told = if mind.local && has(&tools, "catat") {
            0
        } else {
            99
        };
        // something is to be ordered, filled in or sent on a page
        let orders = matches!(needs_tool(asked), Some(["browser"]));
        let mut must = false;
        // what the last tool that changed something said, and whether it was asked to speak up already
        let (mut done, mut nudged) = (String::new(), false);
        // what a tool brought and needs no other words
        let mut ready: Option<String> = None;
        // the pieces of documents that it was given; and whether the facts were looked at again
        let mut marks: Vec<(String, String)> = vec![];
        let (checks, mut checked) = (self.with(|d| d.settings.checks), false);
        let mut used: Vec<String> = vec![];
        let (mut leave, mut most) = (super::browse::Leave::default(), 9);
        let mut pages: Vec<(String, String)> = vec![];
        let mut hits: Vec<(String, String)> = vec![];
        let told_it = msgs.iter().filter(|m| m["role"] != "assistant");
        let mut read = Read::new(&told_it.map(words_of).collect::<Vec<_>>().join("\n"));
        // its own answers before this one count too: their addresses were looked at then
        let said_links: String = {
            let l = msgs.iter().filter(|m| m["role"] == "assistant");
            l.map(|m| words_of(m).to_lowercase() + "\n").collect()
        };
        let (mut filled, mut relinked, mut pointed) = (false, false, false);
        let sends = matches!(needs_tool(asked), Some(["kirim_chat" | "kirim_email", ..]));
        let (mut sent, mut kept_back) = (false, false);
        // why a message did not go out
        let mut unsent = String::new();
        let mut last = Said::default();
        for round in 0..30 {
            fit(&mut msgs, room_for);
            let mut body = json!({"messages": msgs});
            if mind.local {
                body["temperature"] = json!(0.4);
                body["top_p"] = json!(0.9);
                body["max_tokens"] = json!(ctx / 5);
                mind.may_think(&mut body);
            }
            // at the end it has to say something
            if round + 1 < most && !tools.is_empty() {
                body["tools"] = json!(tools);
                if std::mem::take(&mut must) {
                    body["tool_choice"] = json!("required");
                } else if let Some(c) =
                    at_once(&mind.model, asked, round, |t| has(&tools, t)).filter(|_| mind.local)
                {
                    body["tool_choice"] = c;
                }
            }
            let mut tries = 0;
            let mut said = loop {
                match self.stream(&mind, body.clone(), stop, draft).await {
                    // an old graphics card or its driver gave up: it starts again, in the end without the card
                    Err(e) if mind.local && tries < 2 && !self.engine.alive() => {
                        println!("the engine went away: {e}");
                        tries += 1;
                        mind = self.mind_for(room).await?.0;
                    }
                    Err(e) if mind.local && e.to_lowercase().contains("compute error") => {
                        println!("the engine could not work it out: {e}");
                        if tries >= 3 {
                            return Err("Mesin AI di laptop ini gagal menghitung (Compute error), juga sesudah dinyalakan ulang. Biasanya memorinya kurang: tutup program lain yang besar, lalu tulis /ulang.".into());
                        }
                        draft.show("*Mesin AI gagal menghitung. Saya nyalakan ulang dengan pengaturan yang lebih aman…*").await;
                        let en = self.engine.clone();
                        let _ = tokio::task::spawn_blocking(move || en.gave_up(&e)).await;
                        tries += 1;
                        mind = self.mind_for(room).await?.0;
                    }
                    Err(e) if !mind.local && !others.is_empty() && e != "stopped" => {
                        println!("{} could not: {e}", mind.model);
                        mind = others.remove(0);
                    }
                    r => break r?,
                }
            };
            if mind.local {
                self.engine.read_at(said.reading);
                println!(
                    "step {round}: {} tokens read, {} known already",
                    said.fresh, said.known
                );
            }
            settle(&mut said, &tools);
            if tells() {
                let l: Vec<String> = said
                    .calls
                    .iter()
                    .map(|c| format!("{}{}", c.name, c.args))
                    .collect();
                println!("step {round}: {:?} {}", said.text, l.join(" | "));
            }
            if round + 1 >= most {
                // enough: what it says now is the answer
                said.calls.clear();
            }
            if said.calls.is_empty() {
                // "buat poster di Canva" is not for the drawing here
                let there = used.iter().any(|u| u.contains("__"));
                let missing =
                    needs_tool(asked).filter(|t| !there && t.iter().any(|t| has(&tools, t)));
                let open = orders && most > 9 && !leave.sent;
                let early = open && says_ordered(&said.text);
                let shy = open
                    && !leave.refused
                    && blames_a_sign_in(&said.text)
                    && self.browser.password() == Some(Password::Besides);
                let could = !pointed
                    && has(&tools, "cari_web")
                    && !looked_up(&used)
                    && sends_him_to_look(&said.text);
                let n = nudge(asked, missing, &said.text, &used, did, &read)
                    .or_else(|| {
                        pointed |= could;
                        could.then(|| LOOK_YOURSELF.into())
                    })
                    .or_else(|| early.then(|| NOT_ORDERED.into()))
                    .or_else(|| shy.then(|| NO_SIGN_IN.into()))
                    .or_else(|| {
                        // it was told what is missing, and gives up or says that it is done
                        let missed = !leave.checked.is_empty() && !filled;
                        let back = open && !leave.refused && (missed || hands_back(&said.text));
                        filled |= back;
                        back.then(|| FILL_IT.into())
                    })
                    .or_else(|| {
                        let l = without_made_up(&said.text, &format!("{said_links}{}", read.text)).1;
                        let again = !l.is_empty() && !relinked && has(&tools, "cari_web");
                        relinked |= again;
                        again.then(|| format!("{MADE_UP} {}. Cari yang benar dengan cari_web dan pakai alamat persis dari hasilnya, atau jawab tanpa tautan.]", l.join(" , ")))
                    });
                let n = n.or_else(|| {
                    let look = checks && !checked && !orders && !sends && mind.local;
                    let odd = || unread(&said.text, asked, &read.text);
                    if look && used.is_empty() && a_fact(asked) && has(&tools, "cari_web") && !odd().is_empty() {
                        checked = true;
                        return Some(CHECK_IT.into());
                    }
                    let l = if look && rests_on(&used) { odd() } else { vec![] };
                    checked |= !l.is_empty();
                    (!l.is_empty()).then(|| format!("[Pesan sistem, bukan dari pemilik: {} tidak ada di bahan yang kamu baca. Periksa lagi bahannya, lalu tulis ulang jawabannya: betulkan yang salah dan buang yang tidak ada di sana.]", l.iter().take(6).cloned().collect::<Vec<_>>().join(", ")))
                });
                let n = n.or_else(|| {
                    let lost = helper.is_some()
                        && !consulted
                        && !orders
                        && !sends
                        && super::helper::stuck(&said.text);
                    let lost = lost && !needs_tool(asked).is_some_and(|t| PRIVATE.contains(&t[0]));
                    consulted |= lost;
                    lost.then(|| ASK_ONLINE.into())
                });
                // the way through a page is long, and small models stop to tell of each step
                if let Some(n) = n.filter(|_| told < if most > 9 { 4 } else { 2 }) {
                    told += 1;
                    must = !n.starts_with(NOTHING_FOUND)
                        && (n == ASK_ONLINE
                            || n == CHECK_IT
                            || missing.is_some()
                            || wants_doing(asked)
                            || n == ONLY_SAID);
                    if tells() {
                        println!("   told: {n}");
                    }
                    msgs.push(json!({"role": "assistant", "content": said.text}));
                    msgs.push(json!({"role": "user", "content": n}));
                    continue;
                }
                if said.text.trim().is_empty() && done.is_empty() && round > 0 && !nudged {
                    nudged = true;
                    msgs.push(json!({"role": "user", "content": SAY_IT}));
                    continue;
                }
                last = said;
                break;
            }
            let calls: Vec<Value> = said
                .calls
                .iter()
                .map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.args.to_string()}}))
                .collect();
            msgs.push(super::llm::took(&said, &calls));
            for c in &said.calls {
                used.push(c.name.clone());
                let what = doing(&c.name, &c.args);
                if !what.is_empty() {
                    draft.next = Instant::now();
                    draft.show(&format!("*{}*", what.replace('*', ""))).await;
                }
                // a model may name one that is not offered here
                let got = if !has(&tools, &c.name) {
                    "Gagal: alat ini tidak bisa dipakai di obrolan ini".into()
                } else if (c.name == "buka_halaman"
                    || c.name == "browser" && c.args["aksi"] == "buka")
                    && !self
                        .may_open(c.args["alamat"].as_str().unwrap_or(""), &msgs)
                        .await
                {
                    "Gagal: alamat ini belum pernah disebut. Cari dulu dengan cari_web, lalu buka salah satu hasilnya.".into()
                } else if c.name == "tanya_ai_online" {
                    consulted = true;
                    let q = c.args["pertanyaan"].as_str().unwrap_or("");
                    // it knows him only if he allowed that
                    let may = match &helper {
                        Some(o) if sees && !o.knows => {
                            let q2 =
                                format!("Boleh saya tanyakan ini ke AI online **{}**?", o.name);
                            self.may(room, &q2, Some(q)).await
                        }
                        _ => Ok(()),
                    };
                    // its own words lose something; where nothing of his chats is in it, the person's go along
                    let plain = !sees
                        && !did
                        && used
                            .iter()
                            .all(|u| ["tanya_ai_online", "cari_web"].contains(&u.as_str()));
                    let full = if plain && q.trim() != asked.trim() {
                        format!("{q}\n\n(Kata-kata asli yang bertanya: {asked})")
                    } else {
                        q.to_string()
                    };
                    match may {
                        Ok(()) => match self.consult(&full, q).await {
                            Ok(t) => {
                                // the larger model's answer is given as it is
                                if plain && needs_tool(asked).map_or(true, |l| l[0] == "cari_web") {
                                    ready = t
                                        .split_once('\n')
                                        .map(|x| x.1.replace(super::helper::CARE, ""));
                                }
                                t
                            }
                            Err(e) => format!("Gagal: {e}."),
                        },
                        Err(e) => format!("Gagal: {e}."),
                    }
                } else if c.name == "layanan" {
                    let name = c.args["nama"].as_str().unwrap_or("");
                    let work = format!("{asked} {}", c.args["tugas"].as_str().unwrap_or(""));
                    match super::connect::named(&links, name).first() {
                        None => {
                            let l: Vec<&str> = links.iter().map(|l| l.name.as_str()).collect();
                            format!(
                                "Gagal: tidak ada layanan {name}. Yang tersambung: {}.",
                                l.join(", ")
                            )
                        }
                        Some(l) => {
                            let (new, rest) = super::connect::offer(l, &work, letters / 2);
                            let begin = super::connect::name_for(l, "");
                            tools.retain(|t| {
                                !t["function"]["name"]
                                    .as_str()
                                    .is_some_and(|n| n.starts_with(&begin))
                            });
                            let names: Vec<String> = new
                                .iter()
                                .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
                                .collect();
                            tools.extend(new);
                            room_for = ctx - ctx / 8 - tokens(&json!(tools));
                            most = most.max(16);
                            let mut t = format!("Sekarang bisa dipanggil: {}.", names.join(", "));
                            if !rest.is_empty() {
                                t.push_str(&format!(" Yang lain di sana: {}; panggil layanan lagi dengan tugas yang menyebutnya kalau perlu.", rest.join(", ")));
                            }
                            t
                        }
                    }
                } else if c.name.contains("__") {
                    most = most.max(16);
                    self.at_service(room, &c.name, &c.args, sees, &mut kept)
                        .await
                        .unwrap_or_else(|e| format!("Gagal: {e}."))
                } else if c.name == "kirim_email" {
                    let known = format!("{words}\n{}", read.text);
                    self.write_mail(room, &c.args, &known, draft)
                        .await
                        .unwrap_or_else(|e| format!("Gagal: {e}."))
                } else if c.name == "kirim_chat" {
                    self.write_to(room, &c.args, draft)
                        .await
                        .unwrap_or_else(|e| format!("Gagal: {e}."))
                } else if c.name == "browser" {
                    // only the page as it is now counts, and it takes more steps than other things
                    most = 26;
                    forget_pages(&mut msgs);
                    self.browse(room, &c.args, &words, &mut leave, draft)
                        .await
                        .unwrap_or_else(|e| format!("Gagal: {e}."))
                } else {
                    let home = c.name == "buka_halaman"
                        && self
                            .browser
                            .is_allowed_home(c.args["alamat"].as_str().unwrap_or(""));
                    let got = if home {
                        let a = json!({"aksi": "buka", "alamat": c.args["alamat"]});
                        self.browse(room, &a, &words, &mut leave, draft)
                            .await
                            .unwrap_or_else(|e| format!("Gagal: {e}."))
                    } else {
                        self.tool(room, &c.name, &c.args, asked).await
                    };
                    // a page that is empty without its scripts, or that only lets browsers in
                    let more = if c.name == "buka_halaman" && has(&tools, "browser") && thin(&got) {
                        let a = json!({"aksi": "buka", "alamat": c.args["alamat"]});
                        self.browse(room, &a, &words, &mut leave, draft).await.ok()
                    } else {
                        None
                    };
                    more.unwrap_or(got)
                };
                if c.name == "browser" {
                    did = true;
                } else if c.name.contains("__") {
                    // a service: what it brings is for the model, and no answer yet
                    did |= !got.starts_with("Gagal");
                } else if !LOOKS.contains(&c.name.as_str()) && !got.starts_with("Gagal") {
                    did = true;
                    done = got.clone();
                }
                if c.name.starts_with("kirim_") {
                    sent |= !got.starts_with("Gagal");
                    // asked, and not allowed
                    kept_back |= got.contains("pemilik ");
                    if let Some(e) = got.strip_prefix("Gagal: ") {
                        unsent = e.trim_end_matches('.').to_string();
                    }
                }
                did |= c.name == "cari_gambar" && !got.starts_with("Gagal");
                ready = ready.or(super::news::as_it_is(&got, asked).map(str::to_string));
                // a search that a larger model did and wrote up needs no second telling
                if c.name == "cari_web" && used.len() == 1 && needs_the_web(asked) {
                    if let Some(t) = got.strip_prefix("Dicari di web oleh ") {
                        let t = t.split_once(":\n").map(|x| x.1);
                        ready = t
                            .and_then(|t| t.rsplit_once("\n\nSumber:"))
                            .map(|x| x.0.to_string());
                    }
                }
                sees |= [
                    "cari_chat",
                    "baca_chat",
                    "lihat_catatan",
                    "periksa_laptop",
                    "cari_dokumen",
                ]
                .contains(&c.name.as_str());
                if c.name == "cari_dokumen" {
                    marks = super::papers::marks(&got);
                }
                let got = if c.name == "cari_web" {
                    super::connect::shorten(&got, &mut kept)
                } else {
                    got
                };
                if stop.load(Ordering::SeqCst) {
                    return Err("stopped".into());
                }
                sources(&c.name, &got, &mut pages, &mut hits);
                read.add(&c.name, &got);
                if tells() {
                    println!("   {} brought {:?}", c.name, docs::cut(&got, 1500));
                }
                msgs.push(
                    json!({"role": "tool", "tool_call_id": c.id, "name": c.name, "content": got}),
                );
            }
            last = said;
            if let Some(t) = ready.take() {
                last.text = t;
                last.cut = false;
                last.looped = false;
                break;
            }
        }
        let mut text = last.text.trim().to_string();
        if text.is_empty() {
            text = if done.is_empty() {
                "Maaf, saya tidak menemukan jawabannya. Coba tulis dengan kata lain.".into()
            } else {
                plainly(&done)
            };
        }
        // "Dicatat.": what exactly, he can see then
        if !done.is_empty() && text.chars().count() < 25 {
            text = plainly(&done);
        }
        text = super::connect::lengthen(&text, &kept);
        if last.looped {
            text.push_str("\n\n*(dihentikan: model mulai mengulang kalimat yang sama. Coba tanyakan dengan kata lain)*");
        } else if last.cut {
            text.push_str(" …\n\n*(terpotong karena terlalu panjang; tulis \"lanjutkan\")*");
        }
        // it wrote the message as its answer, and did not send it: that is the message
        if !group
            && sends
            && !sent
            && !kept_back
            && unsent.is_empty()
            && !last.cut
            && !last.looped
            && matches!(needs_tool(asked), Some(["kirim_chat"]))
            && is_a_message(&text, asked)
        {
            let l = self.whom(asked);
            if !l.is_empty() {
                let t = self.send_text(room, l, &text, draft).await;
                return Ok((t, mind.model.clone()));
            }
        }
        if sends && !sent {
            if says_sent(&text, asked) {
                text = "⚠️ Pesannya BELUM terkirim. Balas *kirim* untuk mencoba lagi; sebelum terkirim saya tampilkan dulu isinya.".into();
            }
            if !unsent.is_empty() && !kept_back && !text.contains(&unsent) {
                text = super::send::not_sent(&unsent);
            }
            if !kept_back {
                self.to_send
                    .lock()
                    .unwrap()
                    .insert(room.into(), asked.into());
            }
        }
        if orders && most > 9 && !leave.sent {
            if says_ordered(&text) {
                text.push_str("\n\n⚠️ Di halaman itu belum ada tombol kirim atau pesan yang ditekan, jadi belum ada yang terkirim.");
            }
            if !leave.refused {
                let mut l = self.unfinished.lock().unwrap();
                l.insert(room.into(), asked.into());
            }
        }
        if mind.local && needs_the_web(asked) && looked_up(&used) {
            let l = unread(&text, asked, &read.text).join(", ");
            if !l.is_empty() && read.web {
                text.push_str(&format!("\n\n⚠️ {l} tidak ada di halaman yang saya baca, jadi mungkin sudah tidak berlaku."));
            } else if !l.is_empty() {
                text.push_str(&format!("\n\n⚠️ Pencarian di internet sedang gagal. {l} hanya dari ingatan model, jadi mungkin sudah tidak berlaku."));
            }
        }
        // asked to look again, it says so still
        if checked && !needs_the_web(asked) && rests_on(&used) {
            let l = unread(&text, asked, &read.text);
            if !l.is_empty() {
                text.push_str(&format!(
                    "\n\n⚠️ Belum cocok dengan sumbernya: {}. Periksa sendiri sebelum dipakai.",
                    l.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
                ));
            }
        }
        if let Some(t) = super::papers::under(&text, &marks) {
            text.push_str(&format!("\n\n{t}"));
        }
        let known = format!(
            "{said_links}{}{}",
            read.text,
            kept.join("\n").to_lowercase()
        );
        let (clean, gone) = without_made_up(&text, &known);
        if !gone.is_empty() {
            println!("addresses it made up: {}", gone.join(" "));
            text = clean + "\n\n⚠️ Tautan yang tidak ada di hasil yang saya baca sudah saya hapus.";
        }
        let from = if pages.is_empty() { hits } else { pages };
        let from: Vec<String> = from
            .iter()
            .filter(|(_, u)| !text.contains(u.as_str()))
            .take(4)
            .map(|(t, u)| (t, super::connect::lengthen(u, &kept)))
            .filter(|(_, u)| !text.contains(u.as_str()))
            .map(|(t, u)| format!("[{}]({u})", t.replace(['[', ']', '*'], "")))
            .collect();
        if !from.is_empty() {
            text.push_str(&format!("\n\nSumber: {}", from.join(" · ")));
        }
        let by = match &online {
            Some(o) => format!("☁ {} · {} · lewat internet", o.name, mind.model),
            None => format!(
                "di laptop · {} · {} · {:.0} token/detik{}",
                self.engine.name_of(&mind.model),
                match self.engine.state().device.as_str() {
                    "" | "prosesor saja" => "CPU",
                    _ => "GPU",
                },
                last.speed,
                match &helper {
                    _ if secret => " · 🔒 rahasia".to_string(),
                    Some(o) if consulted || read.text.contains(ONLINE_SAID) =>
                        format!(" · dibantu ☁ {}", o.name),
                    _ => String::new(),
                }
            ),
        };
        Ok((text, by))
    }

    /// Only addresses that somebody or something here has named are opened, and never one that the model made up: a page
    /// that it reads could otherwise talk it into carrying what it knows to somewhere else in an address.
    async fn may_open(&self, url: &str, msgs: &[Value]) -> bool {
        if self.browser.is_allowed_home(url) {
            return true;
        }
        let named: String = msgs
            .iter()
            .filter(|m| m["role"] == "user" || m["role"] == "tool")
            .map(words_of)
            .collect::<Vec<String>>()
            .join("\n");
        if named_in(url, &named) {
            return true;
        }
        // the front page of a site that the search engine knows carries nothing
        let host = bare_address(url);
        if host.contains(['/', '?', '#', ':', '@']) || host.split('.').count() > 4 {
            return false;
        }
        self.search_web(&host)
            .await
            .is_ok_and(|t| named_in(&host, &t))
    }

    /// what says that the answer being made in this chat is no longer wanted
    pub(super) fn stop_of(&self, room: &str) -> Arc<AtomicBool> {
        let all = self.answers.lock().unwrap();
        all.get(room).cloned().unwrap_or_default()
    }

    /// asks the model; what it writes is shown meanwhile
    pub(super) async fn stream(
        self: &Arc<Self>,
        mind: &Mind,
        body: Value,
        stop: &Arc<AtomicBool>,
        draft: &mut Draft<'_>,
    ) -> Result<Said, String> {
        let text = Arc::new(Mutex::new(String::new()));
        let read = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let (m, s, t, r) = (mind.clone(), stop.clone(), text.clone(), read.clone());
        let mut run = tokio::task::spawn_blocking(move || {
            llm::ask(&m, body, &s, &mut |b| match b {
                Bit::Text(p) => t.lock().unwrap().push_str(p),
                Bit::Reading(n) => r.store(n, Ordering::Relaxed),
                Bit::Thinking => {}
            })
        });
        let begun = Instant::now();
        loop {
            tokio::select! {
                r = &mut run => return r.unwrap_or_else(|e| Err(e.to_string())),
                _ = tokio::time::sleep(Duration::from_millis(200)) => {
                    // the engine says nothing while it reads: that is no reason to wait for it
                    if stop.load(Ordering::SeqCst) {
                        return Err("stopped".into());
                    }
                    let now = without_times(&text.lock().unwrap());
                    // a short answer comes in one piece
                    if begun.elapsed() > Duration::from_millis(900) && now.chars().count() > 12 && !may_be_call(&now) {
                        draft.show(&format!("{now} …")).await;
                    } else if now.is_empty() && begun.elapsed() > Duration::from_secs(12) && (draft.id.is_none() || !draft.shown.ends_with(" …")) {
                        let n = read.load(Ordering::Relaxed) / 10 * 10;
                        draft.show(&if (1..100).contains(&n) {
                            format!("{READS} {n}%. Tulis *stop* untuk berhenti.")
                        } else {
                            THINKS.into()
                        }).await;
                    }
                }
            }
        }
    }

    /// the talk so far, as the model takes it
    /// The last answer that says something, for whoever wants it sent on. None as well where a file came after it: that
    /// was not looked at yet.
    pub(super) async fn last_answer(self: &Arc<Self>, room: &str) -> Option<String> {
        let (bot, owner) = (self.bot(), self.owner());
        let p = format!(
            "/_matrix/client/v3/rooms/{}/messages?dir=b&limit=100",
            enc(room)
        );
        let v = self
            .mx
            .call(As::Ours(&bot), Method::GET, &p, None)
            .await
            .ok()?;
        let l = messages(v["chunk"].as_array()?, &bot, &owner, false, &|u| u.into());
        answer_in(&l)
    }

    async fn said(
        self: &Arc<Self>,
        room: &str,
        most: usize,
        local: bool,
        knows: bool,
    ) -> Result<Vec<Value>, String> {
        let bot = self.bot();
        let owner = self.owner();
        let mut events: Vec<Value> = vec![];
        let mut at = String::new();
        // enough for the longest talk that fits; answers that grew are many events
        for _ in 0..3 {
            let mut p = format!(
                "/_matrix/client/v3/rooms/{}/messages?dir=b&limit=100",
                enc(room)
            );
            if !at.is_empty() {
                p.push_str(&format!("&from={}", enc(&at)));
            }
            let v = self
                .mx
                .call(As::Ours(&bot), Method::GET, &p, None)
                .await
                .map_err(|e| e.to_string())?;
            let l = v["chunk"].as_array().cloned().unwrap_or_default();
            let n: usize = turns(&events, &bot, &owner, knows, &|u| u.into())
                .iter()
                .map(|t| t.text.len())
                .sum();
            let done = l.is_empty() || n / 3 > most;
            events.extend(l);
            match v["end"].as_str() {
                Some(e) if !done => at = e.into(),
                _ => break,
            }
        }
        let names: HashMap<String, String> = self
            .rooms
            .lock()
            .unwrap()
            .get(room)
            .map(|r| r.people.clone().into_iter().collect())
            .unwrap_or_default();
        let l = turns(&events, &bot, &owner, knows, &|u| {
            names
                .get(u)
                .filter(|n| !n.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    u.trim_start_matches('@')
                        .split(':')
                        .next()
                        .unwrap_or("")
                        .into()
                })
        });
        let n = l.len();
        let mut out = vec![];
        let mut pictures = 0;
        for (i, t) in l.into_iter().enumerate().rev() {
            if t.mine {
                out.push(json!({"role": "assistant", "content": t.text}));
                continue;
            }
            let mut text = t.text;
            let mut parts = vec![];
            // files of long ago are no longer looked at
            for f in t.files.iter().rev().filter(|_| n - i <= 6) {
                match f.kind {
                    "suara" => match self.heard(f, super::senses::HEARD_HERE).await {
                        Ok(t) => text = text.replacen("[pesan suara]", &t, 1),
                        Err(e) => {
                            text.push_str(&format!("\n[pesan suaranya tidak bisa didengar: {e}]"))
                        }
                    },
                    "gambar" | "video" if pictures < 2 => {
                        if f.kind == "video" {
                            text.push_str("\n[gambar yang menyertai pesan ini: empat potongan video itu, berurutan]");
                            if let Ok(t) = self.heard(f, 600).await {
                                text.push_str(&format!(
                                    "\n[terdengar di videonya: {}]",
                                    docs::cut(&t, 4000)
                                ));
                            }
                        }
                        if local && !self.engine.state().eyes {
                            text.push_str(
                                "\n[gambarnya tidak bisa dilihat: model ini hanya membaca tulisan]",
                            );
                            continue;
                        }
                        match self.picture(f).await {
                            Ok(p) => {
                                parts.push(json!({"type": "image_url", "image_url": {"url": p}}));
                                pictures += 1;
                            }
                            Err(e) => {
                                text.push_str(&format!("\n[gambarnya tidak bisa dibuka: {e}]"))
                            }
                        }
                    }
                    "file" => {
                        let most = if local { most * 3 / 2 } else { 60_000 };
                        match self.document(f, most.min(60_000)).await {
                            Ok(d) => text
                                .push_str(&format!("\n<file nama=\"{}\">\n{d}\n</file>", f.name)),
                            Err(e) => text.push_str(&format!(
                                "\n[isi file {} tidak bisa dibaca: {e}]",
                                f.name
                            )),
                        }
                    }
                    _ => {}
                }
            }
            out.push(if parts.is_empty() {
                json!({"role": "user", "content": text})
            } else {
                parts.insert(0, json!({"type": "text", "text": text}));
                json!({"role": "user", "content": parts})
            });
        }
        out.reverse();
        Ok(out)
    }

    /// did the person say something about themself that is worth keeping? Looked at after the answer, on this PC
    async fn learn(self: &Arc<Self>, room: &str, text: &str) {
        // One that was cut off, because the next question came, is looked at together with this one.
        let all = {
            let mut l = self.to_learn.lock().unwrap();
            if about_oneself(text) {
                l.push(text.to_string());
            }
            let old = l.len().saturating_sub(6);
            l.drain(..old);
            l.clone()
        };
        let Some(model) = self.model() else { return };
        if all.is_empty() {
            return;
        }
        let text = &all.join("\n");
        let known: String = self.with(|d| {
            d.memory
                .iter()
                .rev()
                .take(60)
                .map(|m| format!("- {}\n", m.text))
                .collect()
        });
        let rules = LEARN.replace("{nama}", &self.person()).replace(
            "{ingatan}",
            if known.is_empty() {
                "(belum ada)\n"
            } else {
                &known
            },
        );
        let msgs = json!([{"role": "system", "content": rules}, {"role": "user", "content": text}]);
        let e = self.engine.clone();
        e.reading.store(false, Ordering::SeqCst);
        let r = tokio::task::spawn_blocking(move || {
            let mind = e.ready(&model)?;
            llm::fill(&mind, msgs, "ingatan", LEARN_FORM, 200, &e.reading)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let v = match r {
            Ok((v, _)) => v,
            Err(e) => {
                println!("what was said is looked at later: {e}");
                return;
            }
        };
        self.to_learn.lock().unwrap().retain(|t| !all.contains(t));
        let mut said = vec![];
        let mut ids = vec![];
        for f in v["ingat"].as_array().into_iter().flatten().take(3) {
            let f = f.as_str().unwrap_or("").trim();
            if really_said(f, text) {
                if let Some(id) = self.remember(f, "obrolan") {
                    said.push(f.replace('*', ""));
                    ids.push(id);
                }
            }
        }
        if !said.is_empty() {
            self.put(
                room,
                "m.notice",
                &format!("Saya ingat: {}", said.join(" ")),
                json!({"text": false, "items": ids}),
            )
            .await;
        }
    }
}

const LEARN: &str = include_str!("ingat.txt");
const LEARN_FORM: &str = r#"{"type":"object","additionalProperties":false,"required":["ingat"],"properties":{"ingat":{"type":"array","maxItems":3,"items":{"type":"string","maxLength":160}}}}"#;

/// Does it say something of the one who writes? Only a first look, so that not every message is given to the model, which
/// decides: "tesis saya tentang ..." as much as "aku alergi udang". A question or an order may hold a statement too.
fn about_oneself(text: &str) -> bool {
    static ME: OnceLock<Regex> = OnceLock::new();
    static TO_ME: OnceLock<Regex> = OnceLock::new();
    let n = text.chars().count();
    if !(12..=1500).contains(&n) {
        return false;
    }
    let me = ME.get_or_init(|| {
        Regex::new(r"\b(?:aku|saya|gue|gua|gw|aq|kami|i|i'm|my|me|namaku|(?:istri|suami|pacar|pasangan|anak|mama|papa|ibu|ayah|bapak|adik|kakak|teman|bos|dosen|rumah|kantor|kampus|tesis|skripsi|kerjaan|hobi|kucing|anjing|mobil|motor|laptop|usaha|toko)(?:ku|nya saya)|(?:istri|suami|pacar|anak) (?:saya|gue|gw))\b").unwrap()
    });
    // the one who writes, but only as the one for whom something is done or who wants it
    let to_me = TO_ME.get_or_init(|| {
        Regex::new(r"\b(?:untuk|buat|ke|kepada|pada|bantu|bantuin|beri|berikan|kasih|kasi|ingatkan|ingetin|tunjukkan|tunjukin|tampilkan|jelaskan|dari|chat|pesan|jadwal|email|catatan) (?:ke |pada |kepada )?(?:aku|saya|gue|gw)\b|\b(?:aku|saya|gue|gw) (?:mau|ingin|pengen|pengin|minta|perlu|butuh|harus|bisa|boleh)\b|\b(?:apa|apakah|kapan|berapa|di mana|dimana|kenapa|gimana|bagaimana) (?:aku|saya|gue|gw)\b").unwrap()
    });
    text.to_lowercase()
        .split_inclusive(['.', '!', '?', '\n', ','])
        .filter(|s| !s.trim_end().ends_with('?'))
        .any(|s| {
            let s = to_me.replace_all(s, " ");
            me.is_match(&s) && s.split_whitespace().count() >= 2
        })
}

/// most of what is to be remembered stands in the message itself
fn really_said(fact: &str, text: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 3)
            .map(|w| w.trim_end_matches("nya").trim_end_matches("ku").to_string())
            .collect()
    };
    let all = words(text);
    let f = words(fact);
    if f.is_empty() {
        return false;
    }
    let hits = f
        .iter()
        .filter(|w| {
            all.iter()
                .any(|x| x == *w || x.contains(w.as_str()) || w.contains(x.as_str()))
        })
        .count();
    hits * 5 >= f.len() * 2
}

/// ASISTEN_CERITA, for the trial: each step on the way to an answer stands in the log
fn tells() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("ASISTEN_CERITA").is_some())
}

struct Typing(Arc<AtomicBool>);

impl Drop for Typing {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// which pages an answer rests on
fn sources(
    name: &str,
    got: &str,
    pages: &mut Vec<(String, String)>,
    hits: &mut Vec<(String, String)>,
) {
    if name == "buka_halaman" && !got.starts_with("Gagal") {
        let line = |k: &str| {
            got.lines()
                .take(3)
                .find_map(|l| l.strip_prefix(k))
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let (title, url) = (line("Judul:"), line("Alamat:"));
        if !url.is_empty() && !pages.iter().any(|p| p.1 == url) {
            let host = url
                .split("://")
                .nth(1)
                .and_then(|r| r.split('/').next())
                .unwrap_or("")
                .trim_start_matches("www.")
                .to_string();
            pages.push((
                if title.is_empty() {
                    host
                } else {
                    title.chars().take(60).collect()
                },
                url,
            ));
        }
    } else if name == "cari_web" {
        let mut title = String::new();
        for l in got.lines() {
            let t = l.trim();
            if let Some((n, x)) = t.split_once(". ") {
                if !l.starts_with(' ') && n.parse::<u32>().is_ok() {
                    title = x.chars().take(60).collect();
                    continue;
                }
            }
            if t.starts_with("http") && !title.is_empty() && hits.len() < 3 {
                hits.push((std::mem::take(&mut title), t.to_string()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_answer_that_goes_on() {
        let t = |mine, text: &str, file: bool| Turn {
            mine,
            text: text.into(),
            files: if file {
                file_in(&json!({"msgtype": "m.file", "url": "mxc://a/b", "body": "Paper.pdf"}))
                    .into_iter()
                    .collect()
            } else {
                vec![]
            },
        };
        let sum = "PZ, ini rangkuman 5 poin dari paper \"Addressing Data Scarcity\"";
        let mut l = vec![
            t(
                true,
                "Proposal untuk JnJ Dental Group bertujuan otomasi",
                false,
            ),
            t(
                false,
                "kirim chat ke PZ (WA) 5 kalimat summary pdf ini",
                true,
            ),
            t(true, sum, false),
            t(false, "kirim ke PZ", false),
            t(
                true,
                "Boleh saya kirim ini atas nama Anda ke **PZ** (WhatsApp)?",
                false,
            ),
            t(false, "tidak", false),
            t(true, "Baik, tidak jadi saya kirim.", false),
            t(false, "kirim rangkuman ini ke PZ (WA)", false),
        ];
        assert_eq!(answer_in(&l).as_deref(), Some(sum));
        // a new file is not summed up yet
        l.push(t(false, "", true));
        assert_eq!(answer_in(&l), None);
        assert!(is_a_message(
            sum,
            "kirim chat ke PZ (WA) 5 kalimat summary pdf ini"
        ));
        for no in [
            "Maaf, saya tidak bisa membuka file pdf itu sekarang.",
            "Apakah pesan ini sudah benar dan boleh saya kirimkan?",
            "Pesannya sudah saya kirim ke PZ lewat WhatsApp tadi.",
        ] {
            assert!(
                !is_a_message(no, "kirim chat ke PZ: summary pdf ini"),
                "{no}"
            );
        }
    }

    use super::*;

    fn say(id: &str, who: &str, body: &str) -> Value {
        json!({"type": "m.room.message", "event_id": id, "sender": who, "origin_server_ts": 1798182600000i64, "content": {"msgtype": "m.text", "body": body}})
    }

    #[test]
    fn a_long_talk_where_it_reads_slowly() {
        let mut l = vec![json!({"role": "system", "content": "aturan"})];
        for i in 0..20 {
            l.push(json!({"role": "user", "content": format!("{i} {}", "kata ".repeat(100))}));
            l.push(json!({"role": "assistant", "content": "jawaban ".repeat(50)}));
        }
        l.push(json!({"role": "user", "content": "x".repeat(9000)}));
        let last = l.last().cloned();
        forget_old(&mut l, 1500);
        // the question itself stays whole, however long it is
        assert!(l.len() <= 4 && l[0]["role"] == "system" && l[1]["role"] == "user");
        assert_eq!(l.last().cloned(), last);
    }

    #[test]
    fn a_long_talk_begins_at_the_same_place() {
        let mut all = vec![json!({"role": "system", "content": "aturan"})];
        let (mut begin, mut starts, mut most) = (None, vec![], 0);
        for i in 0..60 {
            all.push(json!({"role": "user", "content": format!("[{i}] {}", "kata ".repeat(40))}));
            let mut l = all.clone();
            keep_from(&mut l, 2000, &mut begin);
            assert_eq!((&l[1]["role"], l.last()), (&json!("user"), all.last()));
            most = most.max(l.iter().map(tokens).sum::<usize>());
            starts.push(words_of(&l[1]));
            all.push(json!({"role": "assistant", "content": "jawab ".repeat(30)}));
        }
        assert!(most <= 2000, "{most}");
        starts.dedup();
        // some ten questions go by before it begins anew
        assert!(starts.len() > 2 && starts.len() < 10, "{}", starts.len());
        let rules = rules_of("Dedy", 20_000, Some(("- a\n".into(), String::new())), false);
        // each place is filled in, on every system
        assert!(
            rules.contains("Dedy:\n- a\n") && rules.contains("(belum ada)"),
            "{rules}"
        );
        assert!(
            !format!("{rules}{LEARN}{TOOLS}").contains('\r') && !rules.contains(['{', '}']),
            "{rules}"
        );
    }

    #[test]
    fn greetings_and_broken_answers() {
        for t in [
            "halo",
            "Hai!",
            "halo asisten",
            "selamat pagi",
            "Assalamualaikum",
        ] {
            assert!(greeting(t).is_some(), "{t}");
        }
        for t in [
            "halo besok ada apa",
            "malam",
            "selamat ulang tahun",
            "",
            "pagi atau sore?",
        ] {
            assert!(greeting(t).is_none(), "{t}");
        }
        let m = |id: &str, t: &str| json!({"event_id": id, "type": "m.room.message", "sender": "@a:x", "content": {"body": t}});
        let e = |of: &str, t: &str| json!({"event_id": "$e", "type": "m.room.message", "sender": "@a:x", "content": {"body": "…", "m.new_content": {"body": t}, "m.relates_to": {"rel_type": "m.replace", "event_id": of}}});
        let v = json!({"chunk": [
            m("$4", "*Berpikir…*"), e("$3", "Selesai."), e("$3", "Selesa …"), m("$3", "*Berpikir…*"),
            e("$2", "Besok ada …"), m("$2", "*Berpikir…*"), m("$1", "Dicatat")]});
        assert_eq!(half_said(&v, "@a:x"), ["$4", "$2"]);
        assert!(half_said(&v, "@b:x").is_empty());
    }

    #[test]
    fn what_was_spoken_is_part_of_the_talk() {
        let (bot, me) = ("@asisten:x", "@dedy:x");
        let voice = |id: &str| json!({"type": "m.room.message", "event_id": id, "sender": me, "origin_server_ts": 1, "content": {"msgtype": "m.audio", "body": "suara.ogg", "url": "mxc://x/a", "org.matrix.msc3245.voice": {}}});
        let note = |id: &str, words: &str| {
            let mut n = say("$n", bot, "🎤");
            n["content"][OWN] = json!({"text": false, "heard": id, "words": words});
            n
        };
        let l = [
            note("$3", "ingatkan jam 9 malam tidur"),
            voice("$3"),
            voice("$2"),
            note("$1", "besok ada rapat apa saja"),
            voice("$1"),
        ];
        let t = turns(&l, bot, me, true, &|u| u.into());
        assert_eq!(t.len(), 1);
        // the order is not part of it, and what was not heard yet still has its sound
        assert!(t[0].text.contains("] besok ada rapat apa saja\n["), "{t:?}");
        assert!(t[0].text.ends_with("] [pesan suara]") && t[0].files.len() == 1);
    }

    #[test]
    fn a_list_is_part_of_the_talk_for_one_that_may_know_it() {
        let (bot, me) = ("@asisten:x", "@dedy:x");
        let mut list = say("$2", bot, "**Jadwal besok**\n- Rapat");
        list["content"][OWN] =
            json!({"text": false, "notes": "Jadwal besok\n- Rapat", "asked": "$1"});
        let l = [
            say("$3", me, "yang itu di mana?"),
            list,
            say("$1", me, "besok ada apa?"),
        ];
        let t = turns(&l, bot, me, true, &|u| u.into());
        assert!(
            t.len() == 3 && t[1].mine && t[1].text.ends_with("- Rapat"),
            "{t:?}"
        );
        let t = turns(&l, bot, me, false, &|u| u.into());
        assert!(t.len() == 1 && !t[0].text.contains("besok"), "{t:?}");
    }

    #[test]
    fn a_talk_out_of_events() {
        let (bot, me) = ("@asisten:x", "@dedy:x");
        let mut grown = say("$g", bot, "Be …");
        grown["content"][OWN] = json!({"text": false});
        let edit = json!({"type": "m.room.message", "event_id": "$h", "sender": bot, "origin_server_ts": 1, "content": {"body": "…", OWN: {"text": false},
            "m.relates_to": {"rel_type": "m.replace", "event_id": "$g"}, "m.new_content": {"msgtype": "m.text", "body": "Besok kosong.\n\nSumber", OWN: {"text": "Besok kosong.", "by": "di laptop"}}}});
        let mut note = say("$n", bot, "Dicatat: Rapat");
        note["content"][OWN] = json!({"text": false, "items": ["ab"]});
        let mut fresh = say("$f", bot, "Obrolan baru.");
        fresh["content"][OWN] = json!({"text": false, "new": true});
        // the newest first
        let l = [
            say("$6", me, "dan lusa?"),
            edit,
            grown,
            note,
            say("$3", me, "maksudku yang di rumah"),
            say("$2", me, "gimana besok"),
            say("$1", me, "ingatkan jam 9 malam tidur"),
            say("$0", bot, "tanpa pertanyaan"),
            fresh,
            say("$a", me, "yang lama"),
        ];
        let t = turns(&l, bot, me, true, &|u| u.into());
        let short: Vec<(bool, String)> = t
            .iter()
            .map(|t| (t.mine, t.text.split("] ").collect::<Vec<_>>().join("|")))
            .collect();
        assert_eq!(t.len(), 3, "{short:?}");
        assert!(
            !t[0].mine
                && t[0].text.contains("gimana besok\n[")
                && t[0].text.ends_with("] maksudku yang di rumah")
        );
        assert_eq!((t[1].mine, t[1].text.as_str()), (true, "Besok kosong."));
        assert!(t[2].text.ends_with("] dan lusa?"));
    }

    #[test]
    fn calls_written_as_text() {
        let tools: Vec<Value> = serde_json::from_str(TOOLS).unwrap();
        let c = |s: &str| call_in(s, &tools).map(|c| (c.name, c.args));
        assert_eq!(
            c("hitung(rumus=\"17.5% * 48250000\")"),
            Some(("hitung".into(), json!({"rumus": "17.5% * 48250000"})))
        );
        assert_eq!(
            c("hitung( (487500 - 200000) / 2 )"),
            Some(("hitung".into(), json!({"rumus": "(487500 - 200000) / 2"})))
        );
        assert_eq!(
            c("Cari_web(\"harga emas\")"),
            Some(("cari_web".into(), json!({"kata": "harga emas"})))
        );
        assert_eq!(
            c("```json\n{\"name\": \"cari_web\", \"arguments\": {\"kata\": \"x\"}}\n```"),
            Some(("cari_web".into(), json!({"kata": "x"})))
        );
        assert_eq!(c("Saya cari dulu (sebentar)"), None);
        assert_eq!(c("rm_semua(\"x\")"), None);
        assert!(
            may_be_call("cari_we")
                && may_be_call("Cari_web(\"a")
                && !may_be_call("Cari di sini")
                && !may_be_call("Hitung-hitungannya")
        );
    }

    #[test]
    fn calls_as_gemma_writes_them() {
        let tools: Vec<Value> = serde_json::from_str(TOOLS).unwrap();
        let c = |s: &str| call_in(s, &tools).map(|c| (c.name, c.args));
        for (s, name, args) in [
            ("cari_web{kata:<|\"|>rekomendasi menu seafood, Jakarta<|\"|>}", "cari_web", json!({"kata": "rekomendasi menu seafood, Jakarta"})),
            ("[Jum 25 Des 09:10] Pak Andi bilang apa?\ncari_chat{chat:<|\"|>Pak Andi<|\"|>,kata:<|\"|>harga<|\"|>}", "cari_chat", json!({"chat": "Pak Andi", "kata": "harga"})),
            ("hitung( (487500 - 200000) / 2 )", "hitung", json!({"rumus": "(487500 - 200000) / 2"})),
            ("Cari_web(\"lomba bulan Maret\")", "cari_web", json!({"kata": "lomba bulan Maret"})),
            ("call:cari_web{\"kata\": \"kurs dolar\"}", "cari_web", json!({"kata": "kurs dolar"})),
        ] {
            assert_eq!(c(s), Some((name.to_string(), args)), "{s}");
        }
        for s in [
            "Harga (termasuk pajak) 45 juta",
            "Saya sudah cek (di chat).",
            "Coba `lihat_catatan` untuk melihatnya.",
        ] {
            assert_eq!(c(s), None, "{s}");
        }
    }

    #[test]
    fn answers_without_the_time_in_front() {
        for (s, want) in [
            (
                "[Jum 25 Des 09:10] Tugasnya sudah selesai.",
                "Tugasnya sudah selesai.",
            ),
            ("[2026-12-25 09:10] Halo", "Halo"),
            ("[09:10] Oke\n\n[Jum 25 Des 09:10] Lagi", "Oke\n\nLagi"),
            (
                "[Penerima] isi sendiri\n[ ] tugas",
                "[Penerima] isi sendiri\n[ ] tugas",
            ),
        ] {
            assert_eq!(without_times(s), want);
        }
    }

    #[test]
    fn what_has_to_be_looked_up() {
        for s in [
            "siapa presiden Indonesia sekarang?",
            "harga emas antam hari ini berapa?",
            "cuaca Bandung besok gimana?",
            "kurs dolar",
            "HP Samsung terbaru apa?",
            "ada rekomendasi restoran seafood di Bandung?",
        ] {
            assert!(needs_the_web(s), "{s}");
        }
        for s in [
            "Pak Andi bilang apa soal harga?",
            "apa bedanya RAM dan VRAM?",
            "senin aku ada apa?",
            "tuliskan pesan ke Bu Ratna soal harga baru",
            "siapa nama pasanganku?",
            "[foto] harganya berapa ini",
            "ada saran menu?",
            "lomba apa yang masih buka bulan Maret?",
        ] {
            assert!(!needs_the_web(s), "{s}");
        }
    }

    #[test]
    fn only_addresses_that_were_named() {
        let t = "buka https://www.detik.com/a/b?x=1 ya\nHasil: https://id.wikipedia.org/wiki/Borobudur\nlihat Tokopedia.com";
        for u in [
            "https://www.detik.com/a/b?x=1",
            "detik.com/a",
            "https://detik.com/",
            "https://id.wikipedia.org/wiki/Borobudur#Sejarah",
            "https://www.tokopedia.com",
        ] {
            assert!(named_in(u, t), "{u}");
        }
        for u in [
            "https://detik.com/a/b?x=12345",
            "https://jahat.com/?q=kode",
            "wikipedia.org",
            "etik.com",
            "",
            "a",
        ] {
            assert!(!named_in(u, t), "{u}");
        }
    }

    #[test]
    fn talk_of_the_pc() {
        for s in [
            "laptopku kok lemot ya",
            "ada service apa aja yang jalan di windows yang nggak kupakai?",
            "gimana biar laptop hemat baterai",
        ] {
            assert!(about_the_pc(s), "{s}");
        }
        for s in [
            "harga laptop gaming berapa",
            "besok bawa laptop ke rapat",
            "baterai jam tanganku habis",
        ] {
            assert!(!about_the_pc(s), "{s}");
        }
    }

    #[test]
    fn asked_to_do_something() {
        for s in [
            "tandai tugas mockup selesai dong",
            "batalin rapat senin",
            "btw jumat depan aku cuti, tolong dicatat ya",
        ] {
            assert!(wants_doing(s), "{s}");
        }
        for s in [
            "rapatnya udah dicatat belum?",
            "senin aku ada apa",
            "harga emas",
        ] {
            assert!(!wants_doing(s), "{s}");
        }
    }

    #[test]
    fn what_was_not_done() {
        for s in [
            "Tugas \"Revisi mockup booking\" sudah selesai.",
            "Oke, saya catat: ketemu notaris.",
            "Sudah diingat.",
            "Baik, jadwalnya sudah saya pindahkan ke Rabu.",
            "Sudah saya simpan.",
            "Rapat proposal dengan Pak Andi tanggal 28 dibatalkan.",
            "jadwal \"Rapat\" di CV Maju Jaya diubah menjadi Rabu jam 13:00.",
        ] {
            assert!(claims(s), "{s}");
        }
        for s in [
            "Senin kamu ada rapat dengan Pak Andi jam 10.",
            "Harga emas hari ini Rp2.514.000.",
            "Sudah makan belum?",
            "Pak Andi bilang harga segitu masih berat.",
            "Mau saya catat?",
            "1. Data pasien disimpan di klinik sendiri, tidak dikirim ke mana pun.\n2. Tetap jalan tanpa internet.\n3. Tidak ada biaya bulanan.",
            "Pesan yang dihapus tidak bisa dikembalikan.",
        ] {
            assert!(!claims(s), "{s}");
        }
        assert!(sends_him_to_look("Saya tidak menemukannya di catatan. Saya sarankan untuk mencari informasi ini di internet."));
        assert!(sends_him_to_look("Coba cek langsung di Google ya."));
        for s in [
            "Saya sudah mencari di internet: tahunnya 1814.",
            "Mau saya cari di internet?",
            "Coba kata kunci lain ya.",
        ] {
            assert!(!sends_him_to_look(s), "{s}");
        }
    }

    #[test]
    fn what_takes_a_tool() {
        for (q, t) in [
            (
                "buatin word surat izin tidak masuk kerja tanggal 28",
                Some("buat_dokumen"),
            ),
            (
                "tolong bikin presentasi 5 slide soal AI klinik gigi",
                Some("buat_dokumen"),
            ),
            ("bisa jadikan PDF nggak?", Some("buat_dokumen")),
            ("buatkan gambar merry chrismas untuk saya", Some("buat_gambar")),
            (
                "buatkan html merry chrismas untuk saya kemudian screenshot dan tampilkan ke saya sekarang",
                Some("buat_gambar"),
            ),
            ("berapa 17,5% dari 48.250.000?", Some("hitung")),
            ("cari si google siapa itu hachimi dan tunjukkan gambarnya", Some("cari_gambar")),
            (
                "kirim WA ke Ko Max bilang mockupnya udah jadi",
                Some("kirim_chat"),
            ),
            ("tolong balesin Rina: oke jam 4", Some("kirim_chat")),
            (
                "kirim email ke budi@contoh.com, bilang proposalnya sudah siap",
                Some("kirim_email"),
            ),
            ("rangkum email hari ini", Some("baca_chat")),
            ("masukkan jadwal dari email ke catatan", Some("baca_chat")),
            ("ada email penting?", Some("baca_chat")),
            ("tuliskan pesan buat dikirim ke Bu Ratna", None),
            ("kirim file itu ke sini", None),
            ("Ko Max kirim apa ke aku kemarin?", Some("cari_chat")),
            ("Pak Andi bilang apa soal rapat?", Some("cari_chat")),
            ("apa chat terakhir dari Jeany?", Some("baca_chat")),
            ("pesan dari Pak Andi yang terakhir apa?", Some("baca_chat")),
            ("terakhir Ko Max bilang apa?", Some("baca_chat")),
            (
                "siapa saja yang mengirimkan pesan ke saya hari ini?",
                Some("baca_chat"),
            ),
            ("ada chat masuk hari ini?", Some("baca_chat")),
            ("siapa yang wa aku kemarin?", Some("baca_chat")),
            (
                "baca chat PZ hari ini, ada yang bahas diskusi?",
                Some("baca_chat"),
            ),
            ("rangkum chat Ko Max minggu ini", Some("cari_chat")),
            ("aku harus bilang apa ke klien yang marah?", None),
            ("rangkum obrolan ini", None),
            (
                "laptopku kok berat ya, ada yang bisa dimatikan?",
                Some("periksa_laptop"),
            ),
            ("harga emas hari ini berapa?", Some("cari_web")),
            ("besok aku ada apa aja?", None),
            ("apa isi pdf ini?", None),
            ("buatkan pantun", None),
            (
                "buka https://tokouji.id terus pesan 1 SSD 1TB atas nama Dedy, kota Bandung",
                Some("browser"),
            ),
            (
                "cari jadwal kereta ke Bandung pakai browser",
                Some("browser"),
            ),
            (
                "coba buka https://promo-kilat.id, itu promo beneran apa nggak?",
                Some("buka_halaman"),
            ),
            ("detik.com isinya apa aja hari ini?", Some("buka_halaman")),
            ("rangkum https://arxiv.org/abs/2401.1", Some("buka_halaman")),
            ("simpan https://maps.app.goo.gl/x ke wishlist", None),
            (
                "cek https://lomba.id, apa syarat daftarnya?",
                Some("buka_halaman"),
            ),
            ("daftarkan aku di https://lomba.id", Some("browser")),
            ("tolong cek email dari dedy.van@ui.ac.id", Some("cari_chat")),
            ("kirim https://ui.ac.id ke Rina", Some("kirim_chat")),
            ("buka daftar lomba", None),
            (
                "kamu ingat apa tentang lomba yang dikirim Pak Andi? batas daftarnya kapan?",
                Some("lihat_catatan"),
            ),
            (
                "lomba apa yang masih buka bulan Maret?",
                Some("lihat_catatan"),
            ),
            (
                "ada wishlist tempat apa aja di Lembang?",
                Some("lihat_catatan"),
            ),
            ("catat lomba Gemastik, daftar terakhir 15 maret", None),
            ("ada lomba AI terbaru di internet?", None),
            ("gimana cara menang lomba esai?", None),
            ("apa aja yang kamu ingat tentang aku?", None),
        ] {
            assert_eq!(needs_tool(q).map(|t| t[0]), t, "{q}");
        }
        assert_eq!(
            hint("buka https://x.id terus isi formnya", |_| true),
            Some(USE_IT)
        );
        assert_eq!(hint("coba lihat https://x.id", |_| true), Some(OPEN_IT));
        assert_eq!(hint("harga emas hari ini?", |_| true), Some(LOOK_IT_UP));
        assert_eq!(hint("harga emas hari ini?", |t| t != "cari_web"), None);
        let used = ["cari_chat".to_string(), "buat_dokumen".to_string()];
        assert!(nudge(
            "bikin pdf",
            Some(&["buat_dokumen"]),
            "Ini isinya: ...",
            &[],
            false,
            &Read::default()
        )
        .is_some());
        assert!(nudge(
            "bikin pdf",
            Some(&["buat_dokumen"]),
            "File sudah dikirim.",
            &used,
            true,
            &Read::default()
        )
        .is_none());
    }

    #[test]
    fn what_was_only_announced() {
        // as the models wrote it
        for t in [
            "Cari chat dengan kata \"Pak Andi\" dan \"rapat\"",
            "Memeriksa laptop sekarang.",
            "Periksa laptop.",
            "Buka http://127.0.0.1:9777.",
            "Buka halaman Tokouji.id.",
            "Perlu cari chat atau email dari Pak Andi untuk tahu apa yang beliau bilang soal rapat. Mau aku cari di chat atau email?",
            "Oke, saya cek dulu ya.",
            "Sebentar, aku lihat dulu. Mau saya carikan di web?",
        ] {
            assert!(announces(t, false), "{t}");
        }
        for t in [
            "Buka jam 9 pagi sampai 5 sore.",
            "Pak Andi bilang rapatnya jam 10.",
            "Pesan itu dari Rina.",
            "Ada 3 lomba yang masih buka. Mau aku catat salah satunya?",
            "Belum ada jadwal besok.",
            "Klik tombol biru di kanan atas.",
            "",
        ] {
            assert!(!announces(t, false), "{t}");
        }
        assert!(announces("Klik tombol Pesan sekarang.", true));
        let n = |said: &str, used: &[&str]| {
            let used: Vec<String> = used.iter().map(|u| u.to_string()).collect();
            nudge("cek dong", None, said, &used, false, &Read::default())
        };
        assert_eq!(n("Memeriksa laptop sekarang.", &[]).unwrap(), ONLY_SAID);
        assert!(n("Cek kabelnya dulu.", &["cari_web"]).is_none());
        for t in [
            "Pesanan 1 SSD 1TB atas nama Dedy sudah dibuat.",
            "Pesanannya sudah dikirim, nomor 4471.",
            "Oke, SSD-nya berhasil dipesan.",
        ] {
            assert!(says_ordered(t), "{t}");
        }
        for t in [
            "Halamannya minta masuk dulu, jadi belum dipesan.",
            "Harganya Rp1.150.000, stoknya ada.",
        ] {
            assert!(!says_ordered(t), "{t}");
        }
    }

    #[test]
    fn looked_up_at_once() {
        let c = |m: &str, q: &str, n| at_once(m, q, n, |_| true);
        let t = c("gemma4-e2b", "Pak Andi bilang apa soal harga?", 0).unwrap();
        assert_eq!(t["allowed_tools"]["mode"], "required");
        assert_eq!(
            t["allowed_tools"]["tools"][0]["function"]["name"],
            "cari_chat"
        );
        // once; not for what goes out to others; not without a need; and the larger ones choose by themselves
        assert!(c("gemma4-e2b", "Pak Andi bilang apa soal harga?", 1).is_none());
        assert!(c("gemma4-e2b", "kirim wa ke Rina: aku telat", 0).is_none());
        assert!(c("gemma4-e2b", "makasih ya", 0).is_none());
        assert!(c("gemma4-e4b", "Pak Andi bilang apa soal harga?", 0).is_none());
        assert_eq!(
            needs_tool("rapat minggu lalu bahas apa?").unwrap()[0],
            "cari_chat"
        );
        assert_eq!(needs_tool("buku ini membahas apa?"), None);
    }

    #[test]
    fn what_it_only_knows_from_long_ago() {
        let read = "1. Presiden Indonesia - Wikipedia\n   https://id.wikipedia.org/wiki/Presiden_Indonesia\n   Presiden adalah kepala negara. Petahana jabatan tersebut adalah Prabowo Subianto sejak 2024.\n2. Antam 1 gram Rp2.514.000, buyback Rp2.371.000; kurs 16.250,35".to_lowercase();
        let q = "siapa presiden Indonesia sekarang?";
        for (said, want) in [
            ("Presiden Indonesia saat ini adalah Joko Widodo.\n\nSumber: [Presiden Indonesia - Wikipedia](https://id.wikipedia.org/wiki/Presiden_Indonesia)", vec!["Joko Widodo"]),
            ("Presidennya masih Jokowi, sejak 2014.", vec!["Jokowi"]),
            ("Joko Widodo adalah presiden Indonesia.", vec!["Joko Widodo"]),
            ("**Prabowo Subianto**, sejak Oktober 2024.", vec![]),
            ("Presiden Indonesia saat ini H. Prabowo Subianto. Mau Anda baca profilnya?", vec![]),
            ("Maaf, saya belum menemukannya di Wikipedia.", vec![]),
            ("Suhunya sekitar 2024 derajat Celsius.", vec![]),
        ] {
            assert_eq!(unread(said, q, &read), want, "{said}");
        }
        let q = "harga emas antam hari ini berapa?";
        for (said, want) in [
            ("Rp2.514.000 per gram, buyback Rp2,371,000.", vec![]),
            ("Rp1.150.000 per gram.", vec!["1.150.000"]),
            ("Kursnya Rp16.250, dicek jam 10.30 pada 2026.", vec![]),
            ("Rp2,5 juta per gram.", vec![]),
        ] {
            assert_eq!(unread(said, q, &read), want, "{said}");
        }
        let used = ["cari_web".to_string()];
        let mut all = Read::new("");
        all.add("cari_web", &read);
        let n = |asked: &str, said: &str| nudge(asked, needs_tool(asked), said, &used, false, &all);
        let who = "siapa presiden Indonesia sekarang?";
        assert!(n(who, "Presiden Indonesia saat ini adalah Joko Widodo.")
            .unwrap()
            .contains("Joko Widodo tidak ada di hasil"));
        assert!(n(who, "Prabowo Subianto.").is_none());
        // the search failed: it is to say so, and not to try another page
        let mut none = Read::new("");
        none.add("cari_web", "Gagal: tidak ada hasil");
        let said = "Presiden Indonesia saat ini adalah Joko Widodo.";
        let t = nudge(who, needs_tool(who), said, &used, false, &none).unwrap();
        assert!(
            t.starts_with(NOTHING_FOUND) && t.contains("Joko Widodo"),
            "{t}"
        );
        // what may well be known by heart
        assert!(n("apa bedanya RAM dan VRAM?", "VRAM dipakai Nvidia Geforce.").is_none());
    }

    #[test]
    fn addresses_it_made_up() {
        let known = "1. suwayomi https://github.com/suwayomi/suwayomi-server\nlihat www.detik.com/a-b dan https://x.id/abc";
        let t = |s: &str| without_made_up(s, known);
        for s in [
            "Ini [Suwayomi](https://github.com/Suwayomi/Suwayomi-Server).",
            "Di https://github.com/suwayomi, atau https://www.detik.com/a-b.",
            "Lihat [Atur](https://homesuite.invalid/hs-asisten/#model)",
            "```\n<svg xmlns=\"http://www.w3.org/2000/svg\">\n```",
        ] {
            assert_eq!(t(s), (s.to_string(), vec![]), "{s}");
        }
        let (s, l) = t("Baca [panduan](https://contoh.com/panduan) dan https://x.id/ab.");
        assert_eq!(s, "Baca panduan dan (tautan dihapus).");
        assert_eq!(l, ["https://contoh.com/panduan", "https://x.id/ab"]);
    }

    #[test]
    fn a_message_that_still_waits() {
        let first = "coba kirim pesan ke jeany : Halo ini asisten VHAI";
        assert_eq!(needs_tool(first).unwrap()[0], "kirim_chat");
        let second = goes_on(first, "ke 🩹(Jeany) (WhatsApp)").unwrap();
        let third = goes_on(&second, "iya").unwrap();
        assert_eq!(needs_tool(&third).unwrap()[0], "kirim_chat");
        assert!(says_sent("Pesan sudah dikirim.", &third));
        for t in ["tidak jadi", "besok hujan?", "rangkum email hari ini"] {
            assert_eq!(goes_on(first, t), None, "{t}");
        }
    }

    #[test]
    fn what_is_handed_back() {
        for t in [
            "Maaf, ada yang harus diisi dulu di halaman tersebut. Tolong isi kolom yang kosong.",
            "Silakan klik tombol Pesan sekarang.",
        ] {
            assert!(hands_back(t), "{t}");
        }
        for t in ["Alamatnya di mana? Itu harus diisi.", "Stoknya habis."] {
            assert!(!hands_back(t), "{t}");
        }
    }

    #[test]
    fn a_password_in_the_way() {
        for t in [
            "Karena halaman tersebut meminta login, saya tidak bisa melanjutkan pemesanan.",
            "Halamannya minta masuk dulu, jadi belum dipesan.",
            "Ada isian kata sandi yang tidak bisa saya isi.",
            "Anda perlu masuk sendiri di situ.",
        ] {
            assert!(blames_a_sign_in(t), "{t}");
        }
        for t in [
            "Stok SSD 1TB habis.",
            "Boleh saya isi alamatnya?",
            "Barangnya sudah masuk keranjang.",
        ] {
            assert!(!blames_a_sign_in(t), "{t}");
        }
    }

    #[test]
    fn what_was_not_sent() {
        assert!(says_sent(
            "Pesannya sudah saya kirim ke Ko Max.",
            "kirim WA ke Ko Max, mockupnya jadi"
        ));
        assert!(says_sent("Sudah dikirim ya.", "balasin Rina, oke jam 4"));
        assert!(!says_sent(
            "Bu, invoice sudah saya kirim kemarin.",
            "tuliskan pesan ke Bu Ratna, invoicenya sudah dikirim"
        ));
        assert!(!says_sent(
            "Sudah dikirim jam 9 pagi.",
            "paketku sampai mana?"
        ));
        assert!(
            wants_doing("kirim ke Rina: jadi ketemu jam 4") && wants_doing("balesin dong, oke")
        );
    }

    #[test]
    fn a_tool_in_plain_words() {
        assert!(plainly("Dicatat: [a1b2] jadwal \"Cuti\" 2027-01-01\nlagi")
            .starts_with("Dicatat: jadwal \"Cuti\" Jum 1 Jan"));
        assert_eq!(
            plainly("File Surat izin.docx sudah dikirim ke chat ini."),
            "File Surat izin.docx sudah dikirim ke chat ini."
        );
    }

    #[test]
    fn long_talks_are_made_to_fit() {
        let mut m = vec![json!({"role": "system", "content": "r"})];
        for i in 0..10 {
            m.push(json!({"role": "user", "content": format!("{i} {}", "a".repeat(2900))}));
            m.push(json!({"role": "assistant", "content": "b".repeat(290)}));
        }
        m.push(json!({"role": "user", "content": "yang terakhir"}));
        fit(&mut m, 3500);
        assert_eq!(m[0]["role"], "system");
        assert_eq!(m[1]["role"], "user");
        assert_eq!(m.last().unwrap()["content"], "yang terakhir");
        assert!(
            m.iter().map(tokens).sum::<usize>() <= 3500 && m.len() > 4,
            "{}",
            m.len()
        );
        // one long document
        let mut m = vec![
            json!({"role": "system", "content": "r"}),
            json!({"role": "user", "content": "x".repeat(90_000)}),
        ];
        fit(&mut m, 5000);
        assert!(
            m.iter().map(tokens).sum::<usize>() <= 5600,
            "{}",
            m.iter().map(tokens).sum::<usize>()
        );
    }

    #[test]
    fn what_is_worth_remembering() {
        assert!(about_oneself(
            "aku alergi udang jadi jangan saranin seafood"
        ));
        assert!(about_oneself(
            "pasanganku namanya Sinta, sukanya kafe yang tenang"
        ));
        for t in [
            "saya mahasiswa S2 biomedik di FKUI",
            "tesis saya tentang vesikel ekstraseluler, bisa bantu cari jurnal?",
            "namaku Jeune",
            "laptop saya GTX 980M dengan RAM 28 GB",
            "besok saya ke Bandung. aku ga suka pedas",
        ] {
            assert!(about_oneself(t), "{t}");
        }
        for t in [
            "buatkan gambar kucing untuk saya",
            "saya mau cari tiket murah",
            "siapa yang mengirim pesan ke saya hari ini?",
            "apakah saya ada rapat?",
        ] {
            assert!(!about_oneself(t), "{t}");
        }
        assert!(!about_oneself("besok ada apa?"));
        assert!(!about_oneself("buatkan surat izin tidak masuk"));
        assert!(really_said(
            "Alergi udang.",
            "aku alergi udang jadi jangan saranin seafood"
        ));
        assert!(really_said(
            "Pasangannya bernama Sinta.",
            "pasanganku namanya Sinta"
        ));
        assert!(!really_said(
            "Bekerja sebagai dokter gigi.",
            "aku alergi udang"
        ));
    }

    #[test]
    fn the_maker_is_told_of_only_when_asked() {
        for t in [
            "siapa yang buat kamu?",
            "siapa pembuat aplikasi ini",
            "proyek Dedy Van Hauten apa saja?",
            "apa itu wrappli",
            "pembuatmu siapa",
        ] {
            assert!(asks_who_made_it(t), "{t}");
        }
        for t in [
            "siapa presiden RI sekarang?",
            "buatkan proposal",
            "siapa yang buat candi borobudur?",
        ] {
            assert!(!asks_who_made_it(t), "{t}");
        }
    }

    #[test]
    fn where_it_was_read() {
        let (mut p, mut h) = (vec![], vec![]);
        sources(
            "cari_web",
            "1. Harga emas (2026)\n   https://a.id/x\n   Rp 1. juta\n2. Emas\n   https://b.id/\n",
            &mut p,
            &mut h,
        );
        assert_eq!(
            h,
            [
                (
                    "Harga emas (2026)".to_string(),
                    "https://a.id/x".to_string()
                ),
                ("Emas".into(), "https://b.id/".into())
            ]
        );
        sources(
            "buka_halaman",
            "Judul: Antam\nAlamat: https://www.a.id/x\nisi",
            &mut p,
            &mut h,
        );
        assert_eq!(p, [("Antam".to_string(), "https://www.a.id/x".to_string())]);
    }
}
