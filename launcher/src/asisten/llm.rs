//! A language model, spoken to in the way that llama-server on this PC and the services on the internet have in common
//! (OpenAI's chat completions). The answer always comes piece by piece, so it can be shown while it grows, and stopped.
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mind {
    /// up to and without /chat/completions
    pub url: String,
    pub key: String,
    pub model: String,
    /// on this PC: nothing leaves it
    pub local: bool,
    /// it thinks before it answers, where that is worth the time
    pub thinks: bool,
}

/// how much it may think, in tokens: a small model goes round in circles after that
const THOUGHT: u64 = 600;

/// ASISTEN_PIKIR=<tokens>: another measure, to try with (trial.rs)
fn thought() -> u64 {
    static T: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *T.get_or_init(|| {
        let set = std::env::var("ASISTEN_PIKIR").ok();
        set.and_then(|v| v.parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(THOUGHT)
    })
}

impl Mind {
    /// Lets the model here think before it answers `body`, or not. What it thinks comes apart from the answer, which has as
    /// much room as before.
    pub fn may_think(&self, body: &mut Value) {
        if !self.local {
            return;
        }
        body["chat_template_kwargs"] = json!({"enable_thinking": self.thinks});
        if self.thinks {
            body["reasoning_budget_tokens"] = json!(thought());
            body["reasoning_budget_message"] = json!("\nCukup, sekarang jawab.");
            if let Some(n) = body["max_tokens"].as_u64() {
                body["max_tokens"] = json!(n + thought() + 50);
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: Value,
}

/// The turn in which it took tools, as it goes back to it. With what it thought, or it thinks all of that again after
/// every tool.
pub fn took(said: &Said, calls: &[Value]) -> Value {
    let mut m = json!({"role": "assistant", "content": said.text, "tool_calls": calls});
    if !said.thought.is_empty() && std::env::var("ASISTEN_LUPA_PIKIR").is_err() {
        m["reasoning_content"] = json!(said.thought);
    }
    m
}

#[derive(Clone, Debug, Default)]
pub struct Said {
    pub text: String,
    /// what the AI on the PC thought before it took a tool: it gets that back with what the tool brought
    pub thought: String,
    pub calls: Vec<Call>,
    /// the room ran out before it had finished
    pub cut: bool,
    /// it began to say the same again and again: stopped there, and the repeats taken off
    pub looped: bool,
    pub tokens: u64,
    /// tokens a second: written, and read
    pub speed: f64,
    pub reading: f64,
    /// how much of the talk was read for this answer, and how much was still known from the one before (tokens)
    pub fresh: u64,
    pub known: u64,
}

pub enum Bit<'a> {
    /// how much of the question it has read, in percent
    Reading(u8),
    Text(&'a str),
    /// it thinks (some services tell)
    Thinking,
}

/// stands for the form in a body; its fields must stay in their order, which a Value does not keep
const FORM: &str = "@form@";

/// `body` without model and stream. Blocks; `stop` ends it early.
pub fn ask(
    mind: &Mind,
    body: Value,
    stop: &AtomicBool,
    on: &mut dyn FnMut(Bit),
) -> Result<Said, String> {
    ask_in_form(mind, body, "", stop, on)
}

/// What opens a door does not leave the house: codes to sign in, passwords and keys in what goes to an AI elsewhere.
fn hush(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let std::borrow::Cow::Owned(t) = hushed(s) {
                *s = t;
            }
        }
        Value::Array(l) => l.iter_mut().for_each(hush),
        // a part of a message: {"type": "text", "text": ...}; pictures stay as they are
        Value::Object(m) => {
            if let Some(t) = m.get_mut("text") {
                hush(t);
            }
        }
        _ => {}
    }
}

/// the same in a whole message: what is said, what was thought, and what a tool was asked
fn hush_all(m: &mut Value) {
    hush(&mut m["content"]);
    for k in ["reasoning_content", "reasoning"] {
        if let Some(v) = m.get_mut(k) {
            hush(v);
        }
    }
    for c in m
        .get_mut("tool_calls")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(a) = c["function"].get_mut("arguments").filter(|a| a.is_string()) {
            // (JSON in a string: each value by itself, so that it stays readable)
            let mut v: Value =
                serde_json::from_str(a.as_str().unwrap_or("")).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                let before = o.clone();
                o.values_mut().filter(|v| v.is_string()).for_each(hush);
                if *o != before {
                    *a = json!(v.to_string());
                }
            }
        }
    }
}

