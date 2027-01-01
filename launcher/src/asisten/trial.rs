//! HomeSuite-Server --asisten-uji <address of a model> <cases.json>: how well does it read chats? With the very words
//! and checks that are used every day, so that a model is chosen for what it does here.
use std::sync::atomic::AtomicBool;

use serde_json::{json, Value};

use super::dates::At;
use super::lists::{Item, Kind};
use super::llm::{self, Mind};
use super::read::{self, Batch, Line, What};
use super::talk;
use crate::util::local_offset;

fn ms(s: &str) -> i64 {
    At::read(s)
        .map(|a| (a.total() - local_offset()) * 60_000)
        .unwrap_or(0)
}

fn lines(v: &Value, day: &str) -> Vec<Line> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            let at = l[0].as_str().unwrap_or("");
            Line {
                at: ms(&if at.len() > 5 {
                    at.to_string()
                } else {
                    format!("{day} {at}")
                }),
                who: l[1].as_str().unwrap_or("").into(),
                text: l[2].as_str().unwrap_or("").into(),
                me: l[2].as_str().unwrap_or("").contains("@Dedy"),
                ..Line::default()
            }
        })
        .collect()
}

fn known(v: &Value) -> Vec<Item> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|k| Item {
            id: k["id"].as_str().unwrap_or("").into(),
            kind: Kind::read(k["jenis"].as_str().unwrap_or("")).unwrap_or_default(),
            title: k["judul"].as_str().unwrap_or("").into(),
            date: k["tanggal"].as_str().unwrap_or("").into(),
            time: k["jam"].as_str().unwrap_or("").into(),
            due: k["batas"].as_str().unwrap_or("").into(),
            place: k["lokasi"].as_str().unwrap_or("").into(),
            ..Item::default()
        })
        .collect()
}

/// ASISTEN_PIKIR=0: without thinking, for the models that do
fn thinks() -> bool {
    !std::env::var("ASISTEN_PIKIR").is_ok_and(|v| v == "0")
}

/// a chat to measure with
pub fn sample() -> Batch {
    batch(
        &serde_json::json!({"chat": "Pak Andi", "sekarang": "2026-12-25 09:10", "baru": [["09:01", "Pak Andi", "besok jam 10 rapat ya"]]}),
    )
}

pub fn batch(c: &Value) -> Batch {
    let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
    let now = s("sekarang");
    let day = now.get(..10).unwrap_or("").to_string();
    Batch {
        owner: "Dedy".into(),
        chat: s("chat"),
        kind: s("jenis_chat"),
        client: s("klien"),
        group: c["grup"].as_bool().unwrap_or(false),
        order: c["perintah"].as_bool().unwrap_or(false),
        now: ms(&now),
        known: known(&c["sudah"]),
        before: lines(&c["sebelumnya"], &day),
        new: lines(&c["baru"], &day),
    }
}

