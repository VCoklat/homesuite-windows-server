//! The model on this PC does the work, and an online one that the person chose helps it: it searches with Google, and it
//! is asked where the small one is stuck. What it explained is kept as a lesson, so that the next time it is known here.
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex_lite::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::llm::{self, Mind};

/// so many lessons are kept, the oldest go first; and so long is one, in letters
const LESSONS: usize = 400;
const LONG: usize = 1600;

/// something that an online model explained
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lesson {
    pub id: String,
    /// what was asked, or the topic
    pub about: String,
    pub text: String,
    /// which model said it, and when (ms)
    pub from: String,
    pub at: i64,
}

/// the words of a text that say what it is about
fn words(t: &str) -> Vec<String> {
    const NOT: &[&str] = &[
        "yang",
        "dan",
        "atau",
        "apa",
        "apakah",
        "adalah",
        "dari",
        "untuk",
        "dengan",
        "pada",
        "ini",
        "itu",
        "bagaimana",
        "gimana",
        "kenapa",
        "mengapa",
        "cara",
        "aku",
        "saya",
        "kamu",
        "bisa",
        "tidak",
        "jelaskan",
        "tolong",
        "berapa",
        "kapan",
        "siapa",
        "mana",
        "secara",
        "dalam",
        "akan",
        "juga",
        "lebih",
        "the",
        "and",
        "what",
        "how",
        "for",
        "sekarang",
        "hari",
        "buat",
        "buatkan",
        "jawab",
        "dong",
        "singkat",
        "contoh",
    ];
    let mut l: Vec<String> = t
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2 && !NOT.contains(w))
        .map(str::to_string)
        .collect();
    l.sort();
    l.dedup();
    l
}

/// the lessons that fit a question, best first: at least half of what it is about has to be in them
pub fn known<'a>(l: &'a [Lesson], asked: &str) -> Vec<&'a Lesson> {
    let want = words(asked);
    if want.is_empty() {
        return vec![];
    }
    let mut found: Vec<(usize, &Lesson)> = l
        .iter()
        .filter_map(|x| {
            let (head, body) = (words(&x.about), words(&x.text));
            let in_head = want.iter().filter(|w| head.contains(w)).count();
            let all = want
                .iter()
                .filter(|w| head.contains(w) || body.contains(w))
                .count();
            (in_head > 0 && all * 2 >= want.len() && (all > 1 || want.len() == 1))
                .then_some((in_head * 2 + all, x))
        })
        .collect();
    found.sort_by_key(|x| (std::cmp::Reverse(x.0), std::cmp::Reverse(x.1.at)));
    found.into_iter().take(2).map(|x| x.1).collect()
}

/// keeps a lesson; one on the same thing is replaced
pub fn keep(l: &mut Vec<Lesson>, about: &str, text: &str, from: &str) -> bool {
    let (about, text) = (about.trim(), text.trim());
    if text.chars().count() < 40 || words(about).is_empty() {
        return false;
    }
    let w = words(about);
    l.retain(|x| words(&x.about) != w);
    l.push(Lesson {
        id: crate::util::random_token(6),
        about: about.chars().take(300).collect(),
        text: super::docs::cut(text, LONG),
        from: from.into(),
        at: crate::email::now_ms(),
    });
    let n = l.len().saturating_sub(LESSONS);
    l.drain(..n);
    true
}

/// one for all, so that a line that is open already is used again
fn agent() -> &'static ureq::Agent {
    static ONE: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    ONE.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(90))
            .try_proxy_from_env(true)
            .build()
    })
}

/// what a service says went wrong
pub fn wrong(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, r) => {
            let t = r.into_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
            let v = if v.is_array() { v[0].clone() } else { v };
            let why = ["/error/message", "/error_description", "/message", "/error"]
                .iter()
                .find_map(|p| v.pointer(p).and_then(|x| x.as_str()))
                .map_or_else(|| t.chars().take(200).collect(), str::to_string);
            format!("{code} {why}")
        }
        e => e.to_string(),
    }
}

/// can this service look something up on the web by itself?
pub fn can_search(url: &str) -> bool {
    google(url).is_some() || url.contains("://openrouter.ai/")
}

/// Google's own way of asking, where its address is given in OpenAI's
fn google(url: &str) -> Option<String> {
    let i = url.find("generativelanguage.googleapis.com")?;
    Some(format!("{}generativelanguage.googleapis.com", &url[..i]))
}

/// an answer out of a search: the text, where it stands (title, address), and what was searched for
type Found = (String, Vec<(String, String)>, Vec<String>);

