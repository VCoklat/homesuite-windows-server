//! "kirim WA ke Rina: aku telat 10 menit": who and what stand in the words themselves, so no model is needed for it, and
//! none can get it wrong. The person sees the message and says yes before it goes out, as with those that a model writes.
use std::sync::OnceLock;
use std::time::Duration;

use hyper::Method;
use regex_lite::Regex;
use serde_json::{json, Value};

use super::browse::{no, REFUSED};
use super::talk::Draft;
use super::tools::{fits, net_in};
use super::Asisten;
use crate::email::matrix::{enc, As};

/// a message as it was asked for; which of several readings is right, the names of the chats tell
#[derive(Clone, Debug, PartialEq)]
pub struct Wish {
    pub who: String,
    pub text: String,
}

fn re(cell: &'static OnceLock<Regex>, s: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(s).unwrap())
}

pub(super) const POLITE: &str = r"(?:(?:hai|halo|hei|hey|asisten|tolong|tlg|tlong|tolongin|plis|pls|please|coba|dong|bisa|bisakah|bisa\s+ga|bisa\s+gak|boleh|minta|mohon|bantu|bantuin|langsung|sekarang|terus|lalu|oke|ok|sip|nah|sekalian|(?:aku|saya|gue|gw)\s+(?:mau|ingin|pengen))[\s,:!]+)*";

/// The part of a wish that says what is to be done, before the words that go out: "foto" in the message itself does not
/// make it a wish for a picture.
pub fn head(asked: &str) -> &str {
    static CUT: OnceLock<Regex> = OnceLock::new();
    let r = re(
        &CUT,
        r#"(?i)[:"“\n]|\s(?:bilang|bilangin|katakan|bahwa|kalau|kalo|isinya|isi\s+pesannya|pesannya)\s"#,
    );
    &asked[..r.find(asked).map_or(asked.len(), |m| m.start())]
}

/// is something to be sent to somebody? In small letters.
pub fn wants(a: &str) -> bool {
    static SEND: OnceLock<Regex> = OnceLock::new();
    static TELL: OnceLock<Regex> = OnceLock::new();
    static ONLY: OnceLock<Regex> = OnceLock::new();
    let send = re(
        &SEND,
        &format!(
            r"^\W*{POLITE}(?:reply|replay|jawab|jawabin|jawabkan|respon|respons|send|kirim|kirimin|kirimkan|balas|balasin|balaskan|bales|balesin)\b(?s:.*)(?:\bke\b|\bkepada\b|\bbilang\b|:)"
        ),
    )
    .is_match(a);
    // "kabari aku kalau ...": that is no message to somebody
    let tell = re(
        &TELL,
        &format!(
            r"^\W*{POLITE}(?:(?:sampaikan|sampein|sampaiin|bilang|bilangin)\s+(?:ke|kepada|sama)|kabari|kabarin|beritahu|beri\s+tahu|kasih\s+(?:tahu|tau))\s+(?:ke\s+|kepada\s+)?(\w+)"
        ),
    )
    .captures(a)
    .is_some_and(|c| !ME.contains(&&c[1]));
    (send || tell)
        && !re(
            &ONLY,
            r"\b(?:tulis|buat|bikin|susun|draf|draft|rangkai|file|dokumen|foto|gambar)\w*\b",
        )
        .is_match(head(a))
}

const ME: &[&str] = &["aku", "saya", "gue", "gw", "gua", "ku", "kami", "kita"];

