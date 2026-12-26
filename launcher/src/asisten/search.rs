//! Searching the web for the assistant. HomeSuite's own search app comes first. Where it brings nothing (it is switched
//! off, or the engine behind it turns this PC away for a while), DuckDuckGo is asked, and then Wikipedia.
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex_lite::Regex;
use serde_json::Value;

use crate::email::matrix::enc;
use crate::email::text::decode;

const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0.0.0 Safari/537.36";
/// Wikipedia wants to know who asks
const OURSELVES: &str = "HomeSuite (https://github.com/VCoklat/homesuite-windows-server)";

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Hit {
    pub title: String,
    /// when it was published, if that is known
    pub when: String,
    pub url: String,
    pub about: String,
}

fn get(url: &str, who: &str, here: bool, wait: u64) -> Result<String, String> {
    let r = ureq::AgentBuilder::new()
        .try_proxy_from_env(!here)
        .timeout(Duration::from_secs(wait))
        .build()
        .get(url)
        .set("user-agent", who)
        .set("accept-language", "id,en;q=0.8")
        .call()
        .map_err(|e| e.to_string())?;
    let mut b = vec![];
    r.into_reader()
        .take(4 << 20)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// what stands between the tags, on one line
fn plain(html: &str) -> String {
    static TAG: OnceLock<Regex> = OnceLock::new();
    let t = TAG
        .get_or_init(|| Regex::new(r"<[^>]*>").unwrap())
        .replace_all(html, "");
    decode(&t).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cari(port: u16, word: &str) -> Result<Vec<Hit>, String> {
    let t = get(
        &format!("http://127.0.0.1:{port}/api/search?q={}", enc(word)),
        OURSELVES,
        true,
        25,
    )?;
    let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    Ok(v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let s = |k: &str| r[k].as_str().unwrap_or("").trim().to_string();
            Hit {
                title: s("title"),
                when: s("publishedAt"),
                url: s("url"),
                about: s("snippet"),
            }
        })
        .collect())
}

fn duck(word: &str) -> Result<Vec<Hit>, String> {
    let url = format!("https://html.duckduckgo.com/html/?q={}&kl=id-id", enc(word));
    get(&url, BROWSER, false, 15).map(|t| duck_hits(&t))
}

/// the results on DuckDuckGo's plain page
fn duck_hits(html: &str) -> Vec<Hit> {
    static LINK: OnceLock<Regex> = OnceLock::new();
    static HREF: OnceLock<Regex> = OnceLock::new();
    static ABOUT: OnceLock<Regex> = OnceLock::new();
    let link =
        LINK.get_or_init(|| Regex::new(r"(?s)<a\b([^>]*\bresult__a\b[^>]*)>(.*?)</a>").unwrap());
    let href = HREF.get_or_init(|| Regex::new(r#"\bhref="([^"]*)""#).unwrap());
    let about = ABOUT.get_or_init(|| {
        Regex::new(
            r"(?s)<(?:a|div|span|td)\b[^>]*\bresult__snippet\b[^>]*>(.*?)</(?:a|div|span|td)>",
        )
        .unwrap()
    });
    let l: Vec<_> = link.captures_iter(html).collect();
    l.iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let to = decode(&href.captures(&c[1])?[1]).into_owned();
            // "//duckduckgo.com/l/?uddg=https%3A%2F%2F...&rut=..."
            let url = match to.split_once("uddg=") {
                Some((_, u)) => percent_encoding::percent_decode_str(u.split('&').next()?)
                    .decode_utf8()
                    .ok()?
                    .into_owned(),
                None => to,
            };
            // advertisements lead over its own address
            if !url.starts_with("http") || url.contains("duckduckgo.com/") {
                return None;
            }
            let end = l
                .get(i + 1)
                .map_or(html.len(), |n| n.get(0).unwrap().start());
            let rest = &html[c.get(0).unwrap().end()..end];
            Some(Hit {
                title: plain(&c[2]),
                when: String::new(),
                url,
                about: about
                    .captures(rest)
                    .map(|c| plain(&c[1]))
                    .unwrap_or_default(),
            })
        })
        .collect()
}

fn wiki(lang: &str, word: &str) -> Result<Vec<Hit>, String> {
    let url = format!("https://{lang}.wikipedia.org/w/api.php?action=query&format=json&utf8=1&generator=search&gsrsearch={}&gsrlimit=4&prop=extracts&exintro=1&explaintext=1&exlimit=4&exchars=700", enc(word));
    let t = get(&url, OURSELVES, false, 15)?;
    let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    Ok(wiki_hits(lang, &v))
}