/// asks an online model to search the web. Blocks.
pub fn search(mind: &Mind, what: &str, today: &str) -> Result<Found, String> {
    let what = super::llm::hushed(what);
    let say = format!(
        "Hari ini {today}. Cari di web dan jawab dalam bahasa Indonesia, padat dan lengkap dengan angka, nama, dan tanggalnya. Sebutkan kalau tidak ketemu; jangan menebak.\n\nYang dicari: {what}"
    );
    if let Some(at) = google(&mind.url) {
        let model = mind.model.trim_start_matches("models/");
        let r = agent()
            .post(&format!("{at}/v1beta/models/{model}:generateContent"))
            .set("x-goog-api-key", &mind.key)
            .set("content-type", "application/json")
            .send_string(
                &json!({"contents": [{"role": "user", "parts": [{"text": say}]}], "tools": [{"google_search": {}}]})
                    .to_string(),
            )
            .map_err(wrong)?;
        let v: Value = serde_json::from_reader(r.into_reader()).map_err(|e| e.to_string())?;
        let (text, mut from, asked) = from_google(&v)?;
        straight(&mut from);
        return Ok((text, from, asked));
    }
    if mind.url.contains("://openrouter.ai/") {
        let r = agent()
            .post(&format!(
                "{}/chat/completions",
                mind.url.trim_end_matches('/')
            ))
            .set("authorization", &format!("Bearer {}", mind.key))
            .set("content-type", "application/json")
            .send_string(
                &json!({"model": mind.model, "messages": [{"role": "user", "content": say}],
                    "tools": [{"type": "openrouter:web_search", "parameters": {"max_results": 6}}]})
                .to_string(),
            )
            .map_err(wrong)?;
        let v: Value = serde_json::from_reader(r.into_reader()).map_err(|e| e.to_string())?;
        return from_openrouter(&v);
    }
    Err("layanan ini tidak bisa mencari di web".into())
}

/// behind what an online model said, for the one here
pub const CARE: &str =
    "\n\n(Sampaikan isi ini utuh kepada pemilik; jangan diringkas atau diubah faktanya.)";

/// asks one after the other until one can; with the name of that one
pub fn first_of<T>(
    l: &[Mind],
    f: impl Fn(&Mind) -> Result<T, String>,
) -> Result<(T, String), String> {
    let mut why = String::from("belum ada model yang diisi");
    for m in l {
        match f(m) {
            Ok(t) => return Ok((t, m.model.clone())),
            Err(e) => {
                println!(
                    "{} could not: {}",
                    m.model,
                    e.chars().take(300).collect::<String>()
                );
                why = e;
            }
        }
    }
    Err(why)
}

/// what a search engine found, as material for an answer
pub fn as_material(l: &[super::search::Hit]) -> String {
    let mut out = String::new();
    for (i, h) in l.iter().take(8).enumerate() {
        let about: String = h.about.chars().take(500).collect();
        out.push_str(&format!(
            "{}. {} {}\n   {}\n   {about}\n",
            i + 1,
            h.title,
            h.when,
            h.url
        ));
    }
    out
}