/// what is wrong with it, compared with what a person would have noted
fn judge(want: &Value, got: &[read::Found], known: &[Item]) -> Vec<String> {
    let mut wrong = vec![];
    let mut left: Vec<&read::Found> = got.iter().collect();
    for w in want.as_array().into_iter().flatten() {
        let s = |k: &str| w[k].as_str().unwrap_or("");
        let has = |f: &read::Found| {
            let i = &f.item;
            let all = format!("{} {} {} {}", i.title, i.place, i.note, i.who).to_lowercase();
            (s("id").is_empty() || s("id") == f.id)
                && w["kata"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .all(|k| k.as_str().unwrap_or("").split('|').any(|k| all.contains(k)))
                && s("jenis")
                    .split('|')
                    .any(|k| k.is_empty() || k == i.kind.word())
        };
        let Some(n) = left.iter().position(|f| has(f)) else {
            wrong.push(format!("tidak dicatat: {w}"));
            continue;
        };
        let f = left.remove(n);
        // what is not said stays as it was
        let old = known.iter().find(|k| k.id == f.id);
        let mut f = f.clone();
        if let Some(o) = old {
            for (new, was) in [
                (&mut f.item.date, &o.date),
                (&mut f.item.time, &o.time),
                (&mut f.item.due, &o.due),
            ] {
                if new.is_empty() {
                    *new = was.clone();
                }
            }
        }
        let what = match f.what {
            What::New => "baru",
            What::Change => "ubah",
            What::Cancel => "batal",
        };
        let want_what = if s("aksi").is_empty() {
            "baru"
        } else {
            s("aksi")
        };
        if want_what != what {
            wrong.push(format!("aksi {what}, seharusnya {want_what}"));
        }
        for (k, is) in [
            ("tanggal", &f.item.date),
            ("jam", &f.item.time),
            ("batas", &f.item.due),
            ("sampai_tanggal", &f.item.until_date),
        ] {
            if w.get(k).is_some() && s(k) != is && what != "batal" {
                wrong.push(format!("{k} \"{is}\", seharusnya \"{}\"", s(k)));
            }
        }
    }
    for f in left {
        wrong.push(format!("tidak perlu: {}", f.item.line()));
    }
    wrong
}

/// the days and times of a note, as the tools set them right
fn by_the_words(args: &Value, asked: &str, today: i64) -> Value {
    let mut a = args.clone();
    let of = |k: &str| args[k].as_str().unwrap_or("").to_string();
    if of("tanggal").is_empty() && of("batas").is_empty() && of("jam").is_empty() {
        return a;
    }
    let mut i = Item {
        kind: Kind::read(&of("jenis")).unwrap_or_default(),
        date: of("tanggal"),
        time: of("jam"),
        due: of("batas"),
        ..Item::default()
    };
    read::by_the_words(&mut i, asked, today);
    for (k, v) in [("tanggal", &i.date), ("jam", &i.time), ("batas", &i.due)] {
        if !v.is_empty() {
            a[k] = json!(v);
        }
    }
    a
}

/// Questions to the assistant: does it reach for the right tool, and what does it make of what that brings? In the
/// words and by the rules of every day (talk.rs), only the tools answer from the file.
fn questions(mind: &Mind, file: &str) -> i32 {
    let Some(v) = std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        eprintln!("{file} cannot be read");
        return 2;
    };
    let tools: Vec<Value> = serde_json::from_str(super::tools::TOOLS).unwrap_or_default();
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let now = At::read(&text("sekarang")).unwrap_or(At::now());
    let rules = talk::rules_of(
        &text("nama"),
        now.day,
        Some((text("ingatan"), text("dekat"))),
        false,
    );
    let front = format!("[{} {}] ", super::dates::short(now.day), now.clock());
    let is = |re: &Value, t: &str| {
        re.as_str()
            .map(|r| regex_lite::Regex::new(r).unwrap().is_match(t))
    };
    let stop = AtomicBool::new(false);
    let (mut right, mut all) = (0, 0);
    for q in v["tanya"].as_array().into_iter().flatten() {
        let ask = q["q"].as_str().unwrap_or("");
        let t = std::time::Instant::now();
        let mut first = ask.to_string();
        first.push_str(talk::hint(ask, |_| true).unwrap_or(""));
        let mut msgs = vec![
            json!({"role": "system", "content": rules}),
            json!({"role": "user", "content": format!("{front}{first}")}),
        ];
        let mut calls: Vec<String> = vec![];
        let (mut out, mut speed, mut told, mut did) = (String::new(), 0.0, 0, false);
        let mut must = false;
        let (mut done, mut nudged) = (String::new(), false);
        let mut used: Vec<String> = vec![];
        let mut read = talk::Read::new(&format!("{rules}\n{ask}"));
        if let Some(
            o @ (super::orders::Order::Done(_)
            | super::orders::Order::Cancel(_)
            | super::orders::Order::Move(..)),
        ) = super::orders::read(ask, now)
        {
            println!("\n(every day this is done without the model: {o:?})");
        }
        for round in 0..12 {
            let mut b =
                json!({"messages": msgs, "temperature": 0.4, "top_p": 0.9, "max_tokens": 900});
            mind.may_think(&mut b);
            if round < 11 {
                b["tools"] = json!(tools);
                if std::mem::take(&mut must) {
                    b["tool_choice"] = json!("required");
                } else if let Some(c) = talk::at_once(&mind.model, ask, round, |_| true) {
                    b["tool_choice"] = c;
                }
            }
            let mut s = match llm::ask(mind, b, &stop, &mut |_| {}) {
                Ok(s) => s,
                Err(e) => {
                    out = format!("GAGAL: {e}");
                    break;
                }
            };
            speed = s.speed;
            talk::settle(&mut s, &tools);
            if s.calls.is_empty() {
                let missing = talk::needs_tool(ask);
                let most = if used.iter().any(|u| u == "browser") {
                    4
                } else {
                    2
                };
                if let Some(n) =
                    talk::nudge(ask, missing, &s.text, &used, did, &read).filter(|_| told < most)
                {
                    told += 1;
                    must = n == talk::ONLY_SAID;
                    calls.push(format!("(disuruh mengecek: {})", s.text.replace('\n', " ")));
                    msgs.push(json!({"role": "assistant", "content": s.text}));
                    msgs.push(json!({"role": "user", "content": n}));
                    must |= missing.is_some() || talk::wants_doing(ask);
                    continue;
                }
                if s.text.trim().is_empty() && done.is_empty() && round > 0 && !nudged {
                    nudged = true;
                    calls.push("(disuruh menjawab)".into());
                    msgs.push(json!({"role": "user", "content": talk::SAY_IT}));
                    continue;
                }
                out = s.text;
                if !done.is_empty() && out.trim().chars().count() < 25 {
                    out = talk::plainly(&done);
                }
                break;
            }
            let l: Vec<Value> = s
                .calls
                .iter()
                .map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.args.to_string()}}))
                .collect();
            msgs.push(llm::took(&s, &l));
            for c in &s.calls {
                used.push(c.name.clone());
                // a tool that is used more than once brings one thing after the other
                let nth = calls.iter().filter(|x| x.starts_with(&c.name)).count();
                calls.push(format!("{}{}", c.name, by_the_words(&c.args, ask, now.day)));
                did |= !talk::LOOKS.contains(&c.name.as_str());
                let got = match &q["hasil"][&c.name] {
                    Value::String(t) => t.clone(),
                    Value::Array(l) => l
                        .get(nth)
                        .or(l.last())
                        .and_then(|t| t.as_str())
                        .unwrap_or("")
                        .into(),
                    _ if c.name == "hitung" => {
                        super::tools::count(c.args["rumus"].as_str().unwrap_or(""))
                            .map_or_else(|e| format!("Gagal: {e}"), super::tools::number)
                    }
                    _ if talk::LOOKS.contains(&c.name.as_str()) => "Tidak ada yang cocok.".into(),
                    // as the tool says it
                    _ if c.name == "catat" => format!(
                        "Dicatat: {}, {}",
                        c.args["judul"].as_str().unwrap_or("?"),
                        c.args["tanggal"].as_str().unwrap_or("")
                    ),
                    _ => "Berhasil.".into(),
                };
                if c.name != "browser" && !talk::LOOKS.contains(&c.name.as_str()) {
                    done = got.clone();
                }
                read.add(&c.name, &got);
                msgs.push(
                    json!({"role": "tool", "tool_call_id": c.id, "name": c.name, "content": got}),
                );
            }
        }
        // (what it was told in between is shown, but it is no tool that it took)
        let took: Vec<&str> = calls
            .iter()
            .filter(|c| !c.starts_with("(disuruh"))
            .map(|c| c.as_str())
            .collect();
        let took = took.join(" | ");
        let used = calls.join(" | ");
        let ok = is(&q["alat"], &took).unwrap_or(true)
            && !is(&q["bukan"], &took).unwrap_or(false)
            && is(&q["harus"], &out).unwrap_or(true)
            && !is(&q["jangan"], &out).unwrap_or(false);
        all += 1;
        right += i32::from(ok);
        println!(
            "\n### {} {ask}  ({:.0} s, {speed:.1} token/detik)\n   [{used}]\n{out}",
            if ok { "ok " } else { "BAD" },
            t.elapsed().as_secs_f64()
        );
    }
    println!("\nNILAI TANYA {right}/{all}");
    i32::from(right == 0)
}

