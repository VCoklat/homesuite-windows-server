//! Searching the web for the assistant. HomeSuite's own search app comes first. Where it brings nothing (it is switched
//! off, or the engine behind it turns this PC away for a while), DuckDuckGo is asked, and then Wikipedia.
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex_lite::Regex;
use serde_json::Value;

use crate::email::matrix::enc;
use crate::email::text::decode;

pub(super) const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0.0.0 Safari/537.36";
/// Wikipedia wants to know who asks
pub(super) const OURSELVES: &str =
    "HomeSuite (https://github.com/VCoklat/homesuite-windows-server)";
/// so much of what is said about a page is given on, in letters
pub const ABOUT: usize = 700;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Hit {
    pub title: String,
    /// when it was published, if that is known
    pub when: String,
    pub url: String,
    pub about: String,
}

pub(super) fn get(url: &str, who: &str, here: bool, wait: u64) -> Result<String, String> {
    // one for this PC and one for elsewhere, so that a line that is open already is used again
    static ALL: [OnceLock<ureq::Agent>; 2] = [OnceLock::new(), OnceLock::new()];
    let r = ALL[usize::from(here)]
        .get_or_init(|| ureq::AgentBuilder::new().try_proxy_from_env(!here).build())
        .get(url)
        .timeout(Duration::from_secs(wait))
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

/// The sentences of a text. "Ir. H. Joko" is not the end of one.
fn sentences(text: &str) -> Vec<String> {
    const TITLES: &[&str] = &[
        "prof", "purn", "jend", "letjen", "mayjen", "brigjen", "komjen", "irjen", "almh",
    ];
    let mut out = vec![];
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut from = 0;
        for (i, _) in line.match_indices(['.', '!', '?']) {
            let next = line[i + 1..]
                .strip_prefix(' ')
                .and_then(|r| r.chars().next());
            let before = line[from..i]
                .rsplit(|c: char| !c.is_alphanumeric())
                .next()
                .unwrap_or("");
            let title = before.chars().count() <= 3
                && before.chars().next().is_some_and(char::is_uppercase)
                || TITLES.contains(&before.to_lowercase().as_str());
            if !title && next.is_some_and(|c| c.is_uppercase() || c.is_ascii_digit() || c == '"') {
                out.push(line[from..=i].trim().to_string());
                from = i + 1;
            }
        }
        out.push(line[from..].trim().to_string());
    }
    out.retain(|s| !s.is_empty());
    out
}

/// What a long beginning says about the question, in at most so many letters: its first sentence, and then those that
/// tell how it is now, or that have the words that were looked for. Who holds an office often stands far behind.
fn gist(text: &str, word: &str, most: usize) -> String {
    static NOW: OnceLock<Regex> = OnceLock::new();
    let now = NOW.get_or_init(|| {
        Regex::new(r"(?i)\b(?:petahana|saat ini|sekarang|kini|sedang menjabat|menjabat sejak|dijabat oleh|incumbent|currently|current|sejak (?:\d{1,2} \w+ )?20\d\d|since (?:\d{1,2} \w+ |\w+ (?:\d{1,2}, )?)?20\d\d)\b").unwrap()
    });
    let l = sentences(text);
    let whole = l.join(" ");
    if whole.chars().count() <= most {
        return whole;
    }
    let low = word.to_lowercase();
    let words: Vec<&str> = low
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 3 && !["siapa", "sekarang", "berapa"].contains(w))
        .collect();
    let worth = |s: &str| {
        let low = s.to_lowercase();
        3 * usize::from(now.is_match(s)) + words.iter().filter(|w| low.contains(**w)).count()
    };
    let short = |s: &str, n: usize| -> String {
        if s.chars().count() <= n {
            return s.into();
        }
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    };
    let mut take = vec![(0, short(&l[0], most * 2 / 5))];
    let mut left = most.saturating_sub(take[0].1.chars().count());
    let mut order: Vec<usize> = (1..l.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(worth(&l[*i])));
    for i in order {
        // " … " stands where something was left out
        let n = l[i].chars().count() + 3;
        if n <= left {
            left -= n;
            take.push((i, l[i].clone()));
        } else if worth(&l[i]) >= 3 && left > 80 {
            take.push((i, short(&l[i], left - 3)));
            left = 0;
        }
    }
    take.sort_by_key(|t| t.0);
    let mut out = String::new();
    let mut last = 0;
    for (i, t) in take {
        if !out.is_empty() {
            out.push_str(if i == last + 1 { " " } else { " … " });
        }
        out.push_str(&t);
        last = i;
    }
    out
}

