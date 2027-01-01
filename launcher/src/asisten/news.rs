//! The news out of the feeds that the person follows (yarr), and what is said on Reddit (Redlib), both of them on this PC.
//! The whole text of each article is read, and of each thread the replies too: the model makes a few sentences of one
//! after the other, for all of them at once would be far more than it can take in.
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use regex_lite::Regex;
use serde_json::{json, Value};

use super::{llm, Asisten};
use crate::email::matrix::enc;
use crate::email::plain_text;

/// what the launcher tells of the two: their ports here, and the reader's name and password if it has one
pub const RSS: &str = "HOMESUITE_RSS";
pub const RSS_AUTH: &str = "HOMESUITE_RSS_AUTH";
pub const REDDIT: &str = "HOMESUITE_REDDIT";

/// shorter than this is only the beginning of an article: the page itself is read
const WHOLE: usize = 1500;
/// a thread, with its replies
const THREAD: usize = 40_000;

fn port(name: &str) -> Option<u16> {
    std::env::var(name).ok()?.parse().ok()
}

fn get(url: &str, cookie: &str, wait: u64) -> Result<String, String> {
    let mut r = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(wait))
        .build()
        .get(url);
    if !cookie.is_empty() {
        r = r.set("cookie", cookie);
    }
    let r = r.call().map_err(|e| match e {
        ureq::Error::Status(c, _) => format!("dijawab {c}"),
        e => e.to_string(),
    })?;
    let mut b = vec![];
    r.into_reader()
        .take(12 << 20)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// one article or thread
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Piece {
    pub title: String,
    pub from: String,
    pub when: String,
    pub url: String,
    pub text: String,
}

// ------------------------------------------------------------------------------------------------ the feeds
struct Feeds {
    at: String,
    cookie: String,
}

impl Feeds {
    fn open() -> Result<Feeds, String> {
        let port = port(RSS).ok_or("pembaca RSS sedang tidak dinyalakan di HomeSuite")?;
        let at = format!("http://127.0.0.1:{port}");
        let mut cookie = String::new();
        if let Some((user, word)) = std::env::var(RSS_AUTH)
            .ok()
            .as_deref()
            .and_then(|a| a.split_once(':'))
        {
            let r = ureq::AgentBuilder::new()
                .redirects(0)
                .timeout(Duration::from_secs(15))
                .build()
                .post(&format!("{at}/login"))
                .send_form(&[("username", user), ("password", word)])
                .map_err(|e| e.to_string())?;
            cookie = r
                .all("set-cookie")
                .iter()
                .filter_map(|c| c.split(';').next())
                .collect::<Vec<_>>()
                .join("; ");
        }
        Ok(Feeds { at, cookie })
    }

    fn json(&self, path: &str) -> Result<Value, String> {
        serde_json::from_str(&get(&format!("{}{path}", self.at), &self.cookie, 40)?)
            .map_err(|e| e.to_string())
    }

    /// The newest that fit, with their whole text. `word`: what they are about, or empty.
    fn newest(&self, word: &str, n: usize) -> Result<Vec<Piece>, String> {
        let names: HashMap<i64, String> = self
            .json("/api/feeds")?
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| Some((f["id"].as_i64()?, f["title"].as_str()?.to_string())))
            .collect();
        if names.is_empty() {
            return Err("belum ada langganan di RSS".into());
        }
        // the name of a feed counts as well: "berita dari Kompas"
        let feed = (!word.is_empty())
            .then(|| {
                let w = word.to_lowercase();
                names
                    .iter()
                    .find(|(_, t)| {
                        let t = t.to_lowercase();
                        t.contains(&w) || w.len() > 3 && t.len() > 3 && w.contains(&t)
                    })
                    .map(|(id, _)| *id)
            })
            .flatten();
        let asked = match (feed, word) {
            (Some(id), _) => format!("/api/items?feed_id={id}"),
            (None, "") => "/api/items".into(),
            (None, w) => format!("/api/items?search={}", enc(w)),
        };
        let v = self.json(&asked)?;
        let mut l: Vec<&Value> = v["list"].as_array().into_iter().flatten().collect();
        // not five times the same feed, where there are others
        if feed.is_none() && word.is_empty() {
            let mut had: HashMap<i64, usize> = HashMap::new();
            l.sort_by_cached_key(|i| {
                let n = had.entry(i["feed_id"].as_i64().unwrap_or(0)).or_default();
                *n += 1;
                *n
            });
        }
        Ok(std::thread::scope(|s| {
            let t: Vec<_> = l
                .into_iter()
                .take(n)
                .map(|i| {
                    let names = &names;
                    s.spawn(move || self.whole(i, names))
                })
                .collect();
            t.into_iter().filter_map(|t| t.join().ok()).collect()
        }))
    }

    fn whole(&self, i: &Value, names: &HashMap<i64, String>) -> Piece {
        let s = |k: &str| i[k].as_str().unwrap_or("").to_string();
        let mut text = i["id"]
            .as_i64()
            .and_then(|id| self.json(&format!("/api/items/{id}")).ok())
            .and_then(|v| v["content"].as_str().map(|c| plain_text(c, 60_000)))
            .unwrap_or_default();
        let url = s("link");
        if text.chars().count() < WHOLE && url.starts_with("http") {
            // a link to Reddit has its replies there
            let page = match thread_in(&url) {
                Some(t) => thread(&t).map(|p| p.text),
                None => self
                    .json(&format!("/page?url={}", enc(&url)))
                    .map(|v| plain_text(v["content"].as_str().unwrap_or(""), 60_000)),
            };
            if let Ok(p) = page {
                if p.chars().count() > text.chars().count() {
                    text = p;
                }
            }
        }
        Piece {
            title: s("title"),
            from: i["feed_id"]
                .as_i64()
                .and_then(|f| names.get(&f).cloned())
                .unwrap_or_default(),
            when: s("date")
                .chars()
                .take(16)
                .collect::<String>()
                .replace('T', " "),
            url,
            text,
        }
    }
}