/// the ways to read it, the likeliest first; none where a model has to find the words
pub fn wishes(asked: &str) -> Vec<Wish> {
    static VERB: OnceLock<Regex> = OnceLock::new();
    static BEHIND: OnceLock<Regex> = OnceLock::new();
    static SEP: OnceLock<Regex> = OnceLock::new();
    let asked = asked.trim();
    // "teks ini" is no message, but one that stands above
    if !wants(&asked.to_lowercase()) || meant_above(asked, false).is_some() {
        return vec![];
    }
    let verb = re(
        &VERB,
        &format!(
            r"(?i)^\W*{POLITE}(?:reply|replay|jawab|jawabin|jawabkan|respon|respons|send|kirim|kirimin|kirimkan|balas|balasin|balaskan|bales|balesin|sampaikan|sampein|sampaiin|bilang|bilangin|kabari|kabarin|beritahu|beri\s+tahu|kasih\s+(?:tahu|tau))\s+"
        ),
    );
    let Some(v) = verb.find(asked) else {
        return vec![];
    };
    let rest = &asked[v.end()..];
    static WHAT: OnceLock<Regex> = OnceLock::new();
    let what = re(
        &WHAT,
        r"(?i)^((?:(?:pesan|chat|wa|whatsapp|dm|ig|instagram|teks|balasan|lewat|via|di)\s+)*)(?:(?:ke|kepada|buat|untuk|sama)\s+)?",
    );
    let c = what.captures(rest).unwrap();
    let net = net_in(&c[1].to_lowercase());
    let to = &rest[c[0].len()..];
    let mut l: Vec<Wish> = vec![];
    let mut add = |who: &str, text: &str, exact: bool| {
        let who = who.trim_matches(|c: char| c.is_whitespace() || ",:;\"“”".contains(c));
        let text = unquoted(text.trim());
        if who.is_empty() || text.is_empty() || to_be_written(who) || !exact && to_be_written(text)
        {
            return;
        }
        let own = net_in(&who.to_lowercase());
        // an email has a subject and an address: that way is another one
        if own == "Email" || net == "Email" || who.contains('@') {
            return;
        }
        let who = if own.is_empty() && !net.is_empty() {
            format!("{who} ({net})")
        } else {
            who.to_string()
        };
        let text = text.to_string();
        l.push(Wish { who, text });
    };
    // "Rina: ...", "Rina bilang ...", "Rina, ...", "Rina "..."", the name first
    let sep = re(
        &SEP,
        r#"(?i)\s*:\s*|\s*\n\s*|\s+["“]|\s*,\s*(?:(?:bilang|bilangin|katakan|isinya|pesannya)\s*:?\s+)?(?:(?:bahwa|kalau|kalo|klo)\s+)?|\s+(?:dengan\s+)?(?:bilang|bilangin|katakan|isinya|isi\s+pesannya|pesannya|isi|pesan)\s*:?\s+(?:(?:bahwa|kalau|kalo|klo)\s+)?|\s+(?:bahwa|kalau|kalo|klo)\s+"#,
    );
    if let Some(m) = sep.find(to) {
        let (who, text) = (&to[..m.start()], &to[m.end()..]);
        let sign = m.as_str();
        let exact = sign.contains([':', '"', '“', '\n']);
        // "Budi, Andi: ...": more than one person
        let list = sign.trim() == ","
            && text
                .split(':')
                .next()
                .is_some_and(|b| b.len() < text.len() && b.split_whitespace().count() <= 4);
        let from = if sign.contains(['"', '“']) {
            m.end()
                - if sign.ends_with('“') {
                    '“'.len_utf8()
                } else {
                    1
                }
        } else {
            m.end()
        };
        if who.split_whitespace().count() <= 7 && !list {
            add(who, if exact { &to[from..] } else { text }, exact);
        }
        if exact || list {
            return l;
        }
    }
    // "halo apa kabar ke Rina"
    let behind = re(
        &BEHIND,
        r"(?is)^(?:pesan\s+|chat\s+)?(.+?)\s+(?:ke|kepada)\s+([^,.:?!\n]+)[.!]*$",
    );
    if c[0].trim().is_empty() || !c[0].to_lowercase().trim_end().ends_with("ke") {
        if let Some(b) = behind.captures(rest) {
            add(&b[2], &b[1], b[1].trim_start().starts_with(['"', '“']));
        }
    }
    // "Rina aku telat 10 menit": the longest name that a chat has
    let ends: Vec<usize> = to
        .char_indices()
        .filter(|(_, c)| c.is_whitespace())
        .map(|(i, _)| i)
        .take(5)
        .collect();
    for i in ends.into_iter().rev() {
        add(&to[..i], &to[i..], false);
    }
    l
}

/// without the marks around it, where they are around all of it
fn unquoted(t: &str) -> &str {
    for (a, b) in [('"', '"'), ('“', '”'), ('\'', '\'')] {
        if let Some(x) = t.strip_prefix(a) {
            let x = x.trim_end_matches('.');
            if let Some(x) = x.strip_suffix(b) {
                if !x.contains(a) {
                    return x.trim();
                }
            }
        }
    }
    t
}

/// "kirim rangkuman ini ke PZ", "kirim yang tadi ke Rina", "kirim ke PZ": to whom, where the words themselves are the
/// answer that stands above. "rangkuman chat Rina tadi" is none of these: that has to be looked up first.
pub fn above(asked: &str) -> Option<String> {
    meant_above(asked, true)
}