/// A whole answer for the person, by an online model. `web`: it may search with Google; `must`: without a search it does
/// not count; `material`: what was found here;
/// `guide`: how such work is done. Blocks.
pub fn answer(
    mind: &Mind,
    before: Option<&(String, String)>,
    question: &str,
    today: &str,
    (web, must): (bool, bool),
    material: &str,
    guide: &str,
) -> Result<(String, Vec<(String, String)>), String> {
    let rules = format!("Kamu asisten pribadi yang cerdas dan teliti. Hari ini {today}. Jawab dalam bahasa Indonesia yang jelas dan wajar, kecuali diminta bahasa lain. Langsung ke jawabannya; panjangnya sesuai pertanyaan. Pakai butir atau tabel hanya kalau membantu. Bedakan fakta dari dugaan, dan katakan kalau tidak yakin. Jangan mengarang angka, nama, kutipan, atau tautan; jangan menulis alamat web.");
    let rules = if guide.is_empty() {
        rules
    } else {
        format!("{rules}\n\n{guide}\n(Alat yang disebut di panduan tidak ada di sini; kerjakan maksudnya langsung di jawaban.)")
    };
    let asked = if material.is_empty() {
        question.to_string()
    } else {
        format!("{question}\n\nBAHAN dari mesin pencari. Jawab dari sini, dan katakan kalau jawabannya tidak ada di situ:\n{material}")
    };
    if let Some(at) = google(&mind.url).filter(|_| web) {
        let hushed = |t: &str| super::llm::hushed(t).into_owned();
        let asked = hushed(&asked);
        let mut talk = vec![];
        if let Some((q, a)) = before {
            talk.push(json!({"role": "user", "parts": [{"text": hushed(q)}]}));
            talk.push(json!({"role": "model", "parts": [{"text": hushed(a)}]}));
        }
        talk.push(json!({"role": "user", "parts": [{"text": asked}]}));
        let model = mind.model.trim_start_matches("models/");
        let r = agent()
            .post(&format!("{at}/v1beta/models/{model}:generateContent"))
            .set("x-goog-api-key", &mind.key)
            .set("content-type", "application/json")
            .send_string(
                &json!({"systemInstruction": {"parts": [{"text": rules}]}, "contents": talk, "tools": [{"google_search": {}}]})
                    .to_string(),
            )
            .map_err(wrong)
            .and_then(|r| {
                serde_json::from_reader::<_, Value>(r.into_reader()).map_err(|e| e.to_string())
            });
        match r {
            Ok(v) => match from_google(&v) {
                Ok((text, mut from, _)) => {
                    straight(&mut from);
                    return Ok((text, from));
                }
                // it knew without looking
                Err(e) => {
                    let t = text_from_google(&v);
                    if !must && !t.trim().is_empty() {
                        return Ok((t.trim().into(), vec![]));
                    }
                    if must {
                        return Err(e);
                    }
                }
            },
            // no search with this key or model: without it, where that will do
            Err(e) if must => return Err(e),
            Err(e) => println!(
                "{model} could not search: {}",
                e.chars().take(200).collect::<String>()
            ),
        }
    } else if must {
        if !mind.url.contains("://openrouter.ai/") {
            return Err("layanan ini tidak bisa mencari di web".into());
        }
        let (text, from, _) = search(mind, question, today)?;
        return Ok((text, from));
    }
    let mut talk = vec![json!({"role": "system", "content": rules})];
    if let Some((q, a)) = before {
        talk.push(json!({"role": "user", "content": q}));
        talk.push(json!({"role": "assistant", "content": a}));
    }
    talk.push(json!({"role": "user", "content": asked}));
    let said = llm::ask(
        mind,
        json!({"messages": talk}),
        &AtomicBool::new(false),
        &mut |_| {},
    )?;
    let t = said.text.trim();
    if t.is_empty() {
        return Err("jawabannya kosong".into());
    }
    let from = material
        .lines()
        .collect::<Vec<_>>()
        .chunks(3)
        .filter_map(|c| {
            Some((
                c.first()?.split_once(". ")?.1.trim().to_string(),
                c.get(1)?.trim().to_string(),
            ))
        })
        .filter(|f| f.1.starts_with("http"))
        .take(4)
        .collect();
    Ok((t.into(), from))
}

/// Google names only a way round to the page
fn straight(from: &mut [(String, String)]) {
    std::thread::scope(|s| {
        for f in from {
            s.spawn(move || {
                if let Some(u) = leads_to(&f.1) {
                    f.1 = u;
                }
            });
        }
    });
}

/// how long not to ask for a search again after this; None: a line that broke off says nothing about the next time
pub fn rest_after(e: &str) -> Option<Duration> {
    match e.split(' ').next()?.parse::<u16>().ok()? {
        // too many in a minute, or none left today
        429 => Some(Duration::from_secs(15 * 60)),
        400..=404 => Some(Duration::from_secs(3 * 3600)),
        _ => None,
    }
}

/// why it could not search, for the person
pub fn refused(e: &str) -> String {
    let short: String = e.chars().take(220).collect();
    match e.split(' ').next().and_then(|c| c.parse::<u16>().ok()) {
        Some(429) => format!("Jatah pencarian kunci ini habis, atau paketnya (misalnya gratis) tidak termasuk mencari di Google. Jawaban layanannya: {short}"),
        Some(400..=404) => format!("Kunci atau model ini tidak bisa dipakai mencari di web. Jawaban layanannya: {short}"),
        _ => format!("Layanannya tidak bisa dihubungi atau sedang bermasalah: {short}"),
    }
}