// ------------------------------------------------------------------------------------------------ Reddit
/// the thread that an address leads to, wherever it is read: "/r/indonesia/comments/1abc"
pub fn thread_in(s: &str) -> Option<String> {
    static T: OnceLock<Regex> = OnceLock::new();
    T.get_or_init(|| Regex::new(r"/((?:r|u|user)/[\w-]{2,30}/comments/[a-z0-9]{4,10})\b").unwrap())
        .captures(s)
        .map(|c| format!("/{}", &c[1]))
}

/// "r/indonesia", "http://100.107.4.116:8484/r/indonesia.rss", or the bare name
pub fn sub_in(s: &str) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    static NAME: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s/(])r/([a-z0-9_]{2,24}(?:\+[a-z0-9_]{2,24})*)").unwrap()
    })
    .captures(s)
    .map(|c| c[1].to_string())
    .or_else(|| {
        NAME.get_or_init(|| Regex::new(r"^[A-Za-z0-9_]{2,24}$").unwrap())
            .is_match(s.trim())
            .then(|| s.trim().to_string())
    })
}

fn reddit(path: &str) -> Result<String, String> {
    let port = port(REDDIT).ok_or("Reddit (Redlib) sedang tidak dinyalakan di HomeSuite")?;
    get(&format!("http://127.0.0.1:{port}{path}"), "", 40)
}

/// what stands between two marks
fn between<'a>(s: &'a str, from: &str, to: &str) -> &'a str {
    s.split_once(from)
        .and_then(|x| x.1.split_once(to))
        .map_or("", |x| x.0)
}