/// Voice: a folder with .wav files and teks.tsv: how many words are heard wrong, and how much faster than spoken?
fn hearing(e: &super::engine::Engine, id: &str, clips: &str) -> i32 {
    let plain = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let tsv = std::fs::read_to_string(format!("{clips}/teks.tsv")).unwrap_or_default();
    for lang in ["id", ""] {
        let (mut wrong, mut words, mut spoken, mut took, mut n) = (0, 0, 0.0, 0.0, 0);
        for l in tsv.lines() {
            let Some((f, want)) = l.split_once('\t') else {
                continue;
            };
            let Ok(b) = std::fs::read(format!("{clips}/{f}")) else {
                continue;
            };
            let t = std::time::Instant::now();
            match e.hear(id, &b, lang) {
                Ok(got) => {
                    if n > 0 {
                        // (the first one also loads the model)
                        took += t.elapsed().as_secs_f64();
                        spoken += b.len() as f64 / 32_000.0;
                    }
                    let (a, b) = (plain(want), plain(&got));
                    // words to change, leave out or put in
                    let mut d: Vec<usize> = (0..=b.len()).collect();
                    for (i, x) in a.iter().enumerate() {
                        let mut prev = std::mem::replace(&mut d[0], i + 1);
                        for (j, y) in b.iter().enumerate() {
                            let now = (prev + usize::from(x != y)).min(d[j] + 1).min(d[j + 1] + 1);
                            prev = std::mem::replace(&mut d[j + 1], now);
                        }
                    }
                    wrong += d[b.len()];
                    words += a.len();
                    n += 1;
                    if d[b.len()] > 0 && n < 14 {
                        println!("  {}/{} {want}\n       > {got}", d[b.len()], a.len());
                    }
                }
                Err(why) => {
                    println!("{f}: {why}");
                    if n == 0 {
                        return 1;
                    }
                }
            }
        }
        println!(
            "NILAI DENGAR bahasa \"{lang}\": {n} rekaman, {:.1}% kata salah, {:.1}x lebih cepat dari ucapan",
            100.0 * wrong as f64 / f64::max(words as f64, 1.0),
            spoken / f64::max(took, 0.001)
        );
    }
    0
}