fn text_from_google(v: &Value) -> String {
    v["candidates"][0]["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["thought"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect()
}

fn from_google(v: &Value) -> Result<Found, String> {
    let c = &v["candidates"][0];
    let text = text_from_google(v);
    let g = &c["groundingMetadata"];
    let mut from: Vec<(String, String)> = vec![];
    for w in g["groundingChunks"].as_array().into_iter().flatten() {
        let (Some(u), t) = (
            w["web"]["uri"].as_str(),
            w["web"]["title"].as_str().unwrap_or(""),
        ) else {
            continue;
        };
        if from.len() < 6 && !from.iter().any(|f| f.1 == u) {
            from.push((t.into(), u.into()));
        }
    }
    let asked: Vec<String> = g["webSearchQueries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|q| q.as_str().map(str::to_string))
        .collect();
    // without a search it is only what the model happens to remember
    if text.trim().is_empty() || from.is_empty() && asked.is_empty() {
        return Err("model itu menjawab tanpa mencari".into());
    }
    Ok((text, from, asked))
}

fn from_openrouter(v: &Value) -> Result<Found, String> {
    if let Some(e) = v["error"]["message"].as_str() {
        return Err(e.into());
    }
    let m = &v["choices"][0]["message"];
    let text = m["content"].as_str().unwrap_or("").to_string();
    let mut from: Vec<(String, String)> = vec![];
    for a in m["annotations"].as_array().into_iter().flatten() {
        let c = &a["url_citation"];
        if let Some(u) = c["url"].as_str() {
            if from.len() < 6 && !from.iter().any(|f| f.1 == u) {
                from.push((c["title"].as_str().unwrap_or("").into(), u.into()));
            }
        }
    }
    if text.trim().is_empty() || from.is_empty() {
        return Err("model itu menjawab tanpa mencari".into());
    }
    Ok((text, from, vec![]))
}

/// where one of Google's own addresses leads; the page itself is not opened
fn leads_to(url: &str) -> Option<String> {
    if !url.starts_with("https://vertexaisearch.cloud.google.com/") {
        return None;
    }
    static ONE: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let r = ONE
        .get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(5))
                .redirects(0)
                .try_proxy_from_env(true)
                .build()
        })
        .get(url)
        .call()
        .ok()?;
    r.header("location")
        .filter(|u| u.starts_with("http"))
        .map(str::to_string)
}

/// what was found, as the tools here tell it
pub fn told(name: &str, f: &Found) -> String {
    let mut out = format!("Dicari di web oleh {name}:\n{}\n\nSumber:\n", f.0.trim());
    for (i, (t, u)) in f.1.iter().enumerate() {
        let t = if t.is_empty() { "halaman" } else { t };
        out.push_str(&format!("{}. {}\n   {u}\n", i + 1, t.replace('\n', " ")));
    }
    out
}

/// asks an online model something that is too hard here. Blocks.
pub fn consult(mind: &Mind, question: &str, today: &str) -> Result<String, String> {
    let rules = format!(
        "Jawabanmu dibaca langsung oleh orang yang bertanya. Jawab dalam bahasa Indonesia dengan tepat, jelas, dan lengkap, paling banyak 400 kata, ditambah langkah atau contoh kalau perlu. Katakan apa yang tidak pasti. Hari ini {today}."
    );
    let said = llm::ask(
        mind,
        json!({"messages": [{"role": "system", "content": rules}, {"role": "user", "content": question}]}),
        &AtomicBool::new(false),
        &mut |_| {},
    )?;
    let t = said.text.trim();
    if t.is_empty() {
        return Err("jawabannya kosong".into());
    }
    Ok(t.into())
}

/// notes on a whole topic, one for each part of it. Blocks.
pub fn study(mind: &Mind, topic: &str, today: &str) -> Result<Vec<(String, String)>, String> {
    let said = llm::ask(
        mind,
        json!({"messages": [{"role": "user", "content": format!(
            "Hari ini {today}. Tulis catatan belajar tentang \"{topic}\" untuk model AI kecil, dalam bahasa Indonesia. Bagi menjadi 5 sampai 8 bagian yang paling berguna. Tiap bagian diawali baris \"## \" berisi judul yang menyebut topiknya, lalu isi 60 sampai 180 kata: fakta, langkah, atau contoh yang tepat. Lewati yang tidak kamu yakini. Tanpa pembuka dan penutup.")}]}),
        &AtomicBool::new(false),
        &mut |_| {},
    )?;
    let l = parts(&said.text, topic);
    if l.is_empty() {
        return Err("catatannya kosong".into());
    }
    Ok(l)
}