/// what stands above, in the words that people have for it
const THAT: &str = r"(?:(?:(?:hasil|isi|semua|teks|seluruh)\s+)*(?:(?:rangkuman|rangkum|ringkasan|resume|resum|summary|rekap|rekapan|jawaban|balasan|tulisan|teks|pesan|draf|draft|terjemahan|analisis|analisa|penjelasan|kesimpulan|simpulan|ulasan|review|daftar|list|poin|poin-poin|hasil|catatan|notulen|laporan|materi|info|informasi|saran|rekomendasi|kalimat|paragraf|versi|resep|jadwal|tabel|ide)(?:nya|mu)?)(?:\s+(?:pdf|paper|jurnal|file|dokumen|berkas|artikel|berita|video|rapat|poin|singkat|lengkap|terakhir|kamu|anda|ai|asisten))*\s+(?:yang\s+)?(?:ini|itu|tadi|barusan|tersebut|di\s*atas|terakhir|(?:sudah\s+)?(?:kamu|anda|lu)\s+(?:buat|tulis|bikin|kasih|rangkum))(?:\s+(?:ini|itu|tadi|barusan|di\s*atas))*|(?:rangkuman|ringkasan|resume|rekap|jawaban|terjemahan|hasil|kesimpulan|penjelasan|poin|analisis|daftar|teks|isi)nya|(?:(?:pesan|chat|jawaban|yang)\s+)?(?:yang\s+)?(?:ini|itu|tadi|barusan|di\s*atas|tersebut)(?:\s+(?:tadi|di\s*atas|itu|ini))*|(?:semuanya|semua\s+ini|yang\s+(?:sudah\s+)?(?:kamu|anda)\s+(?:buat|tulis|rangkum)(?:\s+(?:ini|itu|tadi|barusan))?))";

/// `bare`: also where nothing is said of what goes out
fn meant_above(asked: &str, bare_too: bool) -> Option<String> {
    static FRONT: OnceLock<Regex> = OnceLock::new();
    static BACK: OnceLock<Regex> = OnceLock::new();
    static FIRST: OnceLock<Regex> = OnceLock::new();
    static BARE: OnceLock<Regex> = OnceLock::new();
    const VERB: &str = r"(?:di)?(?:kirim|kirimin|kirimkan|krm|krim|send|teruskan|terusin|forward|forwardin|fwd|share|sharing|shareing|shere|bagikan|bagiin|sampaikan|sampein|sampaiin|oper|operin|lempar|lemparin|kasih|kasihkan|kasihin|berikan|copas|copaskan|copasin|infokan|wa|wain|wakan|chatkan)";
    const NET: &str =
        r"(?:(?:lewat|via|pakai|pesan|chat|wa|whatsapp|dm|ig|instagram|juga|dong|langsung)\s+)*";
    const TO: &str = r"(?:ke|kepada|buat|untuk|sama)\s+(?:(?:chat|wa|whatsapp|nomor|nomer|kontak|si|dm|ig)(?:nya)?\s+)*";
    const TAIL: &str = r"(?:\s+(?:ya|yah|yuk|dong|deh|sekarang|aja|saja|juga|segera|langsung|please|plis|tolong|makasih|terima\s+kasih|(?:lewat|via|di|pakai)\s+\w+))*\W*$";
    let a = asked.trim();
    let front = re(
        &FRONT,
        &format!(r"(?i)^\W*{POLITE}{VERB}\s+{NET}{THAT}\s+{NET}{TO}([^:\n\x22,]{{1,60}}?){TAIL}"),
    );
    let back = re(
        &BACK,
        &format!(r"(?i)^\W*{POLITE}{VERB}\s+{NET}{TO}([^:\n\x22,]{{1,60}}?)\s*,?\s+{THAT}{TAIL}"),
    );
    // "rangkuman ini kirim ke Rina"
    let first = re(
        &FIRST,
        &format!(
            r"(?i)^\W*{POLITE}{THAT}\s*,?\s+(?:(?:tolong|bisa|mau|coba|langsung|juga)\s+)*{VERB}\s+{NET}{TO}([^:\n\x22,]{{1,60}}?){TAIL}"
        ),
    );
    let bare = re(
        &BARE,
        &format!(
            r"(?i)^\W*{POLITE}(?:kirim|kirimin|kirimkan|teruskan|terusin|forward|fwd|share|bagikan|send)\s+{NET}(?:ke|kepada)\s+([^:\n\x22,]{{1,60}}?){TAIL}"
        ),
    );
    [
        Some(front),
        Some(back),
        Some(first),
        Some(bare).filter(|_| bare_too),
    ]
    .iter()
    .flatten()
    .find_map(|r| r.captures(a))
    .map(|c| {
        // the closing bracket of "PZ (WA)" went with the marks at the end
        let who = c[1].trim().to_string();
        if who.contains('(') && !who.contains(')') {
            who + ")"
        } else {
            who
        }
    })
}

/// "kirim rangkuman ini ke PZ, tapi lebih singkat": to whom, and how it is to be before
pub fn above_but(asked: &str) -> Option<(String, String)> {
    static BUT: OnceLock<Regex> = OnceLock::new();
    let but = re(
        &BUT,
        r"(?is)^(.+?)\s*,?\s+((?:tapi|tp|namun|dan\s+(?:tambah|sebut|sertakan)\w*|tambah\w*|dalam\s+(?:bahasa|bentuk|versi)|dengan\s+(?:bahasa|gaya|nada|tambahan|kalimat)|pakai\s+(?:bahasa|gaya)|versi|yang\s+lebih|lebih|jangan|tanpa)\s+.+)$",
    );
    let c = but.captures(asked.trim())?;
    Some((meant_above(&c[1], false)?, c[2].trim().to_string()))
}