/// does it read a poster? In the words that are used for pictures in chats
fn poster(mind: &Mind, file: &str, wanted: &Value) {
    let Ok(b) = std::fs::read(file) else {
        println!("no {file}");
        return;
    };
    let t = std::time::Instant::now();
    let body = json!({"messages": [{"role": "user", "content": [
        {"type": "text", "text": super::senses::SEEN},
        {"type": "image_url", "image_url": {"url": super::senses::as_url(&b)}}]}],
        "temperature": 0.1, "max_tokens": 400, "chat_template_kwargs": {"enable_thinking": false}});
    match llm::ask(mind, body, &AtomicBool::new(false), &mut |_| {}) {
        Ok(s) => {
            let low = s.text.to_lowercase();
            let ok = wanted
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| w.as_str())
                .all(|w| regex_lite::Regex::new(w).unwrap().is_match(&low));
            println!(
                "\n### POSTER {} ({:.0} s, {:.1} token/detik)\n{}",
                if ok { "ok" } else { "BAD" },
                t.elapsed().as_secs_f64(),
                s.speed,
                s.text
            );
        }
        Err(e) => println!("\n### POSTER BAD {e}"),
    }
}

/// `pak <HomeSuite folder> <folder for models> <id> <cases.json> <tanya.json> <poster.jpg> <clips>`: one of our models,
/// from the download to its answers, with the very options and words of every day
/// Messages that are written from a few words, and answers that are proposed: is all in it that was asked for, and is
/// nothing made up? What it wrote stands in the log, to be read
fn replies(mind: &Mind) -> i32 {
    use super::reply;
    let v: Value = serde_json::from_str(include_str!("balas-uji.json")).unwrap_or_default();
    let stop = AtomicBool::new(false);
    let is = |re: &Value, t: &str| {
        re.as_str()
            .map(|r| regex_lite::Regex::new(r).unwrap().is_match(t))
    };
    let (mut right, mut all) = (0, 0);
    for q in v.as_array().into_iter().flatten() {
        let s = |k: &str| q[k].as_str().unwrap_or("");
        let l = lines(&q["chat"], "2026-12-28");
        let t = std::time::Instant::now();
        let (out, ok) = if s("minta").is_empty() {
            match llm::fill(
                mind,
                {
                    // what it would look for on the web; the results stand in the test
                    let look = if l.last().is_some_and(|l| reply::asks_a_fact(&l.text)) {
                        llm::fill(
                            mind,
                            reply::ask_what_to_look_up(s("siapa"), &l, "Selasa, 29 Desember 2026"),
                            "cari",
                            reply::LOOK_FORM,
                            80,
                            &stop,
                        )
                        .ok()
                        .and_then(|v| reply::look_up_in(&v.0, s("siapa")))
                    } else {
                        None
                    };
                    println!("looks for: {look:?}");
                    if look.is_some() != q["bahan"].is_string() {
                        println!(
                            "### {} be looked up",
                            if look.is_some() {
                                "should not"
                            } else {
                                "should"
                            }
                        );
                    }
                    reply::ask_for_ideas(
                        "Dedy",
                        s("siapa"),
                        &l,
                        if look.is_some() { s("bahan") } else { "" },
                    )
                },
                "saran",
                reply::IDEAS_FORM,
                700,
                &stop,
            ) {
                Err(e) => (e, false),
                Ok((v, _)) => {
                    let l = reply::ideas_in(&v);
                    let ok = v["perlu"] == q["perlu"] && (v["perlu"] == false || l.len() == 3);
                    (format!("perlu: {}\n- {}", v["perlu"], l.join("\n- ")), ok)
                }
            }
        } else {
            let Some(b) = reply::briefs(s("minta")).into_iter().next() else {
                println!("### BAD {}: not understood", s("minta"));
                all += 1;
                continue;
            };
            let mut msgs = reply::ask_for("Dedy", s("siapa"), &l, s("bahan"), &b);
            let mut out = String::new();
            for change in ["", s("ubah")] {
                if !change.is_empty() {
                    msgs.push(json!({"role": "assistant", "content": out}));
                    msgs.push(json!({"role": "user", "content": reply::change(change)}));
                } else if !out.is_empty() {
                    break;
                }
                let b = json!({"messages": msgs, "chat_template_kwargs": {"enable_thinking": false}, "temperature": 0.5, "top_p": 0.9, "max_tokens": 900});
                out = match llm::ask(mind, b, &stop, &mut |_| {}) {
                    Ok(s) => reply::only_the_message(&s.text),
                    Err(e) => e,
                };
            }
            (out, true)
        };
        let ok = ok
            && q["harus"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|r| is(r, &out).unwrap_or(true))
            && !is(&q["jangan"], &out).unwrap_or(false)
            && !out.contains(['[', '{']);
        all += 1;
        right += i32::from(ok);
        println!(
            "\n### {} {} {}  ({:.0} s)\n{out}",
            if ok { "ok " } else { "BAD" },
            s("siapa"),
            s("minta"),
            t.elapsed().as_secs_f64()
        );
    }
    println!("\nNILAI BALAS {right}/{all}");
    i32::from(right == 0)
}

