//! Pictures from the web, shown in the chat: "siapa itu Hachimi, tunjukkan gambarnya". They are looked for where the pages
//! are (HomeSuite's own search app, DuckDuckGo, Wikipedia), with their filter for grown-up pictures on, and each is sent
//! with the page it stands on.
use std::io::Read;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use regex_lite::Regex;
use serde_json::{json, Value};

use super::search::{get, BROWSER, OURSELVES};
use super::tools::{host_of, join, open_to_all};
use super::Asisten;
use crate::email::matrix::enc;

/// so many are shown
const SHOWN: usize = 3;
/// larger ones are not fetched: the small one beside them will do
const LARGEST: u64 = 6 << 20;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pic {
    pub title: String,
    pub page: String,
    pub large: String,
    pub small: String,
}

/// what HomeSuite's search app or DuckDuckGo brings: the same thing under other names
fn read(v: &Value, title: &str, page: &str, large: &str, small: &str) -> Vec<Pic> {
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let s = |k: &str| r[k].as_str().unwrap_or("").trim().to_string();
            Pic {
                title: s(title),
                page: s(page),
                large: itself(&s(large)),
                small: itself(&s(small)),
            }
        })
        .filter(|p| p.page.starts_with("http") && !(p.large.is_empty() && p.small.is_empty()))
        .collect()
}

/// The search app hands pictures through itself, by a path of its own: "/api/proxy/image?url=https%3A%2F%2F...&sig=..."
fn itself(url: &str) -> String {
    match url.split_once("/api/proxy/image?") {
        Some((_, q)) => q
            .split('&')
            .find_map(|p| p.strip_prefix("url="))
            .and_then(|u| percent_encoding::percent_decode_str(u).decode_utf8().ok())
            .map(|u| u.into_owned())
            .unwrap_or_default(),
        None => url.to_string(),
    }
}

fn cari(port: u16, word: &str) -> Result<Vec<Pic>, String> {
    let t = get(
        &format!(
            "http://127.0.0.1:{port}/api/search?type=images&safeMode=strict&q={}",
            enc(word)
        ),
        OURSELVES,
        true,
        25,
    )?;
    let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    Ok(read(&v, "title", "url", "imageUrl", "thumbnail"))
}