/// which kind of chat a name says
pub(super) fn net_in_name(who: &str) -> &'static str {
    net_in(&who.to_lowercase())
}

/// what the assistant only says around a message, and nobody wants to have sent on
pub fn about_sending(t: &str) -> bool {
    if t.contains("\n\nSaran balasan:\n") {
        return true;
    }
    let t = t.trim_start_matches(|c: char| !c.is_alphanumeric());
    [
        "Boleh saya kirim",
        "Pesannya",
        "Pesan WhatsApp sudah",
        "Baik, tidak jadi",
        "Berhasil",
        "Ada ",
        "Dihentikan",
        "Terputus",
        "Obrolan baru",
        "Belum bisa saya jawab",
        "Sudah dikirim",
    ]
    .iter()
    .any(|b| t.starts_with(b))
}

/// An answer as other apps show it: they know *bold*, and no other marks of ours.
pub fn as_message(t: &str, net: &str) -> String {
    let wa = net.starts_with("WhatsApp");
    let l: Vec<String> = t
        .trim()
        .lines()
        .map(|l| {
            let bare = l.trim_start_matches('#');
            let mut l = if bare.len() < l.len() && bare.starts_with(' ') {
                format!("**{}**", bare.trim().replace("**", ""))
            } else {
                l.to_string()
            };
            // "* point" is a point, and no bold word
            let gap = l.len() - l.trim_start().len();
            if l[gap..].starts_with("* ") {
                l.replace_range(gap..gap + 1, "-");
            }
            l = one_star(&l);
            l.replace("**", if wa { "*" } else { "" })
        })
        .collect();
    l.join("\n")
}

/// stands under every WhatsApp message that the assistant sends
pub const SIGN: &str = "dikirim oleh VHAI assistant";

pub fn signed(t: &str, net: &str) -> String {
    if !net.starts_with("WhatsApp") || t.trim_end().ends_with(SIGN) {
        return t.into();
    }
    format!("{}\n\n{SIGN}", t.trim_end())
}

/// without that line: what was said, for the notes and for the next answer
pub fn unsigned(t: &str) -> &str {
    t.trim_end().strip_suffix(SIGN).map_or(t, str::trim_end)
}

/// *leaning* words: _leaning_ in WhatsApp, and legible everywhere else
fn one_star(l: &str) -> String {
    static LEAN: OnceLock<Regex> = OnceLock::new();
    re(&LEAN, r"(^|[^*\w])\*([^*\s](?:[^*]*[^*\s])?)\*($|[^*\w])")
        .replace_all(l, "${1}_${2}_${3}")
        .into_owned()
}

/// "ucapan ulang tahun", "hasil rapat tadi": somebody has to find the words first
fn to_be_written(t: &str) -> bool {
    static FIND: OnceLock<Regex> = OnceLock::new();
    static ASK: OnceLock<Regex> = OnceLock::new();
    static THAT: OnceLock<Regex> = OnceLock::new();
    re(&THAT, r"(?i)^\W*(?:yang\s+)?(?:ini|itu|tadi|barusan)(?:\s+(?:ini|itu|tadi))?\W*$").is_match(t)
        || re(&FIND, r"(?i)\b(?:ucapan|ucapin|ucapkan|kalimat|kata-kata|buatkan|buatin|bikinin|ringkasan|rangkuman|rangkumannya|hasilnya|jawabannya|tersebut|di atas|yang tadi|itu tadi|dia|mereka|beliau|yang (?:sopan|bagus|romantis|lucu|formal|singkat|panjang)|dengan (?:sopan|bahasa|nada|gaya)|dalam bahasa|lalu catat|terus catat|dan catat|dan ingatkan|sekalian)\b").is_match(t)
        || re(&ASK, r"(?i)^\W*(?:tanya|tanyain|tanyakan|minta|mintain|suruh|ajak|ajakin|ingatkan|ingetin|jangan|dengan|yang|isi|pesan|balasan|soal|tentang|ttg|mengenai|terkait|perihal|seputar|bahas|membahas)\b").is_match(t)
}