fn pack(a: &[String]) -> i32 {
    let [root, dir, id, cases, tanya, pic, clips] = a else {
        eprintln!("pak: seven things are needed");
        return 2;
    };
    let full = |p: &str| std::path::absolute(p).unwrap_or(p.into());
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let ears = super::engine::EARS.iter().any(|p| p.id == id);
    let e = super::engine::Engine::new(
        if ears {
            super::engine::EARS
        } else {
            super::engine::PACKS
        },
        full(root).join(format!("bin/llama/llama-server{exe}")),
        full(dir),
        full(dir).join("mesin.log"),
        9428,
    );
    e.think(thinks());
    // "file:<name>": a model that is not one of ours yet, already in the folder
    if !id.starts_with("file:") {
        if let Err(why) = e.fetch(id) {
            println!("not fetched: {why}");
            return 1;
        }
    }
    for (name, size, sum) in e.sums(id) {
        println!("FILE {name} {size} {sum}");
    }
    if ears {
        return hearing(&e, id, clips);
    }
    match e.measure(id) {
        Ok(s) => println!("{id}: {s:.1} tokens a second; {:?}", e.state()),
        Err(why) => {
            println!("{id}: {why}");
            return 1;
        }
    }
    let mind = match e.ready(id) {
        Ok(m) => m,
        Err(why) => {
            println!("{id}: {why}");
            return 1;
        }
    };
    replies(&mind);
    questions(&mind, tanya);
    let want = std::fs::read(tanya)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or_default();
    poster(&mind, pic, &want["poster"]);
    // last but one, because it takes longest
    reading(&mind, cases, true);
    if e.state().ears {
        hearing(&e, id, clips);
    }
    e.stop();
    0
}

/// `mesin <HomeSuite folder> <folder with a .gguf>`: does the engine start here, with the very options it is always
/// started with, and how fast is it?
fn engine(root: &str, dir: &str) -> i32 {
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let dir = std::path::PathBuf::from(dir);
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    let root = std::path::absolute(root).unwrap_or(root.into());
    let e = super::engine::Engine::new(
        super::engine::PACKS,
        root.join(format!("bin/llama/llama-server{exe}")),
        dir.clone(),
        dir.join("mesin.log"),
        9428,
    );
    if e.own().is_empty() {
        println!("no .gguf in {}", dir.display());
        return 2;
    }
    let mut bad = 0;
    for f in e.own() {
        match e.measure(&format!("file:{f}")) {
            Ok(s) => println!("{f}: {s:.1} tokens a second; {:?}", e.state()),
            Err(why) => {
                println!("{f}: {why}");
                bad = 1;
            }
        }
    }
    e.stop();
    bad
}

pub fn main(args: &[String]) -> i32 {
    if args.first().is_some_and(|a| a == "pdf") {
        return args.get(1).map_or(2, |p| super::papers::main(p));
    }
    if let [what, root, dir] = args {
        if what == "mesin" {
            return engine(root, dir);
        }
        if what == "cari" {
            return super::search::trial(root.parse().unwrap_or(0), dir);
        }
    }
    if let [what, models] = args {
        if what == "daring" {
            return online(models);
        }
    }
    if let [what, dir] = args {
        if what == "browser" {
            return browser(dir);
        }
        if what == "laptop" {
            return crate::laptop::trial(std::path::Path::new(dir));
        }
    }
    if args.first().is_some_and(|a| a == "pak") {
        return pack(&args[1..]);
    }
    let (Some(url), Some(file)) = (args.first(), args.get(1)) else {
        eprintln!("--asisten-uji <address, such as http://127.0.0.1:8080/v1> <cases.json>");
        return 2;
    };
    let mind = Mind {
        url: url.clone(),
        key: std::env::var("ASISTEN_KEY").unwrap_or_default(),
        model: std::env::var("ASISTEN_MODEL").unwrap_or_default(),
        local: std::env::var("ASISTEN_KEY").is_err(),
        thinks: thinks(),
    };
    if args.get(2).is_some_and(|a| a == "--balas") {
        return replies(&mind);
    }
    if args.get(2).is_some_and(|a| a == "--tanya") {
        return questions(&mind, file);
    }
    reading(&mind, file, args.iter().any(|a| a == "--semua"))
}