fn duck(word: &str) -> Result<Vec<Pic>, String> {
    static KEY: OnceLock<Regex> = OnceLock::new();
    let t = get(
        &format!(
            "https://duckduckgo.com/?q={}&iax=images&ia=images",
            enc(word)
        ),
        BROWSER,
        false,
        15,
    )?;
    let key = KEY
        .get_or_init(|| Regex::new(r#"vqd=["']?([\d-]+)"#).unwrap())
        .captures(&t)
        .ok_or("no key on the page")?[1]
        .to_string();
    let t = get(
        &format!(
            "https://duckduckgo.com/i.js?l=id-id&o=json&q={}&vqd={key}&f=,,,,,&p=1",
            enc(word)
        ),
        BROWSER,
        false,
        15,
    )?;
    let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    Ok(read(&v, "title", "url", "image", "thumbnail"))
}

fn wiki(lang: &str, word: &str) -> Result<Vec<Pic>, String> {
    let t = get(&format!("https://{lang}.wikipedia.org/w/api.php?action=query&format=json&utf8=1&generator=search&gsrsearch={}&gsrlimit=4&prop=pageimages%7Cinfo&inprop=url&piprop=thumbnail&pithumbsize=1000&pilimit=4", enc(word)), OURSELVES, false, 15)?;
    let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    let mut l: Vec<&Value> = v["query"]["pages"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .collect();
    l.sort_by_key(|p| p["index"].as_i64().unwrap_or(99));
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    Ok(l.iter()
        .map(|p| Pic {
            title: s(&p["title"]) + " - Wikipedia",
            page: s(&p["fullurl"]),
            large: s(&p["thumbnail"]["source"]),
            small: String::new(),
        })
        .filter(|p| !p.large.is_empty())
        .collect())
}

/// where pictures are looked for, one after the other
const PLACES: &[&str] = &["Cari", "DuckDuckGo", "Wikipedia (id)", "Wikipedia (en)"];

fn at(place: &str, port: u16, word: &str) -> Result<Vec<Pic>, String> {
    match place {
        "Cari" if port == 0 => Err("not here".into()),
        "Cari" => cari(port, word),
        "DuckDuckGo" => duck(word),
        "Wikipedia (id)" => wiki("id", word),
        _ => wiki("en", word),
    }
}

/// for the trial: what each place has, and how many of the first can be had
pub fn trial(port: u16, word: &str) {
    for name in PLACES {
        match at(name, port, word) {
            Ok(l) => {
                let n = l.len();
                let (got, why) = bring(l);
                println!("{name}: {n} pictures, {} fetched {why}", got.len());
            }
            Err(e) => println!("{name}, pictures: {e}"),
        }
    }
}

/// What the bytes are, and how large the picture is. What they claim to be counts for nothing: an SVG or a page is none.
pub fn picture(b: &[u8]) -> Option<(&'static str, u32, u32)> {
    let be = |i: usize| Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?) as u32);
    let le = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as u32);
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let n = |i: usize| Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?));
        return Some(("image/png", n(16)?, n(20)?));
    }
    if b.starts_with(b"GIF8") {
        return Some(("image/gif", le(6)?, le(8)?));
    }
    if b.starts_with(b"RIFF") && b.get(8..12)? == b"WEBP" {
        let n = |i: usize| {
            Some(u32::from_le_bytes([
                *b.get(i)?,
                *b.get(i + 1)?,
                *b.get(i + 2)?,
                0,
            ]))
        };
        return match b.get(12..16)? {
            b"VP8X" => Some(("image/webp", n(24)? + 1, n(27)? + 1)),
            b"VP8L" => {
                let v = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
                Some(("image/webp", (v & 0x3fff) + 1, (v >> 14 & 0x3fff) + 1))
            }
            _ => Some(("image/webp", le(26)? & 0x3fff, le(28)? & 0x3fff)),
        };
    }
    if b.starts_with(b"\xff\xd8") {
        let mut i = 2;
        loop {
            if *b.get(i)? != 0xff {
                return None;
            }
            match *b.get(i + 1)? {
                0xff => i += 1,
                0xc4 | 0xc8 | 0xcc => i += 2 + be(i + 2)? as usize,
                0xc0..=0xcf => return Some(("image/jpeg", be(i + 7)?, be(i + 5)?)),
                0xd9 | 0xda => return None,
                _ => i += 2 + be(i + 2)? as usize,
            }
        }
    }
    None
}