/// what the person picks out of a list: "2", "yang WA", "Rina Kantor"
pub fn picked(l: &[(String, String, String)], said: &str) -> Option<usize> {
    let low = said.to_lowercase();
    let n: Vec<usize> = low
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|w| w.parse().ok())
        .collect();
    if let [n] = n[..] {
        if (1..=l.len()).contains(&n) {
            return Some(n - 1);
        }
    }
    let place = ["pertama", "kedua", "ketiga", "keempat"]
        .iter()
        .position(|w| low.contains(w));
    if let Some(i) = place.filter(|i| *i < l.len()) {
        return Some(i);
    }
    let net = net_in(&low);
    let mut hit = (0..l.len()).filter(|i| {
        if super::tools::only_net(&low) {
            l[*i].2.starts_with(net)
        } else {
            (net.is_empty() || l[*i].2.starts_with(net)) && fits(&low, &l[*i].1.to_lowercase())
        }
    });
    match (hit.next(), hit.next()) {
        (Some(i), None) => Some(i),
        _ => None,
    }
}

/// what is told of a message that did not go out
pub fn not_sent(why: &str) -> String {
    if why.starts_with(REFUSED) {
        "Baik, tidak jadi saya kirim.".into()
    } else if why.starts_with("pemilik menulis hal lain") {
        "Pesannya tidak jadi dikirim.".into()
    } else if why.starts_with("pemilik tidak menjawab") {
        "Pesannya belum terkirim, karena belum Anda jawab.".into()
    } else {
        format!("⚠️ Pesannya belum terkirim: {}.", why.trim_end_matches('.'))
    }
}

impl Asisten {
    /// is there a chat for what the words themselves say?
    pub(super) fn can_send(&self, asked: &str) -> bool {
        wishes(asked)
            .iter()
            .any(|w| !self.chats_meant(&w.who).is_empty())
    }

    /// the chats that all of this name fits
    pub(super) fn chats_meant(&self, who: &str) -> Vec<(String, String)> {
        let low = who.to_lowercase();
        self.chats_named(who)
            .into_iter()
            .filter(|(id, n)| {
                let c = self.with(|d| d.chat(id).client.to_lowercase());
                fits(&low, &format!("{} {c}", n.to_lowercase()))
            })
            .collect()
    }

    /// sends what the words themselves say; None: a model has to look into it
    pub(super) async fn send_straight(
        &self,
        room: &str,
        asked: &str,
        draft: &mut Draft<'_>,
    ) -> Option<String> {
        for w in wishes(asked) {
            let l = self.chats_meant(&w.who);
            if l.is_empty() {
                continue;
            }
            let r = match self.one_of(room, l, draft).await {
                Ok(c) => self.deliver(room, &c, &w.text, draft).await,
                Err(e) => Err(e),
            };
            return Some(r.unwrap_or_else(|e| not_sent(&e)));
        }
        None
    }

    /// the chat after "ke" that somebody is known by, the longest name first
    pub(super) fn whom(&self, asked: &str) -> Vec<(String, String)> {
        static TO: OnceLock<Regex> = OnceLock::new();
        let r = re(&TO, r"(?i)\b(?:ke|kepada)\s+");
        for m in r.find_iter(asked) {
            let to = &asked[m.end()..];
            let to = &to[..to.find([':', '\n', '"', '“']).unwrap_or(to.len())];
            let mut ends: Vec<usize> = to
                .char_indices()
                .filter(|(_, c)| c.is_whitespace())
                .map(|(i, _)| i)
                .take(5)
                .collect();
            if ends.len() < 5 {
                ends.push(to.len());
            }
            for i in ends.into_iter().rev() {
                let who = to[..i].trim_matches(|c: char| c.is_whitespace() || ",.;!?".contains(c));
                let l = self.chats_meant(who);
                if !who.is_empty() && !l.is_empty() {
                    return l;
                }
            }
        }
        vec![]
    }

    /// "kirim rangkuman ini ke PZ": the answer above goes out as it stands, and not what a model makes of it.
    /// None: no such wish, no such chat, or nothing above
    pub(super) async fn send_above(
        self: &std::sync::Arc<Self>,
        room: &str,
        asked: &str,
        draft: &mut Draft<'_>,
    ) -> Option<String> {
        let l = self.chats_meant(&above(asked)?);
        if l.is_empty() {
            return None;
        }
        let text = self.last_answer(room).await?;
        Some(self.send_text(room, l, &text, draft).await)
    }

    /// words that stand already, to one of these chats
    pub(super) async fn send_text(
        &self,
        room: &str,
        l: Vec<(String, String)>,
        text: &str,
        draft: &mut Draft<'_>,
    ) -> String {
        let r = match self.one_of(room, l, draft).await {
            Ok(c) => {
                let text = super::talk::without_times(text);
                let text = as_message(&text, &self.kind_of(&c.0));
                self.deliver(room, &c, &text, draft).await
            }
            Err(e) => Err(e),
        };
        r.unwrap_or_else(|e| not_sent(&e))
    }

