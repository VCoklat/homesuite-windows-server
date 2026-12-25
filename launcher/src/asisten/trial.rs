//! HomeSuite-Server --asisten-uji <address of a model> <cases.json>: how well does it read chats? With the very words
//! and checks that are used every day, so that a model is chosen for what it does here.
use std::sync::atomic::AtomicBool;

use serde_json::Value;

use super::dates::At;
use super::lists::{Item, Kind};
use super::llm::{self, Mind};
use super::read::{self, Batch, Line, What};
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
                event: String::new(),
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

/// `mesin <HomeSuite folder> <folder with a .gguf>`: does the engine start here, with the very options it is always
/// started with, and how fast is it?
fn engine(root: &str, dir: &str) -> i32 {
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let dir = std::path::PathBuf::from(dir);
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    let root = std::path::absolute(root).unwrap_or(root.into());
    let e = super::engine::Engine::new(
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
    if let [what, root, dir] = args {
        if what == "mesin" {
            return engine(root, dir);
        }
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
    };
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
    let show = args.iter().any(|a| a == "--semua");
    for c in cases.as_array().into_iter().flatten() {
        let b = batch(c);
        let name = c["nama"].as_str().unwrap_or("?");
        all += 1;
        let woken = read::worth(&b.new, &b.kind);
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
        let said = llm::fill(&mind, read::ask(&b), "catatan", read::FORM, 1500, &stop);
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