pub fn hushed(s: &str) -> std::borrow::Cow<'_, str> {
    use regex_lite::Regex;
    static ALL: OnceLock<Vec<(Regex, &str)>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let re = |r: &str| Regex::new(r).expect("a pattern");
        const CODE: &str = r"(?:otp|kode (?:verifikasi|rahasia|keamanan|masuk|login|otp|akses)|(?:verification|security|login|access) code|passcode|pin (?:atm|anda|kamu|saya|bank))";
        vec![
            (re(r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)"), "[kunci disembunyikan]"),
            (re(r"\b(?:sk-[A-Za-z0-9_-]{16,}|AIza[A-Za-z0-9_-]{30,}|gh[opsu]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}|AKIA[A-Z0-9]{16}|xox[abprs]-[A-Za-z0-9-]{10,}|hf_[A-Za-z0-9]{30,}|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,})"), "[kunci disembunyikan]"),
            (re(r"(?i)\b(bearer\s+)[A-Za-z0-9._~+/=-]{16,}"), "${1}[kunci disembunyikan]"),
            // "Kode OTP Anda 482913", "482 913 adalah kode verifikasi"
            (re(&format!(r"(?i)\b({CODE}\b[^\d\n]{{0,40}})\d(?:[ -]?\d){{3,7}}\b")), "${1}[kode disembunyikan]"),
            (re(&format!(r"(?i)\b\d(?:[ -]?\d){{3,7}}\b([^\d\n]{{0,30}}\b{CODE}\b)")), "[kode disembunyikan]${1}"),
            (re(r"(?i)\b((?:password|passwd|pwd|kata sandi|sandi|api[ _-]?key|secret|token)(?:nya)?(?: \w{1,12})?\s*(?:[:=]|\badalah\b)\s*)[^\s,;]{4,}"), "${1}[disembunyikan]"),
        ]
    });
    let mut out = std::borrow::Cow::Borrowed(s);
    for (r, to) in all {
        if r.is_match(&out) {
            out = std::borrow::Cow::Owned(r.replace_all(&out, *to).into_owned());
        }
    }
    out
}

/// closed by the other side before it answered
fn was_closed(t: &ureq::Transport) -> bool {
    use std::io::ErrorKind::*;
    let mut e: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(t);
    while let Some(x) = e {
        if let Some(io) = x.downcast_ref::<std::io::Error>() {
            return matches!(
                io.kind(),
                ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof
            );
        }
        e = x.source();
    }
    false
}