    /// The one chat that is meant. Where several have that name, the person says which.
    pub(super) async fn one_of(
        &self,
        room: &str,
        l: Vec<(String, String)>,
        draft: &mut Draft<'_>,
    ) -> Result<(String, String), String> {
        if let [one] = &l[..] {
            return Ok(one.clone());
        }
        let l: Vec<(String, String, String)> = l
            .into_iter()
            .take(8)
            .map(|(id, n)| {
                let k = self.kind_of(&id);
                (id, n, k)
            })
            .collect();
        let list: Vec<String> = l
            .iter()
            .enumerate()
            .map(|(i, (_, n, k))| format!("{}. **{}** ({k})", i + 1, n.replace(['*', '\n'], "")))
            .collect();
        draft.part("*Mencari chatnya…*").await;
        let q = format!(
            "Ada {} chat dengan nama itu:\n\n{}\n\nBalas dengan nomornya, atau *batal*.",
            l.len(),
            list.join("\n")
        );
        self.picks.lock().unwrap().insert(room.into());
        let said = self.hear_back(room, &q, None).await;
        self.picks.lock().unwrap().remove(room);
        let said = said?;
        if let Some(i) = picked(&l, &said).filter(|_| !no(&said)) {
            return Ok((l[i].0.clone(), l[i].1.clone()));
        }
        Err(if no(&said) {
            format!("{REFUSED}. Jawabannya: batal")
        } else {
            "pemilik menulis hal lain, jadi ini tidak dilakukan".into()
        })
    }

    /// A message in the person's name, once they have seen it and said yes.
    pub(super) async fn deliver(
        &self,
        room: &str,
        (id, name): &(String, String),
        text: &str,
        draft: &mut Draft<'_>,
    ) -> Result<String, String> {
        let kind = self.kind_of(id);
        draft.part("*Menulis pesan…*").await;
        self.may(
            room,
            &format!(
                "Boleh saya kirim ini atas nama Anda ke **{}** ({kind})?",
                super::browse::calm(name)
            ),
            Some(&self.as_sent(id, text)),
        )
        .await?;
        self.post(id, name, text).await
    }

    /// how a message reads for whoever gets it
    pub(super) fn as_sent(&self, id: &str, text: &str) -> String {
        if self.with(|d| d.settings.signs) {
            signed(text, &self.kind_of(id))
        } else {
            text.into()
        }
    }

    /// A message in the person's name, who saw it and said yes.
    pub(super) async fn post(&self, id: &str, name: &str, text: &str) -> Result<String, String> {
        let kind = self.kind_of(id);
        let text = self.as_sent(id, text);
        let owner = self.owner();
        // what goes to an encrypted chat has to be written in the chat page itself
        let locked = format!(
            "/_matrix/client/v3/rooms/{}/state/m.room.encryption",
            enc(id)
        );
        let locked = self
            .mx
            .call(As::Person(&owner), Method::GET, &locked, None)
            .await;
        if locked.is_ok() {
            return Err("chat itu terenkripsi, jadi pesannya harus ditulis sendiri di sana".into());
        }
        let path = format!(
            "/_matrix/client/v3/rooms/{}/send/m.room.message/{}",
            enc(id),
            crate::util::random_token(12)
        );
        let sent = self
            .mx
            .call(
                As::Person(&owner),
                Method::PUT,
                &path,
                Some(json!({"msgtype": "m.text", "body": text})),
            )
            .await
            .map_err(|e| e.to_string())?;
        println!("a message was sent in the name of its owner, who said yes");
        let event = sent["event_id"].as_str().unwrap_or("");
        if let Some(why) = self.sent_back(&owner, id, event).await {
            println!("the bridge did not take it: {why}");
            return Err(format!("{kind} menolaknya. Kata jembatannya: {why}"));
        }
        Ok(format!("Pesannya sudah dikirim ke {name} ({kind})."))
    }

    /// The bridge writes under a message that did not get through. It is looked for, for a few seconds.
    async fn sent_back(&self, owner: &str, id: &str, event: &str) -> Option<String> {
        let net = self.rooms.lock().unwrap().get(id).map_or("", |r| r.net);
        if net.is_empty() || event.is_empty() {
            return None;
        }
        let path = format!(
            "/_matrix/client/v3/rooms/{}/messages?dir=b&limit=10",
            enc(id)
        );
        for wait in [1200, 1800, 3000] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let v = self
                .mx
                .call(As::Person(owner), Method::GET, &path, None)
                .await
                .ok()?;
            if let Some(why) = refusal(&v, event) {
                return Some(why);
            }
        }
        None
    }
}