/// Who holds an office now, as the box beside its article says: "| incumbent = [[Prabowo Subianto]]". The article itself
/// often does not come to that.
fn holder(wikitext: &str) -> Option<String> {
    static ASIDE: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    static MARKS: OnceLock<Regex> = OnceLock::new();
    let clean = |v: &str| -> String {
        // sources and remarks
        let v = ASIDE
            .get_or_init(|| Regex::new(r"<!--.*?-->|<ref[^>]*/>|<ref.*?</ref>|<ref.*$").unwrap())
            .replace_all(v, "");
        // "[[Prabowo Subianto|Prabowo]]", "{{nowrap|20 Oktober 2024}}"
        let v = LINK
            .get_or_init(|| Regex::new(r"\[\[(?:[^\]|]*\|)?([^\]]*)\]\]").unwrap())
            .replace_all(&v, "$1");
        let v = MARKS
            .get_or_init(|| Regex::new(r"\{\{[^{}|]*\||\{\{|\}\}|'{2,}").unwrap())
            .replace_all(&v, "");
        plain(&v.replace("<br", ", <br")).replace(" ,", ",")
    };
    let (mut who, mut since) = (String::new(), String::new());
    for l in wikitext.lines() {
        let Some((k, v)) = l.trim().strip_prefix('|').and_then(|l| l.split_once('=')) else {
            continue;
        };
        let to = match k.to_lowercase().replace([' ', '_', '\t'], "").as_str() {
            "incumbent" | "petahana" | "pejabatsekarang" => &mut who,
            "incumbentsince" | "petahanasejak" => &mut since,
            _ => continue,
        };
        if to.is_empty() {
            *to = clean(v);
        }
    }
    if who.is_empty() || who.chars().count() > 160 {
        return None;
    }
    Some(if since.is_empty() || since.chars().count() > 60 {
        format!("Yang menjabat sekarang: {who}.")
    } else {
        format!("Yang menjabat sekarang: {who}, sejak {since}.")
    })
}

fn wiki(lang: &str, word: &str) -> Result<Vec<Hit>, String> {
    // the whole beginning of each, and the box beside it
    let url = format!("https://{lang}.wikipedia.org/w/api.php?action=query&format=json&utf8=1&generator=search&gsrsearch={}&gsrlimit=4&prop=extracts%7Crevisions&exintro=1&explaintext=1&exlimit=4&rvprop=content&rvslots=main&rvsection=0", enc(word));
    // now and then it brings nothing at first, and all of it a moment later
    let mut last = Ok(vec![]);
    for wait in [0, 900] {
        std::thread::sleep(Duration::from_millis(wait));
        last = get(&url, OURSELVES, false, 15).and_then(|t| {
            let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
            match v["error"]["info"].as_str() {
                Some(e) => Err(e.to_string()),
                None => Ok(wiki_hits(lang, &v, word)),
            }
        });
        if last.as_ref().is_ok_and(|l| !l.is_empty()) {
            break;
        }
    }
    last
}

/// how well a title fits what was looked for; 0 if it shares no word with it ("kapolri")
fn near(title: &str, word: &str) -> i32 {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 2)
            .map(str::to_string)
            .collect()
    };
    let (t, w) = (words(title), words(word));
    let same = t.iter().filter(|x| w.contains(x)).count() as i32;
    if same == 0 {
        return 0;
    }
    // even one that fits badly is before those that do not
    (same * 2 - (t.len() as i32 - same)).max(1)
}