fn ask_in_form(
    mind: &Mind,
    mut body: Value,
    form: &str,
    stop: &AtomicBool,
    on: &mut dyn FnMut(Bit),
) -> Result<Said, String> {
    body["model"] = json!(mind.model);
    body["stream"] = json!(true);
    if !mind.local {
        if let Some(l) = body["messages"].as_array_mut() {
            l.iter_mut().for_each(hush_all);
        }
    }
    if mind.local {
        body["cache_prompt"] = json!(true);
        body["return_progress"] = json!(true);
    } else {
        body["stream_options"] = json!({"include_usage": true});
    }
    let make = |wait| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(wait))
            .try_proxy_from_env(!mind.local)
            .build()
    };
    // one for all questions to a service: the next one goes over the line that is open already
    static ONLINE: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = if mind.local {
        // a model on a processor alone reads a long text for minutes before it says a word
        make(900)
    } else {
        ONLINE.get_or_init(|| make(120)).clone()
    };
    let send = |words: &str| {
        let mut r = agent
            .post(&format!(
                "{}/chat/completions",
                mind.url.trim_end_matches('/')
            ))
            .set("content-type", "application/json")
            .set("accept", "text/event-stream");
        if !mind.key.is_empty() {
            r = r.set("authorization", &format!("Bearer {}", mind.key));
        }
        r.send_string(words)
    };
    let start = Instant::now();
    let words =
        body.to_string()
            .replacen(&format!("\"{FORM}\""), form, usize::from(!form.is_empty()));
    let sent = match send(&words) {
        // the service had closed that open line meanwhile: nothing was read there yet, so once more on a new one
        Err(ureq::Error::Transport(t))
            if !mind.local && start.elapsed() < Duration::from_secs(3) && was_closed(&t) =>
        {
            send(&words)
        }
        r => r,
    };
    let r = match sent {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let said = r.into_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&said).unwrap_or(Value::Null);
            // Google wraps it in a list
            let v = if v.is_array() { v[0].clone() } else { v };
            let why = v["error"]["message"]
                .as_str()
                .or(v["error"].as_str())
                .or(v["message"].as_str())
                .map(str::to_string)
                .unwrap_or_else(|| said.chars().take(200).collect());
            return Err(format!("{code} {why}"));
        }
        Err(e) => return Err(e.to_string()),
    };
    let mut said = Said::default();
    let mut calls: Vec<(String, String, String)> = vec![];
    let mut first: Option<Instant> = None;
    let mut bits = 0u64;
    // (a test of the speed has it write on, whatever it is)
    let watch = form.is_empty() && body["ignore_eos"] != true;
    let mut looked = 0;
    let keep = mind.local;
    let mut read = |line: &str, said: &mut Said| -> Result<bool, String> {
        let Some(d) = line.strip_prefix("data:") else {
            return Ok(true);
        };
        let d = d.trim();
        if d == "[DONE]" {
            return Ok(false);
        }
        let v: Value = serde_json::from_str(d).map_err(|e| format!("{e}: {d:.80}"))?;
        if let Some(e) = v.get("error") {
            return Err(e["message"].as_str().unwrap_or("unknown").to_string());
        }
        let p = &v["prompt_progress"];
        if let (Some(all), Some(done)) = (p["total"].as_u64(), p["processed"].as_u64()) {
            // what it still knows from before is no work
            let had = p["cache"].as_u64().unwrap_or(0).min(done);
            let part = (done - had) * 100 / all.saturating_sub(had).max(1);
            on(Bit::Reading(part.min(100) as u8));
        }
        let c = &v["choices"][0];
        let delta = &c["delta"];
        if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            first.get_or_insert_with(Instant::now);
            bits += 1;
            let was = without_thought(&said.text).map(str::len);
            said.text.push_str(t);
            // some services (Gemma at Google) write what they think in front of the answer
            match without_thought(&said.text) {
                None => on(Bit::Thinking),
                Some(all) => on(Bit::Text(&all[was.unwrap_or(0).min(all.len())..])),
            }
            if watch && said.text.len() >= looked + 60 {
                looked = said.text.len();
                if let Some(n) = goes_round(&said.text) {
                    said.text.truncate(n);
                    said.looped = true;
                    return Ok(false);
                }
            }
        } else if delta["reasoning_content"].is_string() || delta["reasoning"].is_string() {
            first.get_or_insert_with(Instant::now);
            bits += 1;
            if let Some(t) = delta["reasoning_content"].as_str().filter(|_| keep) {
                said.thought.push_str(t);
            }
            on(Bit::Thinking);
        }
        for t in delta["tool_calls"].as_array().into_iter().flatten() {
            first.get_or_insert_with(Instant::now);
            bits += 1;
            let i = t["index"].as_u64().unwrap_or(calls.len() as u64) as usize;
            while calls.len() <= i.min(15) {
                calls.push(Default::default());
            }
            let c = &mut calls[i.min(15)];
            if let Some(id) = t["id"].as_str().filter(|s| !s.is_empty()) {
                c.0 = id.into();
            }
            if let Some(n) = t["function"]["name"].as_str() {
                c.1.push_str(n);
            }
            match &t["function"]["arguments"] {
                Value::String(a) => c.2.push_str(a),
                Value::Null => {}
                a => c.2.push_str(&a.to_string()),
            }
        }
        if c["finish_reason"] == "length" {
            said.cut = true;
        }
        if let Some(n) = v["usage"]["completion_tokens"].as_u64() {
            said.tokens = n;
        }
        let t = &v["timings"];
        if let Some(s) = t["predicted_per_second"].as_f64() {
            said.speed = s;
            // a few words after a long talk that it still knows tell nothing about its speed
            said.fresh = t["prompt_n"].as_u64().unwrap_or(0);
            said.known = t["cache_n"].as_u64().unwrap_or(0);
            let much = t["prompt_n"].as_u64().map_or(true, |n| n >= 300);
            said.reading = t["prompt_per_second"]
                .as_f64()
                .filter(|_| much)
                .unwrap_or(0.0);
            said.tokens = t["predicted_n"].as_u64().unwrap_or(said.tokens);
        }
        Ok(true)
    };
    let mut from = BufReader::new(r.into_reader());
    let mut line = String::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        line.clear();
        match from.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if !read(line.trim_end(), &mut said)? {
                    break;
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    // read to its end, the line can be used again; whoever waits for the answer does not wait for that
    if !mind.local && !said.looped {
        std::thread::spawn(move || {
            let _ = std::io::copy(
                &mut std::io::Read::take(from, 1 << 16),
                &mut std::io::sink(),
            );
        });
    }
    if let Some(n) = without_thought(&said.text).map(str::len) {
        said.text.drain(..said.text.len() - n);
    } else {
        // it thought until there was no room left
        said.text.clear();
        said.cut = true;
    }
    if said.tokens == 0 {
        said.tokens = bits;
    }
    if said.speed == 0.0 {
        let writing = first.unwrap_or(start).elapsed().as_secs_f64().max(0.001);
        said.speed = said.tokens as f64 / writing;
    }
    said.calls = calls
        .into_iter()
        .filter(|c| !c.1.is_empty())
        .enumerate()
        .map(|(i, (id, name, args))| Call {
            id: if id.is_empty() {
                format!("call_{i}")
            } else {
                id
            },
            name,
            args: serde_json::from_str(&args).unwrap_or(json!({})),
        })
        .collect();
    Ok(said)
}