/// one picture, from the open internet only
fn fetch(url: &str, page: &str) -> Result<Vec<u8>, String> {
    // small ones often come with the results themselves
    if let Some((_, d)) = url
        .strip_prefix("data:image/")
        .and_then(|u| u.split_once(";base64,"))
    {
        use base64::Engine;
        return base64::engine::general_purpose::STANDARD
            .decode(d.trim())
            .map_err(|e| e.to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(true)
        .timeout(Duration::from_secs(15))
        .build();
    let mut url = url.to_string();
    for _ in 0..5 {
        let (host, port) = host_of(&url).ok_or("not an address")?;
        // behind a proxy the name is looked up there
        if std::env::var_os("HTTPS_PROXY").is_none() && !open_to_all(&host, port) {
            return Err("not on the internet".into());
        }
        let r = agent
            .get(&url)
            // Wikimedia wants to know who asks, and turns "browsers" without cookies away
            .set(
                "user-agent",
                if host.ends_with("wikimedia.org") {
                    OURSELVES
                } else {
                    BROWSER
                },
            )
            .set("accept", "image/webp,image/png,image/jpeg,image/*;q=0.8")
            .set("referer", page)
            .call()
            .map_err(|e| e.to_string())?;
        if (300..400).contains(&r.status()) {
            url = join(&url, r.header("location").ok_or("it leads nowhere")?);
            continue;
        }
        let mut b = vec![];
        r.into_reader()
            .take(LARGEST + 1)
            .read_to_end(&mut b)
            .map_err(|e| e.to_string())?;
        if b.len() as u64 > LARGEST {
            return Err("too large".into());
        }
        return Ok(b);
    }
    Err("it leads on and on".into())
}

/// a picture found, and its bytes
type Got = (Pic, Vec<u8>);

/// the first few that can be had, each from a page of its own and none of them twice
fn bring(l: Vec<Pic>) -> (Vec<Got>, String) {
    let mut out: Vec<Got> = vec![];
    let why = std::sync::Mutex::new(String::new());
    // several at once, in the order they were found
    for some in l.into_iter().take(12).collect::<Vec<_>>().chunks(4) {
        let why = &why;
        let got: Vec<Option<Got>> = std::thread::scope(|s| {
            let l: Vec<_> = some
                .iter()
                .map(|p| {
                    s.spawn(move || {
                        [&p.large, &p.small]
                            .into_iter()
                            .filter(|u| !u.is_empty())
                            .find_map(|u| {
                                let b = fetch(u, &p.page)
                                    .map_err(|e| *why.lock().unwrap() = e)
                                    .ok()?;
                                // an icon or a counter is no picture
                                let (_, w, h) = picture(&b)?;
                                (w >= 100 && h >= 100).then(|| (p.clone(), b))
                            })
                    })
                })
                .collect();
            l.into_iter().map(|t| t.join().ok().flatten()).collect()
        });
        for g in got.into_iter().flatten() {
            if out.len() < SHOWN && !out.iter().any(|o| o.0.page == g.0.page || o.1 == g.1) {
                out.push(g);
            }
        }
        if out.len() == SHOWN {
            break;
        }
    }
    let why = why.into_inner().unwrap();
    (out, why)
}

/// Does it ask to see something from the web? Not to draw it, not a picture out of a chat, and not one to be sent on.
pub fn wants_to_see(asked: &str) -> bool {
    static SEE: OnceLock<Regex> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    let a = asked.to_lowercase();
    SEE.get_or_init(|| Regex::new(r"\b(?:cari|carikan|cariin|carilah|tunjukkan|tunjukan|tunjukin|tampilkan|tampilin|lihatkan|liatin|lihatin|perlihatkan|kasih|kasi|berikan|beri|minta|mana|lihat|liat|kirim|kirimkan|kirimin|sertakan|dengan|ada)\b.{0,60}\b(?:gambar|gambarnya|gambar2|gambar-gambar|foto|fotonya|foto-foto|poto|potonya|potret|wajahnya|mukanya)\b|\b(?:seperti|kayak|kaya|bagaimana|gimana) (?:apa )?(?:rupa|wujud|bentuk|penampakan|tampang|wajah)|^\W*(?:foto|gambar) \w").unwrap())
        .is_match(&a)
        && !NOT
            .get_or_init(|| Regex::new(r"\b(?:buat|buatkan|buatin|buatlah|bikin|bikinin|bikinkan|desain|desainkan|gambarkan|gambarin|chat|wa|whatsapp|grup|group|telegram|email|imel|dikirim|mengirim|ngirim|ku|catatan|laptop|layar|browser)\b|\b(?:foto|gambar) ini\b|\bkirim\w*\b.*\bke\b").unwrap())
            .is_match(&a.replace("ke sini", "").replace("ke saya", "").replace("ke aku", ""))
}

/// "siapa itu Hachimi dan tunjukkan gambarnya": more than to see it
pub fn and_who(asked: &str) -> bool {
    static MORE: OnceLock<Regex> = OnceLock::new();
    MORE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:siapa|apa itu|apakah|jelaskan|ceritakan|info|informasi|tentang|kenapa|di mana|dimana|kapan|google)\b").unwrap()
    })
    .is_match(asked)
}