/// The online models themselves, as the assistant uses them: what they answer, how long it takes, and whether they search
/// and call tools. The key stands in KUNCI_AI and is never printed.
fn online(models: &str) -> i32 {
    use super::helper;
    let key = std::env::var("KUNCI_AI").unwrap_or_default();
    if key.is_empty() {
        eprintln!("KUNCI_AI kosong");
        return 2;
    }
    let url = std::env::var("ALAMAT_AI")
        .unwrap_or("https://generativelanguage.googleapis.com/v1beta/openai".into());
    let today = crate::util::date_of(super::At::now().day);
    let safe = |t: &str| t.replace(&key, "***");
    let skills = super::skills::all(std::path::Path::new("-"), &[]);
    let mut bad = 0;
    for model in super::aids::models_of(models) {
        let mind = Mind {
            url: url.clone(),
            key: key.clone(),
            model: model.clone(),
            local: false,
            thinks: false,
        };
        println!("\n######## {model}");
        let mut before: Option<(String, String)> = None;
        for (q, web, must, on) in [
            (
                "jelaskan singkat apa itu vesikel ekstraseluler",
                false,
                false,
                false,
            ),
            (
                "terus bedanya eksosom dan mikrovesikel apa?",
                false,
                false,
                true,
            ),
            (
                "uji statistik apa yang cocok untuk tiga kelompok dengan n=4?",
                false,
                false,
                false,
            ),
            ("siapa presiden Indonesia sekarang?", true, true, false),
            ("berapa kurs dolar ke rupiah hari ini?", true, true, false),
        ] {
            let t = std::time::Instant::now();
            let guide = super::skills::guide(&skills, q).unwrap_or_default();
            let b = before.as_ref().filter(|_| on);
            match helper::answer(&mind, b, q, &today, (web, must), "", &guide) {
                Ok((text, from)) => {
                    let odd = text.contains("<thought>") || text.contains("</think>");
                    bad += i32::from(odd);
                    println!(
                        "\n{} {q} ({:.0} dtk, {} sumber)\n{}",
                        if odd { "BAD" } else { "ok " },
                        t.elapsed().as_secs_f64(),
                        from.len(),
                        safe(&text)
                    );
                    before = Some((q.into(), text));
                }
                Err(e) => {
                    // without a search in this plan the assistant looks for itself
                    bad += i32::from(!must);
                    println!(
                        "\n{} {q}: {}",
                        if must { "TANPA PENCARIAN" } else { "BAD" },
                        safe(&e)
                    );
                }
            }
        }
        let tools: Value = serde_json::from_str(super::tools::TOOLS).unwrap_or_default();
        let ask = json!({"messages": [{"role": "system", "content": "Kamu asisten pribadi. Pakai alat kalau perlu."},
            {"role": "user", "content": "catat rapat proposal 2 Maret 2027 jam 10 di Ruang Melati"}], "tools": tools});
        match llm::ask(&mind, ask, &AtomicBool::new(false), &mut |_| {}) {
            Ok(s) => {
                let good = s
                    .calls
                    .iter()
                    .any(|c| c.name == "catat" && c.args["tanggal"] == "2027-03-02");
                bad += i32::from(!good);
                println!(
                    "\n{} memanggil alat: {:?} {}",
                    if good { "ok " } else { "BAD" },
                    s.calls,
                    safe(&s.text)
                );
            }
            Err(e) => {
                bad += 1;
                println!("\nBAD memanggil alat: {}", safe(&e));
            }
        }
    }
    println!("\n{bad} yang salah");
    i32::from(bad > 0)
}