fn wiki_hits(lang: &str, v: &Value) -> Vec<Hit> {
    let mut l: Vec<&Value> = v["query"]["pages"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .collect();
    l.sort_by_key(|p| p["index"].as_i64().unwrap_or(99));
    l.iter()
        .map(|p| {
            let title = p["title"].as_str().unwrap_or("");
            Hit {
                title: format!("{title} - Wikipedia"),
                when: String::new(),
                url: format!(
                    "https://{lang}.wikipedia.org/wiki/{}",
                    title.split(' ').map(enc).collect::<Vec<_>>().join("_")
                ),
                about: plain(p["extract"].as_str().unwrap_or("")),
            }
        })
        .filter(|h| !h.about.is_empty())
        .collect()
}

/// a place to search, and what it found or why it did not
type Tried = (&'static str, Result<Vec<Hit>, String>);

/// when the search app last brought nothing: it takes its time for that, so the others come first for a while
static DRY: Mutex<Option<Instant>> = Mutex::new(None);

/// all of them, or just until one brings something
fn ask(port: u16, word: &str, all: bool) -> Vec<Tried> {
    let mut places = vec!["DuckDuckGo", "Wikipedia (id)", "Wikipedia (en)"];
    let dry = DRY
        .lock()
        .unwrap()
        .is_some_and(|t| t.elapsed() < Duration::from_secs(900));
    if port > 0 {
        // an encyclopedia knows few of today's prices: the app is asked before that
        places.insert(usize::from(dry), "Cari");
    }
    let mut out: Vec<Tried> = vec![];
    for name in places {
        let r = match name {
            "Cari" => cari(port, word),
            "DuckDuckGo" => duck(word),
            "Wikipedia (id)" => wiki("id", word),
            _ => wiki("en", word),
        };
        let good = r.as_ref().is_ok_and(|l| !l.is_empty());
        if name == "Cari" {
            *DRY.lock().unwrap() = (!good).then(Instant::now);
        }
        out.push((name, r));
        if good && !all {
            break;
        }
    }
    out
}

pub fn find(port: u16, word: &str) -> Result<Vec<Hit>, String> {
    let mut l = ask(port, word, false);
    match l.pop() {
        Some((name, Ok(h))) if !h.is_empty() => {
            if !l.is_empty() {
                println!("searched at {name}: {}", why(&l));
            }
            Ok(h)
        }
        last => {
            l.extend(last);
            println!("nothing was found: {}", why(&l));
            Err("tidak ada hasil (internet mati, atau semua mesin pencari sedang menolak)".into())
        }
    }
}

fn why(l: &[Tried]) -> String {
    l.iter()
        .map(|(n, r)| match r {
            Ok(_) => format!("{n} had nothing"),
            Err(e) => format!("{n}: {}", e.chars().take(120).collect::<String>()),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// HomeSuite-Server --asisten-uji cari <port of the search app, or 0> <words>: what each place finds. The search engines
/// turn away many computers in data centres, so nothing found is no failure; pages that are read wrongly are seen here.
pub fn trial(port: u16, word: &str) -> i32 {
    for (name, r) in ask(port, word, true) {
        match r {
            Ok(l) => {
                println!("{name}: {} results", l.len());
                for h in l.iter().take(3) {
                    println!(
                        "   {} | {} | {}",
                        h.title,
                        h.url,
                        h.about.chars().take(160).collect::<String>()
                    );
                }
            }
            Err(e) => println!("{name}: {e}"),
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn results_of_duckduckgo() {
        let page = r##"<div class="result results_links results_links_deep result--ad "><h2 class="result__title"><a rel="nofollow" class="result__a" href="https://duckduckgo.com/y.js?ad_domain=x.com&amp;u3=abc">Iklan</a></h2><a class="result__snippet" href="https://duckduckgo.com/y.js?x">Beli</a></div>
<div class="result results_links results_links_deep web-result "><div class="links_main links_deep result__body">
<h2 class="result__title"><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fid.wikipedia.org%2Fwiki%2FPresiden_Indonesia&amp;rut=0a1b">Presiden Indonesia - <b>Wikipedia</b></a></h2>
<div class="result__extras"><a class="result__url" href="//duckduckgo.com/l/?uddg=x"> id.wikipedia.org/wiki/Presiden_Indonesia </a></div>
<a class="result__snippet" href="//duckduckgo.com/l/?uddg=x">Petahana sejak 20 Oktober 2024 adalah <b>Prabowo</b> Subianto &amp; wakilnya.</a></div></div>
<div class="result web-result"><h2 class="result__title"><a class="result__a" rel="nofollow" href="https://www.detik.com/a?b=1&amp;c=2">Berita</a></h2></div>"##;
        let l = duck_hits(page);
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!(
            l[0],
            Hit {
                title: "Presiden Indonesia - Wikipedia".into(),
                when: String::new(),
                url: "https://id.wikipedia.org/wiki/Presiden_Indonesia".into(),
                about: "Petahana sejak 20 Oktober 2024 adalah Prabowo Subianto & wakilnya.".into(),
            }
        );
        assert_eq!(l[1].url, "https://www.detik.com/a?b=1&c=2");
        assert!(l[1].about.is_empty());
        assert!(duck_hits("<html><body>anomaly</body></html>").is_empty());
    }

    #[test]
    fn results_of_wikipedia() {
        let v = json!({"query": {"pages": {
            "7": {"index": 2, "title": "Istana Merdeka", "extract": "Istana Merdeka adalah ..."},
            "3": {"index": 1, "title": "Presiden Indonesia", "extract": "Presiden Republik Indonesia adalah kepala negara."},
            "9": {"index": 3, "title": "Kosong", "extract": ""}
        }}});
        let l = wiki_hits("id", &v);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].title, "Presiden Indonesia - Wikipedia");
        assert_eq!(l[0].url, "https://id.wikipedia.org/wiki/Presiden_Indonesia");
        assert!(wiki_hits("id", &json!({"batchcomplete": ""})).is_empty());
    }
}