fn wiki_hits(lang: &str, v: &Value, word: &str) -> Vec<Hit> {
    let mut l: Vec<&Value> = v["query"]["pages"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .collect();
    l.sort_by_key(|p| p["index"].as_i64().unwrap_or(99));
    let box_of = |p: &Value| {
        p["revisions"][0]["slots"]["main"]["*"]
            .as_str()
            .and_then(holder)
    };
    if an_office(word) {
        // "Menteri Kesehatan Indonesia" before the list of them and before their deputy
        l.sort_by_key(|p| {
            let title = p["title"].as_str().unwrap_or("");
            std::cmp::Reverse((near(title, word), box_of(p).is_some()))
        });
    }
    l.iter()
        .map(|p| {
            let title = p["title"].as_str().unwrap_or("");
            let now = box_of(p).map_or(String::new(), |h| h + " ");
            let left = ABOUT.saturating_sub(now.chars().count());
            Hit {
                title: format!("{title} - Wikipedia"),
                when: String::new(),
                url: format!(
                    "https://{lang}.wikipedia.org/wiki/{}",
                    title.split(' ').map(enc).collect::<Vec<_>>().join("_")
                ),
                about: now + &gist(p["extract"].as_str().unwrap_or(""), word, left),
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

/// Is it about who holds an office? Search engines bring lists of all who ever did; an encyclopedia says who it is.
fn an_office(word: &str) -> bool {
    static OFFICE: OnceLock<Regex> = OnceLock::new();
    OFFICE
        .get_or_init(|| {
            Regex::new(r"(?i)\b(?:presiden|wapres|menteri|menko|menkeu|menkes|gubernur|wagub|wali ?kota|bupati|kapolri|panglima|ketua|rektor|ceo|dirut|direktur|president|minister|governor|mayor|chairman)\b").unwrap()
        })
        .is_match(word)
}

/// what the encyclopedia says goes in front, and stands there once
fn in_front(mut first: Vec<Hit>, mut rest: Vec<Hit>) -> Vec<Hit> {
    first.truncate(3);
    rest.retain(|h| !first.iter().any(|f| f.url.eq_ignore_ascii_case(&h.url)));
    first.append(&mut rest);
    first
}

pub fn find(port: u16, word: &str) -> Result<Vec<Hit>, String> {
    let mut l = ask(port, word, false);
    match l.pop() {
        Some((name, Ok(h))) if !h.is_empty() => {
            if !l.is_empty() {
                println!("searched at {name}: {}", why(&l));
            }
            if !name.starts_with("Wikipedia") && an_office(word) {
                return Ok(in_front(wiki("id", word).unwrap_or_default(), h));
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
                        h.about.chars().take(ABOUT).collect::<String>()
                    );
                }
            }
            Err(e) => println!("{name}: {e}"),
        }
    }
    super::shown::trial(port, word);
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
            "3": {"index": 1, "title": "Presiden Indonesia", "extract": "Presiden Republik Indonesia adalah kepala negara.",
                  "revisions": [{"slots": {"main": {"*": "{{Infobox official post\n| post = Presiden\n| incumbent = [[Prabowo Subianto]]\n| incumbentsince = 20 Oktober 2024\n}}"}}}]},
            "9": {"index": 3, "title": "Kosong", "extract": ""}
        }}});
        let l = wiki_hits("id", &v, "presiden indonesia");
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].title, "Presiden Indonesia - Wikipedia");
        assert_eq!(l[0].url, "https://id.wikipedia.org/wiki/Presiden_Indonesia");
        assert_eq!(l[0].about, "Yang menjabat sekarang: Prabowo Subianto, sejak 20 Oktober 2024. Presiden Republik Indonesia adalah kepala negara.");
        assert_eq!(l[1].about, "Istana Merdeka adalah ...");
        assert!(wiki_hits("id", &json!({"batchcomplete": ""}), "x").is_empty());
    }

    #[test]
    fn who_it_is_now_stands_far_behind() {
        // as long as the real beginning, in words of its own
        let filler = "Tugas dan wewenangnya diatur dalam undang-undang dasar serta berbagai peraturan di bawahnya, dan sejarahnya panjang. ";
        let page = format!(
            "Presiden Republik Contoh adalah kepala negara dan kepala pemerintahan.\n{}Pemilihannya langsung.\nJabatan ini pernah dipegang oleh beberapa orang. Petahana jabatan itu adalah Letjen (Purn.) H. Budi Santoso, sejak 20 Oktober 2024. {filler}",
            filler.repeat(12)
        );
        let g = gist(&page, "presiden Contoh sekarang", ABOUT);
        assert!(g.starts_with("Presiden Republik Contoh adalah"), "{g}");
        assert!(g.contains("H. Budi Santoso, sejak 20 Oktober 2024."), "{g}");
        assert!(g.contains(" … ") && g.chars().count() <= ABOUT, "{g}");
        assert_eq!(gist("Pendek saja.", "x", ABOUT), "Pendek saja.");
        assert_eq!(gist("", "x", ABOUT), "");
        // one sentence that is too long by itself
        let long = format!(
            "Kota ini {}besar. Wali kotanya saat ini adalah Rina {}.",
            "sangat ".repeat(200),
            "dan ".repeat(200)
        );
        let g = gist(&long, "wali kota", 300);
        assert!(
            g.contains("Wali kotanya saat ini adalah Rina") && g.chars().count() <= 300,
            "{g}"
        );
    }

    #[test]
    fn the_office_itself_comes_first() {
        let page = |i: i64, title: &str, who: &str| {
            json!({"index": i, "title": title, "extract": "Teks.",
            "revisions": [{"slots": {"main": {"*": if who.is_empty() { String::new() } else { format!("|incumbent=[[{who}]]\n|incumbent_since = 2025") }}}}]})
        };
        let first = |word: &str, l: &[(&str, &str)]| -> Vec<String> {
            let o: serde_json::Map<String, Value> = l
                .iter()
                .enumerate()
                .map(|(i, (t, w))| (format!("{}", 90 - i), page(i as i64 + 1, t, w)))
                .collect();
            wiki_hits("id", &json!({"query": {"pages": o}}), word)
                .into_iter()
                .map(|h| h.title.replace(" - Wikipedia", "") + ": " + &h.about)
                .collect()
        };
        // in the order in which Wikipedia found them
        let l = first(
            "menteri kesehatan Indonesia",
            &[
                ("Daftar Menteri Kesehatan Indonesia", ""),
                ("Daftar Wakil Menteri Kesehatan Indonesia", "Dante"),
                ("Menteri Pertanian Indonesia", "lowong"),
                ("Menteri Kesehatan Indonesia", "Budi"),
            ],
        );
        assert_eq!(
            l[0],
            "Menteri Kesehatan Indonesia: Yang menjabat sekarang: Budi, sejak 2025. Teks."
        );
        let l = first(
            "kapolri sekarang",
            &[
                ("Staf Utama Operasi", ""),
                ("Kepala Kepolisian Negara Republik Indonesia", "Suyudi"),
                ("Listyo Sigit Prabowo", ""),
            ],
        );
        assert!(l[0].starts_with("Kepala Kepolisian Negara"), "{l:?}");
        // what is no office stays as it was found
        let l = first(
            "sejarah Bandung",
            &[("Jawa Barat", ""), ("Kota Bandung", "")],
        );
        assert!(l[0].starts_with("Jawa Barat"), "{l:?}");
    }

    #[test]
    fn the_box_beside_an_article() {
        for (box_, want) in [
            ("|incumbent={{nowrap|'''[[Dedi Mulyadi|Dedi Mulyadi]]'''}}<ref name=\"a\">Sumber | x</ref>\n|incumbentsince=20 Februari 2025<!-- cek -->", Some("Yang menjabat sekarang: Dedi Mulyadi, sejak 20 Februari 2025.")),
            ("| petahana = Rina Santoso<br />(Pelaksana Tugas)\n| lain = 1", Some("Yang menjabat sekarang: Rina Santoso, (Pelaksana Tugas).")),
            ("|incumbent = [[Dante]]<br>{{nobold|sejak 2020}} <br> [[Benny]]\n|incumbent_since = 2025", Some("Yang menjabat sekarang: Dante, sejak 2020, Benny, sejak 2025.")),
            ("| incumbent = \n| post = Ketua", None),
            ("Teks biasa: incumbent = siapa", None),
            ("", None),
        ] {
            assert_eq!(holder(box_).as_deref(), want, "{box_}");
        }
    }

    #[test]
    fn sentences_and_titles() {
        assert_eq!(
            sentences("Ia Ir. H. Joko, S.T. dari Solo. Lahir 1961. \"Ya\" katanya!\nBaris lain"),
            [
                "Ia Ir. H. Joko, S.T. dari Solo.",
                "Lahir 1961.",
                "\"Ya\" katanya!",
                "Baris lain"
            ]
        );
    }

    #[test]
    fn an_encyclopedia_for_offices() {
        for w in [
            "presiden Indonesia sekarang",
            "siapa CEO Gojek",
            "wali kota Bandung",
            "Menteri Kesehatan",
        ] {
            assert!(an_office(w), "{w}");
        }
        for w in ["harga emas", "cuaca Bandung", "resep rendang"] {
            assert!(!an_office(w), "{w}");
        }
        let h = |t: &str, u: &str| Hit {
            title: t.into(),
            url: u.into(),
            ..Hit::default()
        };
        let l = in_front(
            vec![
                h("a", "https://id.wikipedia.org/wiki/A_B"),
                h("b", "b"),
                h("c", "c"),
                h("x", "x"),
            ],
            vec![h("d", "https://id.wikipedia.org/wiki/a_b"), h("e", "e")],
        );
        assert_eq!(
            l.iter().map(|h| h.title.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c", "e"]
        );
        assert_eq!(in_front(vec![], vec![h("e", "e")]).len(), 1);
    }
}