/// what stands about a message after it, in the bridge's words
fn refusal(v: &Value, event: &str) -> Option<String> {
    let l = v["chunk"].as_array()?;
    // the newest first
    let after = l.iter().take_while(|e| e["event_id"] != event);
    for e in after {
        let c = &e["content"];
        if e["type"] == "com.beeper.message_send_status"
            && c["m.relates_to"]["event_id"] == event
            && c["status"].as_str().is_some_and(|s| s.starts_with("FAIL"))
        {
            let why = c["message"].as_str().or(c["reason"].as_str());
            return Some(why.unwrap_or("gagal").into());
        }
        let t = c["body"].as_str().unwrap_or("");
        if c["msgtype"] == "m.notice" && t.contains("not bridged") {
            let why = t.split_once("bridged:").map_or(t, |x| x.1);
            return Some(why.trim().chars().take(200).collect());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(t: &str) -> (String, String) {
        wishes(t)
            .into_iter()
            .next()
            .map_or(Default::default(), |w| (w.who, w.text))
    }

    #[test]
    fn who_and_what() {
        for (t, who, text) in [
            (
                "kirim WA ke Ko Max bilang mockupnya udah jadi",
                "Ko Max (WhatsApp)",
                "mockupnya udah jadi",
            ),
            (
                "kirim ke Rina: jadi ketemu jam 4?",
                "Rina",
                "jadi ketemu jam 4?",
            ),
            (
                "Tolong kirim pesan ke Maya: tolong buat file laporannya ya",
                "Maya",
                "tolong buat file laporannya ya",
            ),
            (
                "balas kopi.senja di IG: siap, aku ambil sore ini",
                "kopi.senja di IG",
                "siap, aku ambil sore ini",
            ),
            ("tolong balesin Rina: oke jam 4", "Rina", "oke jam 4"),
            ("reply ke Rina: oke jam 4", "Rina", "oke jam 4"),
            ("jawab Rina bilang aku setuju", "Rina", "aku setuju"),
            (
                "bisa kirim DM ke studio.lensa \"fotonya bagus\"",
                "studio.lensa (Instagram)",
                "fotonya bagus",
            ),
            (
                "kabari Budi kalau aku telat 10 menit",
                "Budi",
                "aku telat 10 menit",
            ),
            ("bilang ke Ibu aku pulang malam", "Ibu aku pulang", "malam"),
            (
                "sampaikan ke Pak Andi bahwa rapatnya jadi",
                "Pak Andi",
                "rapatnya jadi",
            ),
            ("kirim halo apa kabar ke Rina", "Rina", "halo apa kabar"),
            (
                "aku mau kirim pesan ke Sinta, besok jadi ya",
                "Sinta",
                "besok jadi ya",
            ),
        ] {
            assert_eq!(first(t), (who.to_string(), text.to_string()), "{t}");
        }
        // which name it is, the chats tell
        assert!(wishes("kirim pesan ke Rina aku telat")
            .iter()
            .any(|w| w.who == "Rina" && w.text == "aku telat"));
        for t in [
            "kabari aku kalau ada diskon",
            "kirim foto kucing ke Budi",
            "kirim ucapan ulang tahun ke Budi",
            "buatkan pesan untuk Rina: maaf",
            "apa isi chat Rina?",
            "kirim ke Budi, Andi: halo",
            "kirim email ke dosen: maaf terlambat",
            "tanyakan ke Budi kapan rapat",
        ] {
            assert!(wishes(t).is_empty(), "{t}: {:?}", wishes(t));
        }
    }

    #[test]
    fn what_stands_above() {
        for (t, who) in [
            ("kirim rangkuman ini ke PZ (WA)", "PZ (WA)"),
            ("Kirim ringkasan pdf ini ke PZ", "PZ"),
            (
                "tolong kirimkan hasil rangkuman tadi ke Ko Max ya",
                "Ko Max",
            ),
            ("kirim yang tadi ke Rina", "Rina"),
            ("kirim ini ke Rina dong", "Rina"),
            ("kirim ke PZ (WA) rangkuman di atas", "PZ (WA)"),
            ("teruskan jawabannya ke Budi", "Budi"),
            ("kirim ke PZ (WA)", "PZ (WA)"),
            ("tolong share ringkasannya ke Rina", "Rina"),
            (
                "forward rangkuman yang kamu buat tadi ke Pak Andi",
                "Pak Andi",
            ),
            ("rangkuman ini kirim ke Rina ya", "Rina"),
            ("yang tadi tolong kirimin ke Rina dong", "Rina"),
            ("rangkuman pdf ini dikirim ke PZ (WA)", "PZ (WA)"),
            (
                "bisa tolong kirimkan hasil ringkasan paper di atas lewat wa ke Ko Max?",
                "Ko Max",
            ),
            ("kirim ke wa Rina rangkuman pdf tadi", "Rina"),
            ("kasih ke Rina rangkumannya", "Rina"),
            ("sampaikan penjelasan di atas ke Budi", "Budi"),
            ("oke kirimkan poin-poin tadi ke Rina sekarang", "Rina"),
            ("copas jawaban itu ke Rina", "Rina"),
            ("send summary ini ke Rina", "Rina"),
            (
                "kirim resume jurnal tersebut ke dosen saya via wa",
                "dosen saya",
            ),
            ("teruskan ke Budi juga", "Budi"),
            ("kirim semuanya ke Rina", "Rina"),
        ] {
            assert_eq!(above(t).as_deref(), Some(who), "{t}");
        }
        for t in [
            "kirim ke Rina: jadi ketemu jam 4?",
            "kirim rangkuman chat Rina tadi: ke Budi",
            "rangkuman ini bagus",
            "kirim foto ini ke Budi",
        ] {
            assert_eq!(above(t), None, "{t}");
        }
        assert_eq!(above("kirim rangkuman chat Rina tadi ke Budi"), None);
        assert_eq!(
            above_but("kirim rangkuman ini ke PZ (WA) tapi lebih singkat"),
            Some(("PZ (WA)".into(), "tapi lebih singkat".into()))
        );
        assert_eq!(above_but("kirim ke Rina: tapi jangan lama"), None);
        // "ini" is no message
        for t in ["kirim ini ke Rina", "kirim teks ini ke Rina"] {
            assert!(wishes(t).is_empty(), "{t}");
        }
        assert!(about_sending(
            "Boleh saya kirim ini atas nama Anda ke **PZ**?"
        ));
        assert!(!about_sending("PZ, ini rangkuman 5 poin"));
        assert!(about_sending(
            "💬 **Rina** (WhatsApp): jadi?\n\nSaran balasan:\n\n1. Ya"
        ));
    }

    #[test]
    fn how_others_show_it() {
        let t = "## Isi\n1. **Masalah:** data *few-shot* kurang\n* poin";
        assert_eq!(
            as_message(t, "WhatsApp"),
            "*Isi*\n1. *Masalah:* data _few-shot_ kurang\n- poin"
        );
        assert_eq!(as_message("**Halo** 2*3*4", "Instagram"), "Halo 2*3*4");
    }

    #[test]
    fn a_name_with_its_kind() {
        // "PZ (WA)" is what the chat is called in the list
        let l = wishes("Kirim ke PZ (WA) Halo ini VHAI asisten AI Dedy");
        let hit = l.iter().find(|w| fits(&w.who.to_lowercase(), "pz (wa)"));
        assert_eq!(
            hit.map(|w| (w.who.as_str(), w.text.as_str())),
            Some(("PZ (WA)", "Halo ini VHAI asisten AI Dedy")),
            "{l:?}"
        );
    }

    #[test]
    fn words_to_be_found() {
        // "tanya ..." has to be put in other words: a model does that
        assert!(!wishes("kirim ke Budi tanya kapan rapatnya")
            .iter()
            .any(|w| w.who == "Budi"));
    }

    #[test]
    fn which_one() {
        let l = [
            ("a", "Rina Andriani (WA)", "WhatsApp"),
            ("b", "Rina Kantor", "WhatsApp, grup 5 orang"),
            ("c", "rina.a", "Instagram"),
        ]
        .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()));
        for (t, i) in [
            ("2", Some(1)),
            ("yang nomor 1 ya", Some(0)),
            ("yang ig", Some(2)),
            ("Rina kantor", Some(1)),
            ("yang ketiga", Some(2)),
            ("yang WA", None),
            ("cuaca besok?", None),
            ("9", None),
        ] {
            assert_eq!(picked(&l, t), i, "{t}");
        }
    }

    #[test]
    fn what_the_bridge_says() {
        let v = json!({"chunk": [
            {"event_id": "$2", "type": "m.room.message", "content": {"msgtype": "m.notice", "body": "⚠️ Your message was not bridged: you're not logged in"}},
            {"event_id": "$1", "type": "m.room.message", "content": {"msgtype": "m.text", "body": "hai"}}]});
        assert_eq!(refusal(&v, "$1").unwrap(), "you're not logged in");
        assert_eq!(refusal(&v, "$2"), None);
        assert!(not_sent(&format!("{REFUSED}. Jawabannya: tidak")).starts_with("Baik"));
    }

    #[test]
    fn whatsapp_messages_say_who_sent_them() {
        let t = signed("Oke, jam 4 ya.\n", "WhatsApp");
        assert_eq!(t, "Oke, jam 4 ya.\n\ndikirim oleh VHAI assistant");
        assert_eq!(signed(&t, "WhatsApp"), t, "once is enough");
        assert_eq!(unsigned(&t), "Oke, jam 4 ya.");
        assert_eq!(signed("Oke", "Instagram"), "Oke");
        assert_eq!(unsigned("Oke "), "Oke ");
    }
}