/// The assistant's browser: one of this PC, on pages of its own
fn browser(dir: &str) -> i32 {
    use super::browser::{along_with, amiss, in_the_words, never, weighs, Browser, Page, Password};
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};
    std::env::set_var("ASISTEN_BROWSER_LOCAL", "1");
    println!("browsers here: {:?}", super::browser::found(""));
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let posted = Arc::new(Mutex::new(String::new()));
    let kept = posted.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let kept = kept.clone();
            std::thread::spawn(move || {
                let mut s = s;
                let mut b = vec![0u8; 65536];
                let n = s.read(&mut b).unwrap_or(0);
                let t = String::from_utf8_lossy(&b[..n]).into_owned();
                let path = t.split_whitespace().nth(1).unwrap_or("/").to_string();
                if t.starts_with("POST") {
                    *kept.lock().unwrap() = t.split("\r\n\r\n").nth(1).unwrap_or("").into();
                }
                let page = match path.split('?').next().unwrap_or("/") {
                    "/" => include_str!("uji-toko.html").to_string(),
                    "/cari" => format!("<title>Hasil</title><h1>Hasil untuk {}</h1><p>SSD 1TB Rp899.000</p><a href='/' target='_blank'>Kembali ke toko</a>", path.split("q=").nth(1).unwrap_or("").replace('+', " ")),
                    "/pesan" => "<title>Terima kasih</title><h1>Pesanan diterima</h1>".into(),
                    // draws its button anew at each press, as many pages do
                    "/ulang" => "<title>Ulang</title><div id='a'></div><script>let k = 0; const g = () => { a.innerHTML = `<p>Ditekan ${k++} kali</p><button type='button' onclick='g()'>Tambah</button><button type='button'>Lain</button>`; }; g()</script>".into(),
                    "/masuk" => "<title>Masuk</title><h1>Masuk ke akun</h1><form action='/masuk' method='post'><input name='email' placeholder='Email'><input type='password' name='sandi' placeholder='Kata sandi'><button>Masuk</button></form>".into(),
                    _ => String::new(),
                };
                let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}", page.len());
            });
        }
    });
    let b = Browser::new(std::path::Path::new(dir).join("browser"));
    let mut wrong: Vec<String> = vec![];
    let mut ok = |what: &str, r: bool| {
        println!("{} {what}", if r { "ok  " } else { "BAD " });
        if !r {
            wrong.push(what.to_string());
        }
    };
    let n = |name: &str| -> usize {
        (1..60)
            .find(|i| b.thing(*i).is_some_and(|t| t.0.label.contains(name)))
            .unwrap_or(0)
    };
    let t = std::time::Instant::now();
    let r = b.go("", &at);
    println!(
        "first page after {:?}\n{}",
        t.elapsed(),
        r.clone().unwrap_or_else(|e| e)
    );
    let Ok(r) = r else {
        let l = std::fs::read_dir(std::path::Path::new(dir).join("browser"));
        println!(
            "its folder: {:?}",
            l.into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name())
                .collect::<Vec<_>>()
        );
        return 1;
    };
    ok(
        "what stands there, and nothing that is hidden",
        r.contains("Toko Uji") && r.contains("dimuat belakangan") && !r.contains("RAHASIA"),
    );
    ok(
        "the window on top comes first",
        r.find("Kami memakai cookie") < r.find("# Toko Uji"),
    );
    ok("a table", r.contains("SSD 1TB | Rp899.000"));
    let was = (n("Nama"), n("Kota"), n("Pesan sekarang"));
    let r = b.press("", n("Tolak"));
    ok(
        "the window is gone",
        r.as_ref().is_ok_and(|r| !r.contains("Kami memakai cookie")),
    );
    ok(
        "every number stays with its thing",
        was == (n("Nama"), n("Kota"), n("Pesan sekarang")) && was.0 > 0 && n("Tolak") == 0,
    );
    ok(
        "choosing",
        b.choose("", n("Kota"), "bandung")
            .is_ok_and(|r| r.contains("= \"Bandung\"")),
    );
    ok(
        "a choice that is not there",
        b.choose("", n("Kota"), "Mars").is_err(),
    );
    ok(
        "ticking",
        b.press("", n("Setuju"))
            .is_ok_and(|r| r.contains("\"Setuju syarat\" ☑")),
    );
    let thing = |name: &str| b.thing(n(name)).map(|t| t.0).unwrap_or_default();
    let all = b.things_now("").unwrap_or_default();
    ok(
        "the form as it is",
        thing("Kota").value == "Bandung"
            && thing("Setuju").on
            && amiss(
                &along_with(&thing("Pesan sekarang"), &all),
                "pesan SSD atas nama Dedy, kota Bandung",
            ) == [format!("[{}] Nama masih kosong", was.0)]
            && amiss(
                &along_with(&thing("Pesan sekarang"), &all),
                "pesan SSD, kota Jakarta",
            )
            .len()
                == 2,
    );
    ok(
        "a password is never filled in",
        never(&thing("Kata sandi")).is_some() && never(&thing("Cari produk")).is_none(),
    );
    ok(
        "a password among other things is no sign-in",
        b.password() == Some(Password::Besides),
    );
    ok(
        "ordering needs a yes, looking up does not",
        weighs(&thing("Pesan sekarang")) && !weighs(&thing("Cari")) && !weighs(&thing("Tentang")),
    );
    ok(
        "the person's own words",
        in_the_words("ssd 1tb", "cari harga SSD 1TB di toko uji dong")
            && !in_the_words("kode 482913", "cari harga ssd"),
    );
    ok(
        "filling in",
        b.fill("", n("Nama"), "Dedy \"O'\" Van", false)
            .is_ok_and(|r| r.contains("berisi \"Dedy \"O'\" Van\"")),
    );
    ok(
        "a question of the page is answered with no",
        b.press("", n("Hapus semua"))
            .is_ok_and(|r| r.contains("tidak jadi dihapus")),
    );
    let r = b.press("", n("Pesan sekarang"));
    ok(
        "sending",
        r.is_ok_and(|r| r.contains("Pesanan diterima"))
            && posted.lock().unwrap().contains("kota=Bandung"),
    );
    println!("sent: {}", posted.lock().unwrap());
    ok("back", b.back("").is_ok_and(|r| r.contains("Toko Uji")));
    ok(
        "a window that the page opens",
        b.press("", n("Lihat promo"))
            .is_ok_and(|r| r.contains("Hasil untuk jendela baru")),
    );
    ok(
        "back again",
        b.back("").is_ok_and(|r| r.contains("Toko Uji")),
    );
    let r = b.fill("", n("Cari produk"), "ssd 1tb", true);
    ok(
        "looking up with Enter",
        r.is_ok_and(|r| r.contains("Hasil untuk ssd 1tb")),
    );
    ok(
        "a link that wants a window of its own",
        b.press("", n("Kembali ke toko"))
            .is_ok_and(|r| r.contains("Alamat: ") && r.contains("Toko Uji")),
    );
    ok(
        "the same page once more: the same numbers",
        was == (n("Nama"), n("Kota"), n("Pesan sekarang")),
    );
    let r = b.go("", &format!("{at}/ulang"));
    let was = (n("Tambah"), n("Lain"));
    ok(
        "what is drawn anew keeps its number",
        r.is_ok_and(|r| r.contains("Ditekan 0 kali"))
            && b.press("", was.0)
                .is_ok_and(|r| r.contains("Ditekan 1 kali"))
            && b.press("", was.0)
                .is_ok_and(|r| r.contains("Ditekan 2 kali"))
            && was == (n("Tambah"), n("Lain"))
            && was == (1, 2),
    );
    let _ = b.go("", &at);
    let p = b.picture("");
    ok(
        "a picture",
        p.as_ref()
            .is_ok_and(|p| p.len() > 3000 && p.starts_with(&[0xff, 0xd8])),
    );
    if let Ok(p) = p {
        let _ = std::fs::write(std::path::Path::new(dir).join("browser.jpg"), p);
    }
    ok("a number that is not there", b.press("", 999).is_err());
    ok(
        "a page that is only for signing in",
        b.go("", &format!("{at}/masuk")).is_ok() && b.password() == Some(Password::ToGetIn),
    );
    std::env::remove_var("ASISTEN_BROWSER_LOCAL");
    ok(
        "not to this PC",
        b.go("", &at).is_err()
            && b.go("", "file:///etc/passwd").is_err()
            && b.go("", "http://localhost:9400").is_err(),
    );
    let _ = Page::default();
    let t = std::time::Instant::now();
    b.close();
    println!("closed after {:?}", t.elapsed());
    println!(
        "{}",
        if wrong.is_empty() {
            "BROWSER OK".into()
        } else {
            format!("BROWSER WRONG: {wrong:?}")
        }
    );
    i32::from(!wrong.is_empty())
}