/// The replies on a page of Redlib, each under the one that it answers: "  [12] u/budi: ..."
fn replies(page: &str) -> Vec<String> {
    static MARK: OnceLock<Regex> = OnceLock::new();
    let mark = MARK.get_or_init(|| {
        Regex::new(r#"<blockquote[^>]*>|</blockquote>|<p class="comment_score" title="([^"]*)"|<(?:a|span) class="comment_author[^>]*>([^<]*)<|<div class="comment_body(?:_filtered)?[^>]*>"#).unwrap()
    });
    let mut out = vec![];
    // which of the open quotes hold replies; others are part of what somebody wrote
    let mut open: Vec<bool> = vec![];
    let (mut score, mut who) = (String::new(), String::new());
    let mut skip = 0;
    for c in mark.captures_iter(page) {
        let m = c.get(0).unwrap();
        if m.start() < skip {
            continue;
        }
        let t = m.as_str();
        if let Some(s) = c.get(1) {
            score = s.as_str().into();
        } else if let Some(w) = c.get(2) {
            who = w.as_str().trim().into();
        } else if t == "</blockquote>" {
            open.pop();
        } else if t.starts_with("<blockquote") {
            open.push(t.contains("\"replies\""));
        } else {
            // it goes as far as its own replies begin
            let rest = &page[m.end()..];
            let end = rest
                .find("<blockquote class=\"replies\">")
                .unwrap_or(rest.len());
            skip = m.end() + end;
            let text = plain_text(&rest[..end], 4000);
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !text.is_empty() {
                let deep = open.iter().filter(|r| **r).count();
                out.push(format!("{}[{score}] {who}: {text}", "  ".repeat(deep)));
            }
        }
    }
    out
}

/// a thread: what was posted, and what was answered, down to the last reply that fits
fn thread(path: &str) -> Result<Piece, String> {
    static MORE: OnceLock<Regex> = OnceLock::new();
    let page = reddit(&format!("{path}?sort=top"))?;
    let title = plain_text(between(&page, "<h1 class=\"post_title\">", "</h1>"), 400);
    if title.trim().is_empty() {
        return Err("utasnya tidak bisa dibaca".into());
    }
    let body = plain_text(
        between(
            &page,
            "<div class=\"post_body\">",
            "<div class=\"post_score\"",
        ),
        12_000,
    );
    let mut l = replies(&page);
    let mut long: usize = l.iter().map(|x| x.len()).sum();
    // Reddit leaves the deeper ones out: they are behind links of their own
    let more: Vec<String> = MORE
        .get_or_init(|| {
            Regex::new(r#"<a class="deeper_replies" href="(/r/[^"?#]+)[^"]*""#).unwrap()
        })
        .captures_iter(&page)
        .map(|c| c[1].to_string())
        .take(6)
        .collect();
    for m in more {
        if long > THREAD {
            break;
        }
        let Ok(p) = reddit(&m) else { continue };
        let new: Vec<String> = replies(&p)
            .into_iter()
            .filter(|r| !l.iter().any(|x| x.trim() == r.trim()))
            .collect();
        long += new.iter().map(|x| x.len()).sum::<usize>();
        l.extend(new);
    }
    let mut text = body.trim().to_string();
    text.push_str(&format!(
        "\n\nBALASAN ({} dibaca, [skor] nama: isi; yang menjorok menjawab yang di atasnya):\n",
        l.len()
    ));
    for r in &l {
        if text.len() > THREAD {
            break;
        }
        text.push_str(r);
        text.push('\n');
    }
    Ok(Piece {
        title: title.trim().into(),
        from: path
            .split('/')
            .nth(2)
            .map(|s| format!("r/{s}"))
            .unwrap_or_default(),
        when: String::new(),
        url: format!("https://www.reddit.com{path}"),
        text,
    })
}

/// the threads of a subreddit, in the order that Reddit has them
fn threads(sub: &str, word: &str, n: usize) -> Result<Vec<Piece>, String> {
    let l: Vec<String> = if word.is_empty() {
        let feed = reddit(&format!("/r/{sub}/hot.rss"))?;
        feed.split("<item>").skip(1).filter_map(thread_in).collect()
    } else {
        let at = if sub == "popular" {
            String::new()
        } else {
            format!("/r/{sub}")
        };
        let page = reddit(&format!(
            "{at}/search?q={}&restrict_sr=on&sort=relevance&t=month",
            enc(word)
        ))?;
        page.split("class=\"post_title\"")
            .skip(1)
            .filter_map(thread_in)
            .collect()
    };
    let mut once: Vec<String> = vec![];
    for t in l {
        if !once.contains(&t) {
            once.push(t);
        }
    }
    if once.is_empty() {
        return Err(format!("tidak ada kiriman di r/{sub}"));
    }
    let got: Vec<Piece> = std::thread::scope(|s| {
        let t: Vec<_> = once
            .iter()
            .take(n)
            .map(|t| s.spawn(move || thread(t)))
            .collect();
        t.into_iter().filter_map(|t| t.join().ok()?.ok()).collect()
    });
    if got.is_empty() {
        return Err("Reddit sedang menolak, coba lagi beberapa menit lagi".into());
    }
    Ok(got)
}

// ------------------------------------------------------------------------------------------------ the talk
/// Is it about the news that the person follows, or about Reddit? Not the news of somebody, and not of a chat.
pub fn about_news(a: &str) -> bool {
    static NEWS: OnceLock<Regex> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    NEWS.get_or_init(|| Regex::new(r"\b(?:reddit|subreddit|redlib|yarr|rss)\b|(?:^|[\s/])r/\w{2,}|/comments/[a-z0-9]{4}|\b(?:rangkum|rangkumin|rangkumkan|rangkuman|ringkas|ringkasin|ringkaskan|ringkasan|baca|bacain|bacakan|summary|summarize|ada|apa|cek|kasih|tampilkan|minta)\b.{0,40}\b(?:berita|news)\b|\b(?:berita|news)\b.{0,30}\b(?:hari ini|terbaru|terkini|pagi ini|minggu ini|langganan|apa)\b").unwrap())
        .is_match(a)
        && !NOT
            .get_or_init(|| Regex::new(r"\b(?:chat|wa|whatsapp|grup|group|email|imel|surat|laptop|nyalakan|matikan|pasang)\b|\bberita acara\b").unwrap())
            .is_match(a)
}

/// what the model is told above it
const HEAD: &str = "Teks penuh dan balasannya sudah dibaca dan dirangkum:\n\n";

/// What was read is an answer already, unless more is asked of it: a small model would only write it all again, and
/// leave half of it out.
pub fn as_it_is<'a>(got: &'a str, asked: &str) -> Option<&'a str> {
    static MORE: OnceLock<Regex> = OnceLock::new();
    let more = MORE.get_or_init(|| Regex::new(r"(?i)\b(?:mana|paling|bandingkan|menurut|kenapa|mengapa|analisis|analisa|dampak|kesimpulan|tabel|pdf|word|kirim|catat|jadwal|inggris|english)\w*\b").unwrap());
    got.strip_prefix(HEAD).filter(|_| !more.is_match(asked))
}