/// what stands behind "<thought> ... </thought>" at the beginning; None while it still thinks
fn without_thought(t: &str) -> Option<&str> {
    let s = t.trim_start();
    for (a, b) in [("<thought>", "</thought>"), ("<think>", "</think>")] {
        if let Some(x) = s.strip_prefix(a) {
            return x.split_once(b).map(|x| x.1.trim_start());
        }
        // the mark itself comes in pieces
        if !s.is_empty() && a.starts_with(s) {
            return None;
        }
    }
    Some(t)
}

/// A small model can get stuck and say the same for ever: "ya ya ya …", one sentence, one paragraph, or a list in which
/// only the numbers change. Then: how much of the text is worth keeping. What is alike on purpose, such as the squares of
/// a board in HTML or the empty rows of a table, stays.
fn goes_round(text: &str) -> Option<usize> {
    const LONGEST: usize = 700;
    // code repeats itself
    if text.matches("```").count() % 2 == 1 {
        return None;
    }
    let t = text.trim_end();
    let b = t.as_bytes();
    let whole = |mut n: usize| {
        while !t.is_char_boundary(n) {
            n -= 1;
        }
        n
    };
    for long in 2..=LONGEST.min(b.len() / 4) {
        let unit = &b[b.len() - long..];
        let times = if long >= 80 {
            4
        } else {
            240usize.div_ceil(long).max(6)
        };
        if long * times > b.len() || !b[b.len() - long * 2..].starts_with(unit) {
            continue;
        }
        let letters = unit
            .iter()
            .filter(|c| c.is_ascii_alphabetic() || **c >= 0x80)
            .count();
        if letters < 2 || letters * 10 < long * 4 {
            continue;
        }
        let n = b.rchunks_exact(long).take_while(|c| *c == unit).count();
        if n >= times {
            return Some(whole(b.len() - long * (n - 1)));
        }
    }
    // "1. Periksa jadwalnya", "2. Periksa jadwalnya", and so on
    let bare = |l: &str| {
        let l = l.trim_start_matches(|c: char| c.is_ascii_digit() || ".)-* ".contains(c));
        l.trim_end().to_string()
    };
    let mut at = b.len();
    let (mut said, mut n, mut keep) = (String::new(), 0, 0);
    // the last line may still grow
    for (i, l) in t.rsplit('\n').take(40).enumerate() {
        let from = at - l.len();
        if i > 0 {
            let l = bare(l);
            if n == 0 {
                if l.chars().filter(|c| c.is_alphabetic()).count() < 12 {
                    return None;
                }
                said = l;
            } else if l != said {
                break;
            }
            n += 1;
            keep = from + t[from..].find('\n').unwrap_or(0);
        }
        at = from.saturating_sub(1);
    }
    (n >= 8).then_some(keep)
}