fn parts(text: &str, topic: &str) -> Vec<(String, String)> {
    let mut l: Vec<(String, String)> = vec![];
    for line in text.lines() {
        if let Some(t) = line.trim_start().strip_prefix("## ") {
            let t = t.replace(['*', '#'], "");
            let t = t.trim();
            // found by the topic too, where the heading does not name it
            let all = t.to_lowercase().contains(&topic.to_lowercase());
            l.push((
                if all {
                    t.into()
                } else {
                    format!("{topic}: {t}")
                },
                String::new(),
            ));
        } else if let Some(p) = l.last_mut() {
            p.1.push_str(line);
            p.1.push('\n');
        }
    }
    l.retain(|p| p.1.trim().chars().count() >= 40);
    l.truncate(10);
    l
}

/// "Aku tidak tahu pasti", "di luar kemampuanku": it is stuck
pub fn stuck(text: &str) -> bool {
    use std::sync::OnceLock;
    static NOT: OnceLock<Regex> = OnceLock::new();
    text.chars().count() < 700
        && NOT
            .get_or_init(|| {
                Regex::new(r"(?i)\b(?:tidak|nggak|gak|kurang|belum)\s+(?:tahu|yakin|paham|mengerti|begitu\s+yakin|punya\s+(?:informasi|pengetahuan|data)|memiliki\s+(?:informasi|pengetahuan|data)|bisa\s+(?:memastikan|menjelaskan|menjawab|menghitung))\b|\bdi luar (?:kemampuan|pengetahuan)").unwrap()
            })
            .is_match(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_to_search_again() {
        assert_eq!(rest_after("429 quota").unwrap().as_secs(), 900);
        assert!(rest_after("403 not allowed").unwrap() > rest_after("429 quota").unwrap());
        for e in [
            "503 busy",
            "model itu menjawab tanpa mencari",
            "timed out",
            "",
        ] {
            assert!(rest_after(e).is_none(), "{e}");
        }
    }

    #[test]
    fn lessons() {
        let mut l = vec![];
        let long = "Titik didih turun karena tekanan udara lebih rendah di tempat tinggi.";
        assert!(keep(
            &mut l,
            "Kenapa air mendidih lebih cepat di gunung?",
            long,
            "X"
        ));
        assert!(!keep(&mut l, "apa itu", "pendek", "X"));
        assert_eq!(known(&l, "jelaskan air mendidih di gunung").len(), 1);
        for t in [
            "jadwal besok",
            "gunung tertinggi di Jepang dan rute pendakian",
            "halo",
            "",
        ] {
            assert!(known(&l, t).is_empty(), "{t}");
        }
        // the same question once more takes the place of the first
        assert!(keep(
            &mut l,
            "kenapa di gunung air lebih cepat mendidih",
            &format!("{long} Baru."),
            "Y"
        ));
        assert_eq!((l.len(), l[0].from.as_str()), (1, "Y"));
        let p = parts(
            "Halo\n## Dasar\nIsi yang cukup panjang untuk disimpan sebagai catatan.\n## Pendek\nx",
            "Rust",
        );
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, "Rust: Dasar");
    }

    #[test]
    fn what_a_search_brings() {
        let v = json!({"candidates": [{"content": {"parts": [{"text": "pikir", "thought": true}, {"text": "Jawabannya 5."}]},
            "groundingMetadata": {"webSearchQueries": ["lima"], "groundingChunks": [{"web": {"uri": "https://a.id/x", "title": "a.id"}}, {"web": {"uri": "https://a.id/x"}}]}}]});
        let f = from_google(&v).unwrap();
        assert_eq!(
            (f.0.as_str(), f.1.len(), f.2.len()),
            ("Jawabannya 5.", 1, 1)
        );
        assert!(told("G", &f).contains("1. a.id\n   https://a.id/x\n"));
        assert!(from_google(
            &json!({"candidates": [{"content": {"parts": [{"text": "dari ingatan"}]}}]})
        )
        .is_err());
        let v = json!({"choices": [{"message": {"content": "Ya.", "annotations": [{"type": "url_citation", "url_citation": {"url": "https://b.id", "title": "B"}}]}}]});
        assert_eq!(from_openrouter(&v).unwrap().1[0].0, "B");
        assert!(
            can_search("https://generativelanguage.googleapis.com/v1beta/openai")
                && !can_search("https://api.groq.com/openai/v1")
        );
        assert_eq!(
            google("https://generativelanguage.googleapis.com/v1beta/openai").unwrap(),
            "https://generativelanguage.googleapis.com"
        );
        assert!(
            stuck("Maaf, aku kurang yakin soal itu.") && !stuck("Ibu kota Jepang adalah Tokyo.")
        );
    }
}