const RULES: &str = "Kamu merangkum satu tulisan untuk {nama}. Tulis isinya dalam bahasa Indonesia: 2 sampai 4 kalimat untuk berita, dengan siapa, apa, kapan, di mana, dan angkanya. Untuk utas Reddit: satu kalimat tentang kirimannya, lalu pendapat utama di balasan, pendapat yang berlawanan, dan saran yang paling disetujui (skor tertinggi). Hanya yang tertulis di sana, jangan menambah.";
const FORM: &str = r#"{"type":"object","additionalProperties":false,"required":["isi"],"properties":{"isi":{"type":"string","maxLength":900}}}"#;

/// a long text in parts that the model can take in, cut between lines
pub(super) fn parts(text: &str, most: usize, count: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for l in text.lines() {
        if out.last().unwrap().chars().count() + l.chars().count() > most
            && !out.last().unwrap().is_empty()
        {
            if out.len() == count {
                break;
            }
            out.push(String::new());
        }
        let o = out.last_mut().unwrap();
        o.extend(l.chars().take(most));
        o.push('\n');
    }
    out.retain(|p| !p.trim().is_empty());
    out
}

impl Asisten {
    /// `from`: "reddit" or "rss"; `sub`: a subreddit, or an address; `asked`: what the person wrote, which counts more
    pub(super) async fn news(
        self: &Arc<Self>,
        room: &str,
        from: &str,
        sub: &str,
        word: &str,
        n: u64,
        asked: &str,
    ) -> Result<String, String> {
        let n = if n == 0 { 5 } else { n.clamp(1, 8) as usize };
        let a = asked.to_lowercase();
        let one = thread_in(asked).or_else(|| thread_in(sub));
        let named = asked
            .split_whitespace()
            .find_map(|w| w.contains("r/").then(|| sub_in(w)).flatten());
        let of_reddit = one.is_some()
            || named.is_some()
            || a.contains("reddit")
            || a.contains("redlib")
            || from == "reddit" && !a.contains("rss") && !a.contains("yarr");
        let sub = named
            .or_else(|| sub_in(sub))
            .unwrap_or_else(|| "indonesia".into());
        let topic = word.trim().to_string();
        let w = topic.clone();
        let got = tokio::task::spawn_blocking(move || match one {
            Some(t) => thread(&t).map(|p| vec![p]),
            None if of_reddit => threads(&sub, &w, n),
            None => Feeds::open().and_then(|f| f.newest(&w, n)),
        })
        .await
        .map_err(|e| e.to_string())?;
        let l = match got {
            Ok(l) if !l.is_empty() => l,
            r if of_reddit => return Err(r.err().unwrap_or_else(|| "tidak ada".into())),
            r => {
                // nothing in the feeds: the web has news as well
                let why = r
                    .err()
                    .unwrap_or_else(|| "tidak ada yang cocok di langganan RSS".into());
                let w = if topic.is_empty() {
                    "berita Indonesia hari ini".to_string()
                } else {
                    format!("berita {topic}")
                };
                return Ok(format!(
                    "({why}; ini dari pencarian web)\n{}",
                    self.search_web(&w).await?
                ));
            }
        };
        let (mind, _) = self.mind_for(room).await?;
        let rules = RULES.replace("{nama}", &self.person());
        // three letters are about one token, and the answer needs room as well
        let most = if mind.local {
            (self.engine.state().ctx * 2).clamp(4000, 30_000)
        } else {
            60_000
        };
        let count = if l.len() == 1 { 4 } else { 2 };
        let stop = self.stop_of(room);
        let mut out = String::new();
        for (i, p) in l.iter().enumerate() {
            let mut short: Vec<String> = vec![];
            let all = parts(&p.text, most, count);
            for (k, text) in all.iter().enumerate() {
                if stop.load(Ordering::SeqCst) {
                    return Err("dihentikan".into());
                }
                let part = if all.len() > 1 {
                    format!(" (bagian {} dari {})", k + 1, all.len())
                } else {
                    String::new()
                };
                let msgs = json!([{"role": "system", "content": rules}, {"role": "user", "content": format!("JUDUL: {}{part}\nDARI: {}\n\n{text}", p.title, p.from)}]);
                let (m, s) = (mind.clone(), stop.clone());
                let r = tokio::task::spawn_blocking(move || {
                    llm::fill(&m, msgs, "rangkuman", FORM, 420, &s)
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                match r {
                    Ok((v, _)) => short.push(v["isi"].as_str().unwrap_or("").trim().into()),
                    Err(e) => println!("a text could not be made short: {e}"),
                }
            }
            let short = match short.join(" ") {
                s if s.trim().is_empty() => p.text.chars().take(500).collect(),
                s => s,
            };
            let of = [p.from.as_str(), p.when.as_str()]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "**{}. {}** ({of})\n{short}\n[Baca selengkapnya]({})\n\n",
                i + 1,
                p.title.replace('*', ""),
                p.url
            ));
        }
        Ok(format!("{HEAD}{}", out.trim_end()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_meant() {
        assert_eq!(
            sub_in("http://100.107.4.116:8484/r/indonesia.rss").as_deref(),
            Some("indonesia")
        );
        assert_eq!(sub_in("r/finansial").as_deref(), Some("finansial"));
        assert_eq!(sub_in("indonesia").as_deref(), Some("indonesia"));
        assert_eq!(sub_in("berita hari ini"), None);
        assert_eq!(
            thread_in("https://www.reddit.com/r/indonesia/comments/1pabcd/judul_x/?a=1").as_deref(),
            Some("/r/indonesia/comments/1pabcd")
        );
        assert_eq!(thread_in("http://127.0.0.1:1/r/indonesia"), None);
        for q in [
            "rangkum http://100.107.4.116:8484/r/indonesia.rss",
            "rangkum berita hari ini",
            "apa yang ramai di reddit?",
            "berita terbaru apa?",
            "summary berita dari yarr",
        ] {
            assert!(about_news(q), "{q}");
        }
        for q in [
            "rangkum chat grup",
            "buat berita acara serah terima",
            "apa kabar?",
            "ada berita di grup RT?",
        ] {
            assert!(!about_news(q), "{q}");
        }
    }

    #[test]
    fn replies_under_replies() {
        let c = |id: &str, n: &str, who: &str, body: &str, inner: &str| {
            format!(
                r##"<div id="{id}" class="comment" data-comment-id="{id}"><p class="comment_score" title="{n}">{n}</p><details open><summary><a class="comment_author  " href="/user/x">u/{who}</a></summary><div class="comment_body ">{body}</div><blockquote class="replies">{inner}</blockquote></details></div>"##
            )
        };
        let deep = c(
            "b",
            "3",
            "sari",
            "<div class=\"md\"><blockquote><p>kutipan</p></blockquote><p>tidak setuju</p></div>",
            &c("d", "1", "dodi", "<p>kenapa?</p>", ""),
        );
        let page = c("a", "12", "budi", "<p>setuju &amp; bagus</p>", &deep)
            + &c("e", "2", "eka", "<p>lain</p>", "");
        let l = replies(&page);
        assert_eq!(l.len(), 4, "{l:?}");
        assert_eq!(l[0], "[12] u/budi: setuju & bagus");
        assert!(
            l[1].starts_with("  [3] u/sari:") && l[1].ends_with("tidak setuju"),
            "{}",
            l[1]
        );
        assert_eq!(l[2], "    [1] u/dodi: kenapa?");
        assert_eq!(l[3], "[2] u/eka: lain");
    }

    #[test]
    fn long_texts_in_parts() {
        let t = "satu dua tiga\n".repeat(100);
        let p = parts(&t, 300, 3);
        assert!(p.len() == 3 && p.iter().all(|x| x.chars().count() <= 320));
        assert_eq!(parts("pendek", 300, 3), ["pendek\n"]);
    }
}