/// the chats: what would be noted of them, and what is
fn reading(mind: &Mind, file: &str, show: bool) -> i32 {
    let cases: Value = match std::fs::read(file)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{file}: {e}");
            return 2;
        }
    };
    let stop = AtomicBool::new(false);
    let (mut right, mut all, mut tokens, mut seconds) = (0, 0, 0u64, 0.0);
    for c in cases.as_array().into_iter().flatten() {
        let b = batch(c);
        let name = c["nama"].as_str().unwrap_or("?");
        all += 1;
        let woken = b.order || read::worth(&b.new, &b.kind);
        let want_none = c["harap"].as_array().map_or(true, |a| a.is_empty());
        if !woken {
            // the model is not asked at all
            if want_none {
                right += 1;
                println!("ok   {name} (tanpa model)");
            } else {
                println!("BAD  {name}: tidak dianggap penting");
            }
            continue;
        }
        let t = std::time::Instant::now();
        let said = llm::fill(mind, read::ask(&b), "catatan", read::FORM, 1500, &stop);
        let took = t.elapsed().as_secs_f64();
        match said {
            Err(e) => println!("BAD  {name}: {e}"),
            Ok((v, s)) => {
                tokens += s.tokens;
                seconds += s.tokens as f64 / s.speed.max(0.001);
                let (got, work) = read::answer(&b, &v);
                let wrong = judge(&c["harap"], &got, &b.known);
                if wrong.is_empty() {
                    right += 1;
                }
                println!(
                    "{} {name} ({took:.0} s, {:.0}/{:.1} tok/s)",
                    if wrong.is_empty() { "ok  " } else { "BAD " },
                    s.reading,
                    s.speed
                );
                for w in &wrong {
                    println!("       {w}");
                }
                if show || !wrong.is_empty() {
                    for f in &got {
                        println!("       > {:?} {} | {}", f.what, f.item.line(), f.item.note);
                    }
                    println!("       mentah: {v}");
                }
                if !work.is_empty() {
                    println!("       ringkas: {work}");
                }
            }
        }
    }
    println!(
        "NILAI {right}/{all}; {tokens} token, {:.1} token/detik",
        tokens as f64 / f64::max(seconds, 0.001)
    );
    i32::from(right == 0)
}