impl Asisten {
    pub(super) async fn show_pictures(
        self: &Arc<Self>,
        room: &str,
        word: &str,
        tell: bool,
    ) -> Result<String, String> {
        if word.is_empty() {
            return Err("yang dicari kosong".into());
        }
        let (port, w) = (self.search, word.to_string());
        let got = tokio::task::spawn_blocking(move || {
            let mut why = vec![];
            for name in PLACES {
                match at(name, port, &w) {
                    Ok(l) => {
                        let n = l.len();
                        let (got, no) = bring(l);
                        if !got.is_empty() {
                            return got;
                        }
                        why.push(format!("{name}: none of {n} could be fetched ({no})"));
                    }
                    Err(e) => why.push(format!("{name}: {e}")),
                }
            }
            println!("no pictures: {}", why.join("; "));
            vec![]
        });
        let about = async {
            if tell {
                self.search_web(word).await.ok()
            } else {
                None
            }
        };
        let (got, about) = tokio::join!(got, about);
        let got = got.map_err(|e| e.to_string())?;
        let mut said = vec![];
        for (n, (p, b)) in got.iter().enumerate() {
            let Some((mime, w, h)) = picture(b) else {
                continue;
            };
            let file = format!("gambar-{}.{}", n + 1, mime.trim_start_matches("image/"));
            let info = json!({"mimetype": mime, "size": b.len(), "w": w, "h": h});
            let mxc = self.mx.upload(&self.bot(), &file, mime, b.clone()).await?;
            let title: String = p.title.chars().take(120).collect();
            self.mx
                .send(
                    &self.bot(),
                    room,
                    "m.room.message",
                    &crate::util::random_token(12),
                    json!({"msgtype": "m.image", "body": format!("{title}\n{}", p.page), "filename": file, "url": mxc, "info": info, super::OWN: {"text": false}}),
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
            said.push(format!("{}. {title} | {}", said.len() + 1, p.page));
        }
        let about = about.map_or(String::new(), |t| format!("\n\nYang ditulis di web:\n{t}"));
        if said.is_empty() {
            return if about.is_empty() {
                Err("tidak ada gambar yang bisa diambil dari internet".into())
            } else {
                Ok(format!("Gambarnya tidak bisa diambil; katakan itu.{about}"))
            };
        }
        Ok(format!(
            "{} gambar hasil pencarian \"{word}\" sudah tampil di chat ini, masing-masing dengan alamat sumbernya:\n{}\nKamu tidak melihat isinya, jadi jangan menggambarkannya. Jangan menulis tautan gambarnya lagi.{about}",
            said.len(),
            said.join("\n")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_wants_to_see() {
        for q in [
            "cari si google siapa itu hachimi dan tunjukkan gambarnya",
            "carikan foto monas dong",
            "tunjukkan gambar kucing oren",
            "seperti apa rupa burung cendrawasih?",
            "foto candi prambanan",
            "siapa itu Hachimi? kirim gambarnya ke sini",
        ] {
            assert!(wants_to_see(q), "{q}");
        }
        for q in [
            "buatkan gambar kucing",
            "foto yang dikirim Rina kemarin mana?",
            "kirim foto ini ke Budi",
            "cari foto undangan di grup RT",
            "gambarkan suasana pagi",
            "siapa itu Hachimi?",
        ] {
            assert!(!wants_to_see(q), "{q}");
        }
    }

    #[test]
    fn what_a_picture_is() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 2, 0, 0, 0, 1, 0]);
        assert_eq!(picture(&png), Some(("image/png", 512, 256)));
        let jpg = b"\xff\xd8\xff\xe0\0\x04ab\xff\xc2\0\x11\x08\x01\x2c\x01\x90\x03";
        assert_eq!(picture(jpg), Some(("image/jpeg", 400, 300)));
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
        webp.extend([0x1f, 3, 0, 0x57, 2, 0]);
        assert_eq!(picture(&webp), Some(("image/webp", 800, 600)));
        assert_eq!(picture(b"<svg onload=alert(1)>"), None);
        assert_eq!(picture(b"\xff\xd8\xff"), None);
        assert_eq!(picture(b""), None);
    }

    #[test]
    fn results_are_read() {
        let v = json!({"results": [{"title": "A", "url": "https://a.id/x", "imageUrl": "https://a.id/x.jpg"}, {"title": "B", "url": "javascript:1", "imageUrl": "x"}, {"title": "C", "url": "https://c.id"}]});
        assert_eq!(read(&v, "title", "url", "imageUrl", "thumbnail").len(), 1);
        assert_eq!(
            itself("/api/proxy/image?url=https%3A%2F%2Fa.id%2Fx.jpg%3Fw%3D1&sig=ab"),
            "https://a.id/x.jpg?w=1"
        );
        assert_eq!(itself("https://a.id/x.jpg"), "https://a.id/x.jpg");
    }
}