/// an answer in a given form (a JSON schema). The server here holds the model to it; elsewhere it is asked for, and
/// looked for.
pub fn fill(
    mind: &Mind,
    messages: Value,
    name: &str,
    form: &str,
    most: u32,
    stop: &AtomicBool,
) -> Result<(Value, Said), String> {
    let mut body = json!({
        "messages": messages,
        "temperature": 0.1,
        "max_tokens": most,
        "response_format": {"type": "json_schema", "json_schema": {"name": name, "strict": true, "schema": FORM}},
    });
    mind.may_think(&mut body);
    let said = ask_in_form(mind, body, form, stop, &mut |_| {})?;
    let v = object_in(&said.text).ok_or_else(|| {
        if said.cut {
            "its answer was cut off".to_string()
        } else {
            format!("no JSON in {:.120}", said.text)
        }
    })?;
    Ok((v, said))
}

/// the first JSON object in a text that may have more around it
pub fn object_in(s: &str) -> Option<Value> {
    let mut from = 0;
    while let Some(i) = s[from..].find('{') {
        let mut d = serde_json::Deserializer::from_str(&s[from + i..]).into_iter::<Value>();
        if let Some(Ok(v)) = d.next() {
            return Some(v);
        }
        from += i + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_that_opens_a_door() {
        for (s, gone) in [
            ("Kode OTP Anda 482913, berlaku 5 menit", "482913"),
            ("482 913 adalah kode verifikasi WhatsApp Anda", "913"),
            ("Your verification code is: 48-29-13.", "29"),
            ("password wifi: Rahasia99!", "Rahasia99"),
            ("kata sandinya adalah kucing123", "kucing123"),
            (
                "Authorization: Bearer abcdefghijklmnop1234",
                "abcdefghijklmnop",
            ),
            ("pakai sk-abcdefghijklmnopqrstuv ya", "abcdefgh"),
        ] {
            let t = hushed(s);
            assert!(!t.contains(gone) && t.contains("disembunyikan"), "{t}");
        }
        for s in [
            "Rapat jam 10.30 tanggal 28-12-2026 di ruang 402",
            "harga SSD 1TB Rp899.000, nomor saya 081234567890",
            "otp itu apa sih",
            "bagaimana membuat kata sandi yang kuat?",
            "kode booking 7XK2PQ, kursi 1204",
        ] {
            assert_eq!(hushed(s), s);
        }
        let mut v = json!([{"type": "text", "text": "OTP 1234"}, {"type": "image_url", "image_url": {"url": "data:x"}}]);
        hush(&mut v);
        assert_eq!(v[0]["text"], "OTP [kode disembunyikan]");
        assert_eq!(v[1]["image_url"]["url"], "data:x");
        let args = |a: &str| json!({"role": "assistant", "content": null, "tool_calls": [{"id": "a", "function": {"name": "kirim", "arguments": a}}]});
        let mut m = args(r#"{"teks":"Kode OTP 482913","ke":"Ani","kali":2}"#);
        hush_all(&mut m);
        let a: Value = serde_json::from_str(
            m["tool_calls"][0]["function"]["arguments"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            a,
            json!({"teks": "Kode OTP [kode disembunyikan]", "ke": "Ani", "kali": 2})
        );
        // nothing secret in it: to the letter as it was
        let mut m = args(r#"{ "apa": "cuaca" }"#);
        let was = m.clone();
        hush_all(&mut m);
        assert_eq!(m, was);
    }

    #[test]
    fn stuck_or_not() {
        let one = "Untuk menjawab ini, saya perlu memeriksa kembali dokumen yang Anda kirimkan kemarin sore. ";
        let grows = |t: &str| {
            (1..=t.len())
                .filter(|n| t.is_char_boundary(*n))
                .step_by(7)
                .find_map(|n| goes_round(&t[..n]).map(|k| t[..k].to_string()))
        };
        for (t, most) in [
            (format!("Baik. {}", one.repeat(20)), 120),
            (format!("Jadi {}", "ya ".repeat(400)), 20),
            (
                format!("Hasil:\n{}", "- Periksa kembali jadwalnya\n".repeat(60)),
                60,
            ),
            (
                format!(
                    "Baik. {}",
                    format!("{one}Tunggu, saya lihat catatannya lebih dulu. ").repeat(15)
                ),
                280,
            ),
            (
                (1..60)
                    .map(|i| format!("{i}. Periksa kembali jadwal Anda sebelum berangkat.\n"))
                    .collect(),
                60,
            ),
            (format!("Kadar é — {}", "naïvé γ ".repeat(100)), 40),
        ] {
            let k = grows(&t).unwrap_or_else(|| panic!("goes on: {t:.80}"));
            assert!(k.len() <= most && k.len() > 4, "{} {k}", k.len());
        }
        let row = |d: usize| {
            format!("| {d} Januari 2027 | Praktikum kultur sel di laboratorium | Gedung IMERI lantai 6 |\n")
        };
        for t in [
            format!(
                "```html\n{}```\nSelesai.",
                "<div class=\"kotak\"><span class=\"isi\"></span></div>\n".repeat(64)
            ),
            format!(
                "| Nama | Tanda tangan |\n|---|---|\n{}",
                "| .................... | .................... |\n".repeat(30)
            ),
            (1..31).map(row).collect(),
            ["Beras", "Gula", "Kopi", "Teh", "Telur", "Minyak"]
                .repeat(10)
                .iter()
                .enumerate()
                .map(|(i, w)| format!("{i}. {w}\n"))
                .collect(),
            format!(
                "{}Selesai.",
                "Mari bekerja bersama membangun negeri dengan sepenuh hati kita semua.\n".repeat(3)
            ),
            "-".repeat(500),
            "Wkwkwkwkwkwkwkwkwk lucu banget hahahahahahaha".into(),
        ] {
            assert_eq!(grows(&t), None, "{t:.60}");
        }
    }
    use std::io::{Read, Write};

    /// a server that says this once
    fn says(events: &'static [&'static str]) -> (Mind, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut b = vec![0u8; 65536];
            let mut got = String::new();
            loop {
                let n = c.read(&mut b).unwrap();
                got.push_str(&String::from_utf8_lossy(&b[..n]));
                if n == 0 || got.contains("\r\n\r\n") && got.trim_end().ends_with('}') {
                    break;
                }
            }
            let _ = c.write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
            );
            for e in events {
                let _ = c.write_all(format!("data: {e}\n\n").as_bytes());
            }
            got
        });
        (
            Mind {
                url,
                key: "k".into(),
                model: "m".into(),
                local: true,
                thinks: false,
            },
            t,
        )
    }

    #[test]
    fn words_and_calls_come_in_pieces() {
        let (m, t) = says(&[
            r#"{"choices":[{"delta":{"role":"assistant","content":null}}]}"#,
            r#"{"choices":[{"delta":{"content":"Se"}}]}"#,
            r#"{"choices":[{"delta":{"content":"lamat"}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a1","function":{"name":"cari","arguments":"{\"kata\":"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"nasi\"}"}}]},"finish_reason":"tool_calls"}]}"#,
            r#"{"choices":[],"timings":{"predicted_n":12,"predicted_per_second":21.5,"prompt_per_second":300.0}}"#,
            "[DONE]",
        ]);
        let mut seen = String::new();
        let s = ask(
            &m,
            json!({"messages": []}),
            &AtomicBool::new(false),
            &mut |b| {
                if let Bit::Text(t) = b {
                    seen.push_str(t)
                }
            },
        )
        .unwrap();
        assert_eq!((s.text.as_str(), seen.as_str()), ("Selamat", "Selamat"));
        assert_eq!(
            s.calls,
            [Call {
                id: "a1".into(),
                name: "cari".into(),
                args: json!({"kata": "nasi"})
            }]
        );
        assert_eq!((s.tokens, s.speed), (12, 21.5));
        let asked = t.join().unwrap();
        assert!(
            asked.contains("Bearer k") && asked.contains("\"stream\":true"),
            "{asked}"
        );
    }

    #[test]
    fn an_object_among_words() {
        assert_eq!(
            object_in("Ini:\n```json\n{\"a\": [1, 2]}\n```"),
            Some(json!({"a": [1, 2]}))
        );
        assert_eq!(object_in("{ rusak {\"b\":1} "), Some(json!({"b": 1})));
        assert_eq!(object_in("tidak ada"), None);
    }
}
