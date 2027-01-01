//! The person's own documents: folders on this PC that they named. Their text is kept beside the assistant's notes, cut
//! into pieces that know their page, and searched here: nothing of it leaves this PC unless an online model is allowed to
//! know the person.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use regex_lite::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::meaning::{self, near, Meaning, DIM};
use super::{docs, llm, Asisten};

const KINDS: &[&str] = &[
    "pdf", "docx", "docm", "pptx", "ppsx", "xlsx", "xlsm", "txt", "md", "html", "htm", "csv",
];
const LARGEST: u64 = 80 << 20;
const MOST_FILES: usize = 4000;
/// letters of one file that are kept: a thick book
const MOST_TEXT: usize = 2_000_000;
/// letters in a piece
const PIECE: usize = 1100;
const SEAM: usize = 180;
/// a file that takes longer than this is no good
const PATIENCE: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Paper {
    pub path: String,
    time: u64,
    size: u64,
    /// the text, page by page; other files than PDFs have one
    pages: Vec<String>,
    /// why there is none
    pub why: String,
    /// what each piece is about, one after the other
    #[serde(skip)]
    sense: OnceLock<Vec<i8>>,
}

impl Paper {
    pub fn name(&self) -> &str {
        self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: String,
    pub name: String,
    /// 0: a file without pages
    pub page: usize,
    pub text: String,
    /// where in its page the text begins
    at: usize,
    score: f64,
}

#[derive(Default)]
pub struct Papers {
    dir: PathBuf,
    all: Mutex<Vec<Arc<Paper>>>,
    busy: AtomicBool,
    left: AtomicUsize,
    /// the model that knows what a text is about, once it is there
    sense: Mutex<Option<Arc<Meaning>>>,
    fetching: Mutex<Fetching>,
}

/// how far the model of meanings is on its way
#[derive(Clone, Default, Serialize)]
struct Fetching {
    on: bool,
    got: u64,
    why: String,
    #[serde(skip)]
    stop: bool,
}

impl Papers {
    pub fn new(dir: PathBuf) -> Papers {
        Papers {
            dir,
            ..Papers::default()
        }
    }

    fn kept(&self, path: &str) -> PathBuf {
        let h = Sha256::digest(path.as_bytes());
        let h: String = h.iter().take(12).map(|b| format!("{b:02x}")).collect();
        self.dir.join(format!("{h}.json"))
    }

    pub fn state(&self) -> Value {
        let l = self.all.lock().unwrap();
        let bad: Vec<Value> = l
            .iter()
            .filter(|p| !p.why.is_empty())
            .take(50)
            .map(|p| json!({"name": p.name(), "why": p.why}))
            .collect();
        json!({"files": l.iter().filter(|p| p.why.is_empty()).count(), "bad": bad, "left": self.left.load(Ordering::Relaxed),
            "sense": {"there": self.sense.lock().unwrap().is_some(), "size": meaning::SIZE, "fetch": self.fetching.lock().unwrap().clone()}})
    }

    fn sense_file(&self) -> PathBuf {
        self.dir.with_file_name("makna2.bin")
    }

    /// The model from before this one (531 MB to fetch, 137 kept): gone once the new one works.
    fn drop_old_meanings(&self) {
        let old = self.dir.with_file_name("makna.bin");
        if old.exists() && std::fs::remove_file(&old).is_ok() {
            println!("the old model of meanings was removed: {}", old.display());
        }
        let _ = std::fs::remove_dir_all(old.with_extension("unduh"));
    }

    /// The model of meanings: fetched if it is not here, and taken into use. Blocks, for minutes.
    pub fn learn_meanings(&self) -> Result<(), String> {
        if self.sense.lock().unwrap().is_some() {
            return Ok(());
        }
        let file = self.sense_file();
        if let Ok(m) = Meaning::open(&file) {
            *self.sense.lock().unwrap() = Some(Arc::new(m));
            self.drop_old_meanings();
            return Ok(());
        }
        {
            let mut f = self.fetching.lock().unwrap();
            if f.on {
                return Ok(());
            }
            *f = Fetching {
                on: true,
                ..Fetching::default()
            };
        }
        let r = meaning::fetch(&file, &|n| {
            let mut f = self.fetching.lock().unwrap();
            f.got = n;
            !f.stop
        })
        .and_then(|()| Meaning::open(&file));
        let mut f = self.fetching.lock().unwrap();
        f.on = false;
        match r {
            Ok(m) => {
                *self.sense.lock().unwrap() = Some(Arc::new(m));
                self.drop_old_meanings();
                Ok(())
            }
            Err(e) => {
                f.why = if f.stop { String::new() } else { e.clone() };
                Err(e)
            }
        }
    }

    /// no longer: what was fetched goes from the disk
    pub fn forget_meanings(&self) {
        self.fetching.lock().unwrap().stop = true;
        *self.sense.lock().unwrap() = None;
        let file = self.sense_file();
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir_all(file.with_extension("unduh"));
        self.drop_old_meanings();
    }

    /// the numbers of a paper's pieces, from what is kept or worked out now
    fn numbers(&self, p: &Paper, m: &Meaning) {
        if p.sense.get().is_some() {
            return;
        }
        let l: Vec<&str> = p.pages.iter().flat_map(|p| cut(p)).collect();
        let file = self.kept(&p.path).with_extension("makna");
        // it belongs to this very file, cut in this very way
        let mut head = vec![];
        // and worked out with this model
        let way = (PIECE * 1000 + SEAM) as u64 | meaning::KIND << 48;
        for n in [p.time, p.size, l.len() as u64, way] {
            head.extend(n.to_le_bytes());
        }
        let had = std::fs::read(&file)
            .ok()
            .filter(|b| b.starts_with(&head) && b.len() == head.len() + l.len() * DIM);
        let v: Vec<i8> = match had {
            Some(b) => b[head.len()..].iter().map(|x| *x as i8).collect(),
            None => {
                let v: Vec<i8> = l.iter().flat_map(|t| m.small(t)).collect();
                head.extend(v.iter().map(|x| *x as u8));
                let _ = std::fs::write(&file, head);
                v
            }
        };
        let _ = p.sense.set(v);
    }

    /// Looks through the folders: what is new or was changed is read, what is gone is forgotten. One at a time.
    pub fn look(&self, folders: &[String]) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let mut files = vec![];
        for f in folders {
            walk(Path::new(f), 0, &mut files);
        }
        files.sort();
        files.dedup();
        files.truncate(MOST_FILES);
        self.left.store(files.len(), Ordering::Relaxed);
        let had = self.all.lock().unwrap().clone();
        // what was read before; the rest is read now, two at a time
        let now: Vec<OnceLock<Arc<Paper>>> = files
            .iter()
            .map(|(path, time, size)| {
                let same = |p: &Paper| p.path == *path && p.time == *time && p.size == *size;
                let p = had.iter().find(|p| same(p)).cloned().or_else(|| {
                    let b = std::fs::read(self.kept(path)).ok()?;
                    let p: Paper = serde_json::from_slice(&b).ok()?;
                    same(&p).then(|| Arc::new(p))
                });
                match p {
                    Some(p) => {
                        self.left.fetch_sub(1, Ordering::Relaxed);
                        p.into()
                    }
                    None => OnceLock::new(),
                }
            })
            .collect();
        let there = || -> Vec<Arc<Paper>> { now.iter().filter_map(|p| p.get().cloned()).collect() };
        let next = AtomicUsize::new(0);
        let work = || loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some((path, time, size)) = files.get(i) else {
                break;
            };
            if now[i].get().is_some() {
                continue;
            }
            let mut p = Paper {
                path: path.clone(),
                time: *time,
                size: *size,
                ..Paper::default()
            };
            match read(Path::new(path)) {
                Ok(l) => p.pages = l,
                Err(e) => p.why = e,
            }
            if let Ok(b) = serde_json::to_vec(&p) {
                let _ = std::fs::write(self.kept(path), b);
            }
            let _ = now[i].set(Arc::new(p));
            // what is read already can be searched meanwhile
            if self.left.fetch_sub(1, Ordering::Relaxed) % 20 == 0 {
                let l = there();
                if l.len() > had.len() {
                    *self.all.lock().unwrap() = l;
                }
            }
        };
        std::thread::scope(|s| {
            s.spawn(work);
            work();
        });
        let now = there();
        // a drive that is not plugged in now takes nothing away for good: its files are read again from what is kept
        let keep: std::collections::HashSet<PathBuf> =
            now.iter().map(|p| self.kept(&p.path)).collect();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let f = e.path();
            // the numbers go with their paper
            if f.extension().is_some_and(|x| x == "makna") {
                if !f.with_extension("json").exists() {
                    let _ = std::fs::remove_file(&f);
                }
                continue;
            }
            let lost = || {
                std::fs::read(&f)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Paper>(&b).ok())
                    .map_or(true, |p| {
                        !folders.iter().any(|d| p.path.starts_with(d.as_str()))
                    })
            };
            if !keep.contains(&f) && lost() {
                let _ = std::fs::remove_file(&f);
            }
        }
        *self.all.lock().unwrap() = now.clone();
        self.left.store(0, Ordering::Relaxed);
        for p in &now {
            let m = self.sense.lock().unwrap().clone();
            let Some(m) = m else { break };
            self.numbers(p, &m);
        }
        self.busy.store(false, Ordering::SeqCst);
    }

    /// The papers whose name has the most of these words
    pub fn named(&self, name: &str) -> Vec<Arc<Paper>> {
        let want = terms(name);
        let mut l: Vec<(usize, Arc<Paper>)> = self
            .all
            .lock()
            .unwrap()
            .iter()
            .map(|p| {
                let has = words(p.name());
                let n = want
                    .iter()
                    .filter(|w| has.iter().any(|h| alike(w, h)))
                    .count();
                (n, p.clone())
            })
            .filter(|x| x.0 > 0 && x.0 * 2 > want.len())
            .collect();
        l.sort_by_key(|x| std::cmp::Reverse(x.0));
        l.into_iter().map(|x| x.1).collect()
    }

    /// The best pieces for these words (BM25), at most `each` of one file
    pub fn search(
        &self,
        asked: &str,
        only: Option<&[Arc<Paper>]>,
        n: usize,
        each: usize,
    ) -> Vec<Found> {
        let want = terms(asked);
        let all: Vec<Arc<Paper>> = match only {
            Some(l) => l.to_vec(),
            None => self.all.lock().unwrap().clone(),
        };
        if want.is_empty() {
            return vec![];
        }
        // how often each word stands in each piece
        struct Hit<'a> {
            paper: &'a Paper,
            page: usize,
            piece: &'a str,
            at: usize,
            long: f64,
            count: Vec<f64>,
        }
        let mut hits: Vec<Hit> = vec![];
        // what each word of the papers counts for each word asked for: worked out once
        let from: Vec<Vec<String>> = want.iter().map(|w| roots(w)).collect();
        let mut known: std::collections::HashMap<String, Vec<f64>> = Default::default();
        // pieces in another language than the question's, by what they are about
        let sense = self.sense.lock().unwrap().clone();
        let about = sense.and_then(|m| m.of(asked));
        let mine = tongue(asked).unwrap_or(Tongue::Indonesian);
        let mut far: Vec<(f32, usize, usize, &str, usize)> = vec![];
        // and those in its own
        let mut own: Vec<(f32, usize, usize, &str, usize)> = vec![];
        let (mut pieces, mut letters) = (0f64, 0f64);
        for (of, p) in all.iter().enumerate() {
            let numbers = about.as_ref().and_then(|_| p.sense.get());
            let mut nth = 0;
            let title: Vec<bool> = {
                let has = words(p.name());
                want.iter()
                    .map(|w| has.iter().any(|h| alike(w, h)))
                    .collect()
            };
            for (i, page) in p.pages.iter().enumerate() {
                for piece in cut(page) {
                    // a piece is a part of the page itself
                    let at = piece.trim_start().as_ptr() as usize - page.as_ptr() as usize;
                    pieces += 1.0;
                    letters += piece.len() as f64;
                    let mut count = vec![0f64; want.len()];
                    for w in words(piece) {
                        if !known.contains_key(&w) {
                            let r = roots(&w);
                            let v = want.iter().zip(&from).map(|(t, f)| {
                                if alike(t, &w) {
                                    1.0
                                } else if f.iter().any(|x| r.contains(x)) {
                                    0.8
                                } else {
                                    0.0
                                }
                            });
                            known.insert(w.clone(), v.collect());
                        }
                        for (c, x) in count.iter_mut().zip(&known[&w]) {
                            *c += x;
                        }
                    }
                    if let (Some(q), Some(l)) = (&about, numbers) {
                        let v = l.get(nth * DIM..(nth + 1) * DIM);
                        if let (Some(v), Some(t)) = (v, tongue(piece)) {
                            let l = if t == mine { &mut own } else { &mut far };
                            l.push((near(q, v), of, i, piece, at));
                        }
                    }
                    nth += 1;
                    if count.iter().any(|c| *c > 0.0) {
                        for (k, t) in title.iter().enumerate() {
                            count[k] += if *t { 0.5 } else { 0.0 };
                        }
                        hits.push(Hit {
                            paper: p,
                            page: if p.pages.len() > 1 { i + 1 } else { 0 },
                            piece,
                            at,
                            long: piece.len() as f64,
                            count,
                        });
                    }
                }
            }
        }
        let usual = (letters / pieces.max(1.0)).max(1.0);
        let rare: Vec<f64> = (0..want.len())
            .map(|k| {
                let n = hits.iter().filter(|h| h.count[k] > 0.0).count() as f64;
                ((pieces - n + 0.5) / (n + 0.5) + 1.0).ln()
            })
            .collect();
        let mut out: Vec<Found> = hits
            .iter()
            .map(|h| {
                let score = h.count.iter().zip(&rare).fold(0.0, |s, (c, r)| {
                    s + r * c * 2.2 / (c + 1.2 * (0.25 + 0.75 * h.long / usual))
                });
                // all of the words count for more than one of them many times
                let share =
                    h.count.iter().filter(|c| **c >= 0.8).count() as f64 / want.len() as f64;
                Found {
                    path: h.paper.path.clone(),
                    name: h.paper.name().to_string(),
                    page: h.page,
                    text: h.piece.trim().to_string(),
                    at: h.at,
                    score: score * (0.5 + share),
                }
            })
            .collect();
        out.sort_by(|a, b| b.score.total_cmp(&a.score));
        if !far.is_empty() || !own.is_empty() {
            // The lists by their order alone: the points of one say nothing beside the other's. Words count for more in the
            // question's own language, where the same thing is mostly said by the same word. Measured by
            // `found_by_meaning` (makna-uji.yml, 2 January 2027; the answer among the first five, without the meaning of
            // pieces in the question's language / with 0.75): Indonesian pages 92.7 / 95.9 and 91.8 / 93.9 %, with the
            // same in English beside them 89.6 / 92.6 %, the answer in English only 72.0 / 70.2 %.
            let foreign: std::collections::HashSet<&str> = far.iter().map(|f| f.3.trim()).collect();
            for (i, f) in out.iter_mut().enumerate() {
                let own = !foreign.contains(f.text.as_str());
                f.score = if own { 1.5 } else { 1.0 } / (3.0 + i as f64);
            }
            for (l, counts) in [(&mut far, 1.0), (&mut own, own_counts())] {
                l.sort_by(|a, b| b.0.total_cmp(&a.0));
                for (i, (_, of, page, piece, at)) in l.iter().take(50).enumerate() {
                    if counts == 0.0 {
                        break;
                    }
                    let p = &all[*of];
                    let page = if p.pages.len() > 1 { page + 1 } else { 0 };
                    let more = counts / (3.0 + i as f64);
                    let text = piece.trim();
                    match out
                        .iter_mut()
                        .find(|f| f.path == p.path && f.page == page && f.text == text)
                    {
                        Some(f) => f.score += more,
                        None => out.push(Found {
                            path: p.path.clone(),
                            name: p.name().to_string(),
                            page,
                            text: text.to_string(),
                            at: *at,
                            score: more,
                        }),
                    }
                }
            }
            out.sort_by(|a, b| b.score.total_cmp(&a.score));
        }
        // What stands at the seam of two pieces is given once: the lower one goes without it. The rest of it stays, since
        // it goes on where the other one ends.
        let mut given: Vec<(String, usize, usize, usize)> = vec![];
        out.retain_mut(|f| {
            let (mut from, mut to) = (f.at, f.at + f.text.len());
            for (path, page, a, b) in &given {
                if *path != f.path || *page != f.page || *a >= to || *b <= from {
                    continue;
                }
                // only whole sentences go: one that is cut in two by the other piece's edge is whole here
                if *a <= from {
                    let b = (*b).min(to);
                    let shared = &f.text[from - f.at..b - f.at];
                    from += if shared.trim_end().ends_with(['.', '!', '?']) || b == to {
                        shared.len()
                    } else {
                        shared.rfind(". ").map_or(0, |i| i + 2)
                    };
                } else {
                    let rest = &f.text[*a - f.at..to - f.at];
                    to = rest.find(". ").map_or(to, |i| a + i + 1);
                }
            }
            if (from, to) != (f.at, f.at + f.text.len()) {
                f.text = f.text[from - f.at..to - f.at].trim().to_string();
                if f.text.len() < SEAM / 2 {
                    return false;
                }
            }
            given.push((f.path.clone(), f.page, from, to));
            true
        });
        let mut of: std::collections::HashMap<String, usize> = Default::default();
        out.retain(|f| {
            let n = of.entry(f.path.clone()).or_default();
            *n += 1;
            *n <= each
        });
        out.truncate(n);
        out
    }

    pub fn names(&self) -> Vec<String> {
        let l = self.all.lock().unwrap();
        l.iter()
            .filter(|p| p.why.is_empty())
            .map(|p| p.name().to_string())
            .collect()
    }
}

fn walk(at: &Path, deep: usize, out: &mut Vec<(String, u64, u64)>) {
    for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // "~$tesis.docx" is Word's own mark that the file is open
        if out.len() >= MOST_FILES || name.starts_with(['.', '~', '$']) {
            continue;
        }
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if deep < 10 && name != "node_modules" {
                walk(&e.path(), deep + 1, out);
            }
            continue;
        }
        let ext = name
            .rsplit_once('.')
            .map_or(String::new(), |x| x.1.to_lowercase());
        let Ok(m) = e.metadata() else { continue };
        if !kind.is_file() || !KINDS.contains(&ext.as_str()) || m.len() > LARGEST {
            continue;
        }
        let time = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        out.push((e.path().to_string_lossy().into_owned(), time, m.len()));
    }
}

fn read(path: &Path) -> Result<Vec<String>, String> {
    let name = path.to_string_lossy();
    let mut l = if name.to_lowercase().ends_with(".pdf") {
        pages_apart(path)?
    } else {
        let b = std::fs::read(path).map_err(|e| e.to_string())?;
        vec![docs::read(&name, &b, MOST_TEXT)?]
    };
    let mut room = MOST_TEXT;
    for p in &mut l {
        *p = p.chars().take(room).collect();
        room -= p.chars().count();
    }
    if l.iter().all(|p| p.trim().is_empty()) {
        return Err("tidak ada tulisan di dalamnya (hasil pindaian?)".into());
    }
    Ok(l)
}

/// Some PDFs make the reader fall over, and in a finished program that takes the whole of it along: so another one of
/// the same reads, and falls alone.
fn pages_apart(path: &Path) -> Result<Vec<String>, String> {
    if cfg!(test) {
        return pages(&std::fs::read(path).map_err(|e| e.to_string())?);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = Command::new(exe);
    c.args(["--asisten-uji", "pdf"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // no window, and it steps back for everything else
        c.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    let mut c = c.spawn().map_err(|e| e.to_string())?;
    let mut from = c.stdout.take().ok_or("no way out")?;
    let got = std::thread::spawn(move || {
        let mut s = vec![];
        let _ = from.read_to_end(&mut s);
        s
    });
    let begun = Instant::now();
    let ok = loop {
        match c.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if begun.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = c.kill();
                let _ = c.wait();
                break false;
            }
        }
    };
    let s = got.join().unwrap_or_default();
    ok.then(|| serde_json::from_slice(&s).ok())
        .flatten()
        .ok_or_else(|| "PDF ini tidak bisa dibaca".to_string())
}

fn pages(b: &[u8]) -> Result<Vec<String>, String> {
    let l = pdf_extract::extract_text_from_mem_by_pages(b).map_err(|e| e.to_string())?;
    Ok(l.iter().map(|p| tidy(p)).collect())
}

/// A page's lines as sentences again: the reader leaves many empty lines, and words cut in two at the end of a line
fn tidy(p: &str) -> String {
    let mut out = String::new();
    let mut empty = 0;
    for l in p.lines().map(str::trim) {
        if l.is_empty() {
            empty += 1;
            continue;
        }
        let cut = out.ends_with('-') && l.starts_with(char::is_lowercase);
        if cut {
            out.pop();
        } else if !out.is_empty() {
            out.push(if empty > 1 { '\n' } else { ' ' });
        }
        empty = 0;
        out.push_str(l);
    }
    out
}

/// --asisten-uji pdf: a PDF comes in, its pages go out
pub fn main(path: &str) -> i32 {
    let Ok(b) = std::fs::read(path) else {
        return 1;
    };
    // deep trees of objects need room
    let t = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || pages(&b));
    match t.map(|t| t.join()) {
        Ok(Ok(Ok(l))) => {
            print!("{}", json!(l));
            0
        }
        _ => 1,
    }
}

/// Words that look as if they had a prefix or an ending, and are whole: "terapi" is not of "menerapkan"
const WHOLE: &[&str] = &[
    "terapi", "tangan", "seragam", "kepala", "materi", "bakteri", "kejang", "beruang",
];

/// What an Indonesian word may come from: "penelitian" -> "teliti" among others. Only guesses: two words belong together
/// when they share one, so a wrong guess does no harm by itself
fn roots(w: &str) -> Vec<String> {
    let mut l = vec![w.to_string()];
    if !w.is_ascii() || w.len() < 6 || w.starts_with(|c: char| c.is_ascii_digit()) {
        return l;
    }
    let mut ends = vec![w.to_string()];
    for e in ["nya", "lah", "kah", "ku", "mu"] {
        if let Some(r) = w.strip_suffix(e).filter(|r| r.len() >= 5) {
            ends.push(r.into());
            break;
        }
    }
    for x in ends.clone() {
        for e in ["kan", "an", "i"] {
            let least = if e == "i" { 5 } else { 4 };
            if let Some(r) = x.strip_suffix(e).filter(|r| r.len() >= least) {
                ends.push(r.into());
            }
        }
    }
    if let Some(x) = ends.iter().find(|x| WHOLE.contains(&x.as_str())) {
        return vec![w.into(), x.clone()];
    }
    for x in ends {
        let mut add = |r: String| {
            if r.len() >= 4 && !l.contains(&r) {
                l.push(r);
            }
        };
        add(x.clone());
        for first in ["", "di", "ke", "se", "ter", "mem", "ber"] {
            let Some(x) = x.strip_prefix(first) else {
                continue;
            };
            for p in ["ber", "ter", "per", "di", "ke", "se"] {
                if let Some(r) = x.strip_prefix(p) {
                    add(r.into());
                    // "ber" + "ragam" is "beragam": one r is lost
                    if p.ends_with('r') && r.starts_with(['a', 'i', 'u', 'e', 'o']) {
                        add(format!("r{r}"));
                    }
                }
            }
            for p in ["me", "pe"] {
                let Some(r) = x.strip_prefix(p) else { continue };
                let vowel = |r: &str| r.starts_with(['a', 'i', 'u', 'e', 'o']);
                if let Some(r) = r.strip_prefix("ny") {
                    add(format!("s{r}"));
                } else if let Some(r) = r.strip_prefix("ng") {
                    add(r.into());
                    if vowel(r) {
                        add(format!("k{r}"));
                    }
                } else if let Some(r) = r.strip_prefix('m') {
                    if vowel(r) {
                        add(format!("p{r}"));
                        add(format!("m{r}"));
                    } else {
                        add(r.into());
                    }
                } else if let Some(r) = r.strip_prefix('n') {
                    if vowel(r) {
                        add(format!("t{r}"));
                    } else {
                        add(r.into());
                    }
                } else if r.starts_with(['l', 'r', 'w', 'y']) {
                    add(r.into());
                }
            }
        }
    }
    l
}

/// Pieces of a page, each to the end of a sentence or a line where there is one. The end of one is the beginning of the
/// next, so that what stands at the seam is whole in one of them.
fn cut(page: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = page;
    while rest.len() > PIECE * 3 / 2 {
        let mut at = PIECE;
        while !rest.is_char_boundary(at) {
            at += 1;
        }
        let to = rest[..at]
            .rfind(". ")
            .or_else(|| rest[..at].rfind('\n'))
            .or_else(|| rest[..at].rfind(' '))
            .filter(|i| *i > PIECE / 2)
            .map_or(at, |i| i + 1);
        out.push(&rest[..to]);
        let mut from = to - SEAM;
        while !rest.is_char_boundary(from) {
            from += 1;
        }
        let from = rest[from..to].find(' ').map_or(from, |i| from + i + 1);
        rest = &rest[from..];
    }
    if !rest.trim().is_empty() {
        out.push(rest);
    }
    out
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// the words of a question that say what it is about
fn terms(s: &str) -> Vec<String> {
    const EMPTY: &[&str] = &[
        "yang",
        "dan",
        "atau",
        "dari",
        "di",
        "ke",
        "ini",
        "itu",
        "apa",
        "apakah",
        "siapa",
        "kapan",
        "berapa",
        "bagaimana",
        "gimana",
        "mengapa",
        "kenapa",
        "sekarang",
        "jangan",
        "selama",
        "segera",
        "antara",
        "dalam",
        "pada",
        "untuk",
        "dengan",
        "saya",
        "aku",
        "ku",
        "nya",
        "adalah",
        "ada",
        "oleh",
        "menurut",
        "tentang",
        "dokumen",
        "dokumenku",
        "file",
        "berkas",
        "folder",
        "cari",
        "carikan",
        "tolong",
        "coba",
        "jelaskan",
        "sebutkan",
        "rangkum",
        "ringkas",
        "isi",
        "pdf",
        "docx",
        "bisa",
        "the",
        "of",
        "and",
        "or",
        "in",
        "on",
        "to",
        "for",
        "a",
        "an",
        "is",
        "are",
        "what",
        "how",
        "with",
        "by",
        "jurnal",
        "makalah",
        "halaman",
        "mana",
        "saja",
        "dong",
        "ya",
    ];
    let mut out: Vec<String> = vec![];
    for w in words(s) {
        if (w.chars().count() > 1 || w.chars().all(|c| c.is_ascii_digit()))
            && !EMPTY.contains(&w.as_str())
            && !out.contains(&w)
        {
            out.push(w);
        }
    }
    out.truncate(24);
    out
}

/// the same word, or one with another ending: "vesikel" and "vesikelnya", "vesicle" and "vesicles"
fn alike(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    // (only a word of plain letters may be cut one byte before its end: "ifnγ" may not)
    short.len() >= 5
        && short.is_ascii()
        && long.len() - short.len() <= 3
        && long.starts_with(&short[..short.len() - 1])
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tongue {
    Indonesian,
    English,
}

/// What the meaning of a piece in the question's own language counts for, beside 1.5 for its words
#[cfg(not(test))]
fn own_counts() -> f64 {
    OWN
}
#[cfg(test)]
fn own_counts() -> f64 {
    tests::COUNTS.lock().unwrap().unwrap_or(OWN)
}
const OWN: f64 = 0.75;

/// The language of a text, by its small words
fn tongue(s: &str) -> Option<Tongue> {
    const INDONESIAN: &[&str] = &[
        "yang",
        "dan",
        "di",
        "dari",
        "untuk",
        "dengan",
        "pada",
        "ini",
        "itu",
        "adalah",
        "dalam",
        "tidak",
        "oleh",
        "atau",
        "ke",
        "akan",
        "apa",
        "apakah",
        "berapa",
        "bagaimana",
        "mengapa",
        "kenapa",
        "siapa",
        "kapan",
        "saya",
        "menurut",
        "tentang",
        "sebagai",
        "dapat",
        "karena",
        "juga",
        "lebih",
        "telah",
        "secara",
        "antara",
        "serta",
        "bisa",
        "ada",
    ];
    const ENGLISH: &[&str] = &[
        "the", "of", "and", "to", "in", "is", "are", "was", "were", "for", "with", "that", "by",
        "from", "as", "this", "these", "which", "be", "been", "has", "have", "an", "or", "not",
        "what", "how", "why", "who", "when", "does", "did", "can", "between", "than", "it", "on",
    ];
    let (mut a, mut b) = (0, 0);
    for w in s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() < 10)
    {
        let w = w.to_ascii_lowercase();
        a += usize::from(INDONESIAN.contains(&w.as_str()));
        b += usize::from(ENGLISH.contains(&w.as_str()));
    }
    // a name or a title in the other language does not make it that
    if a > b * 2 {
        Some(Tongue::Indonesian)
    } else if b > a * 2 {
        Some(Tongue::English)
    } else {
        None
    }
}

/// Is it about the person's own documents?
pub fn about_papers(a: &str) -> bool {
    static YES: OnceLock<Regex> = OnceLock::new();
    static NO: OnceLock<Regex> = OnceLock::new();
    YES.get_or_init(|| Regex::new(r"\b(?:dokumenku|dokumen-dokumenku|jurnalku|makalahku|tesisku|skripsiku|proposalku|catatan kuliahku)\b|\b(?:dokumen|dokumen2|jurnal|makalah|paper|artikel|tesis|skripsi|proposal|buku|modul|materi|slide|pdf|file|berkas|catatan kuliah|laporan)(?:-\w+)? (?:saya|aku|kuliah saya)\b|\b(?:di|dalam|dari|menurut|berdasarkan|pada) (?:semua |isi )?(?:dokumen|jurnal|makalah|paper|tesis|skripsi|proposal|buku|modul|materi|slide|pdf|folder|berkas|literatur|referensi)\b|\S\.(?:pdf|docx|pptx|xlsx)\b|\b(?:rangkum|ringkas|jelaskan|rangkumkan) (?:isi )?(?:dokumen|jurnal|makalah|paper|tesis|skripsi|proposal|buku|modul|materi)\b").unwrap())
        .is_match(a)
        && !NO
            .get_or_init(|| Regex::new(r"\b(?:buat|buatkan|buatin|bikin|bikinin|bikinkan|susun|susunkan|kirim|kirimkan|kirimin|chat|wa|whatsapp|grup|group|email|imel|dikirim|lampiran|di (?:internet|web|google))\b|\[file ").unwrap())
            .is_match(a)
}

/// the marks of the pieces in what the tool brought: ("1", "Nama.pdf, hal. 3")
pub fn marks(got: &str) -> Vec<(String, String)> {
    static MARK: OnceLock<Regex> = OnceLock::new();
    MARK.get_or_init(|| Regex::new(r"(?m)^\[(\d\d?)\] (.+):$").unwrap())
        .captures_iter(got)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect()
}

/// Under an answer: where it stands, as this program knows it and not as the model says
pub fn under(text: &str, marks: &[(String, String)]) -> Option<String> {
    if marks.is_empty() {
        return None;
    }
    let named: Vec<&(String, String)> = marks
        .iter()
        .filter(|(n, _)| {
            text.contains(&format!("[{n}]"))
                || text.contains(&format!("[{n},"))
                || text.contains(&format!(", {n}]"))
        })
        .collect();
    let l: Vec<String> = if named.is_empty() {
        marks.iter().take(3).map(|m| m.1.clone()).collect()
    } else {
        named.iter().map(|(n, w)| format!("[{n}] {w}")).collect()
    };
    Some(format!("📄 {}", l.join(" · ")))
}

const RULES: &str = "Kamu merangkum satu bagian dari dokumen milik {nama}. Tulis dalam bahasa Indonesia isi pentingnya: tujuan, cara, hasil dengan angkanya, dan kesimpulan, sejauh ada di bagian ini. 3 sampai 6 kalimat. Hanya yang tertulis di sana, jangan menambah.";
const FORM: &str = r#"{"type":"object","additionalProperties":false,"required":["isi"],"properties":{"isi":{"type":"string","maxLength":1200}}}"#;

impl Asisten {
    /// at the start and now and then: what is new in the folders
    pub(super) async fn papers_too(self: Arc<Self>) {
        loop {
            // again later if it could not be fetched (no internet at the start)
            if self.with(|d| d.settings.meanings) {
                self.clone().mean_too().await;
            }
            self.look_at_papers().await;
            tokio::time::sleep(Duration::from_secs(600)).await;
        }
    }

    /// fetches the model of meanings if it is not here, and works out what the documents are about
    pub(super) async fn mean_too(self: Arc<Self>) {
        let p = self.papers.clone();
        match tokio::task::spawn_blocking(move || p.learn_meanings()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => println!("the model of meanings is not here: {e}"),
            Err(e) => println!("the model of meanings is not here: {e}"),
        }
        // switched off meanwhile
        if !self.with(|d| d.settings.meanings) {
            self.papers.forget_meanings();
        }
    }

    pub(super) async fn look_at_papers(self: &Arc<Self>) {
        let (l, p) = (
            self.with(|d| d.settings.papers.clone()),
            self.papers.clone(),
        );
        let _ = tokio::task::spawn_blocking(move || p.look(&l)).await;
    }

    /// `word`: what it is about, in the languages of the documents; `file`: one of them
    pub(super) async fn in_papers(
        self: &Arc<Self>,
        room: &str,
        word: &str,
        file: &str,
        asked: &str,
    ) -> Result<String, String> {
        if self.with(|d| d.settings.papers.is_empty()) {
            return Err("belum ada folder dokumen. Pilih dulu di Atur > Dokumen saya".into());
        }
        self.look_at_papers().await;
        let names = self.papers.names();
        if names.is_empty() {
            return Err(
                "belum ada dokumen yang bisa dibaca di folder yang dipilih, atau masih dibaca"
                    .into(),
            );
        }
        let of = if file.is_empty() {
            vec![]
        } else {
            self.papers.named(file)
        };
        if !file.is_empty() && of.is_empty() {
            return Err(format!(
                "tidak ada dokumen bernama \"{file}\". Yang ada antara lain: {}",
                names
                    .iter()
                    .take(25)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        static WHOLE: OnceLock<Regex> = OnceLock::new();
        let whole = WHOLE
            .get_or_init(|| Regex::new(r"(?i)\b(?:rangkum|ringkas|ikhtisar|summar)\w*\b|\b(?:isi(?:nya)?|garis besar)\b").unwrap())
            .is_match(asked);
        if let Some(p) = of.first().filter(|_| whole || word.is_empty()) {
            return self.whole_paper(room, p).await;
        }
        let (papers, q) = (self.papers.clone(), format!("{word} {asked}"));
        let ctx = self.engine.state().ctx;
        // three letters are about one token: a third of the room is for this
        let n = ((ctx * 3).max(9000) / 3 / PIECE).clamp(3, 8);
        let l = tokio::task::spawn_blocking(move || {
            papers.search(
                &q,
                (!of.is_empty()).then_some(&of[..]),
                n,
                if of.is_empty() { 3 } else { n },
            )
        })
        .await
        .map_err(|e| e.to_string())?;
        if l.is_empty() {
            return Err(format!(
                "tidak ada yang cocok di {} dokumen. Coba kata lain, juga dalam bahasa Inggris",
                names.len()
            ));
        }
        let mut out = String::from("Potongan dokumen pemilik. Jawab hanya dari sini dan tulis nomornya, misalnya [1], di belakang kalimat yang memakainya. Kalau jawabannya tidak ada di sini, katakan tidak ketemu di dokumennya.\n");
        for (i, f) in l.iter().enumerate() {
            let page = if f.page > 0 {
                format!(", hal. {}", f.page)
            } else {
                String::new()
            };
            out.push_str(&format!("\n[{}] {}{page}:\n{}\n", i + 1, f.name, f.text));
        }
        Ok(out)
    }

    async fn whole_paper(self: &Arc<Self>, room: &str, p: &Paper) -> Result<String, String> {
        if !p.why.is_empty() {
            return Err(format!("{}: {}", p.name(), p.why));
        }
        let text = p.pages.join("\n\n");
        let (mind, _) = self.mind_for(room).await?;
        let most = if mind.local {
            (self.engine.state().ctx * 2).clamp(4000, 30_000)
        } else {
            60_000
        };
        let head = format!("[1] {}:\n", p.name());
        if text.chars().count() <= most / 2 {
            return Ok(format!("{head}{text}"));
        }
        let rules = RULES.replace("{nama}", &self.person());
        let all = super::news::parts(&text, most, usize::MAX);
        // a book: parts of it, from the beginning to the end
        let step = all.len().div_ceil(8).max(1);
        let mut out = head;
        let stop = self.stop_of(room);
        for (k, part) in all.iter().enumerate().step_by(step) {
            if stop.load(Ordering::SeqCst) {
                return Err("dihentikan".into());
            }
            let msgs = json!([{"role": "system", "content": rules}, {"role": "user", "content": format!("DOKUMEN: {} (bagian {} dari {})\n\n{part}", p.name(), k + 1, all.len())}]);
            let (m, s) = (mind.clone(), stop.clone());
            let r = tokio::task::spawn_blocking(move || {
                llm::fill(&m, msgs, "rangkuman", FORM, 600, &s)
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            match r {
                Ok((v, _)) => out.push_str(&format!(
                    "(bagian {} dari {}) {}\n",
                    k + 1,
                    all.len(),
                    v["isi"].as_str().unwrap_or("").trim()
                )),
                Err(e) => println!("a part of a document could not be made short: {e}"),
            }
        }
        if step > 1 {
            out.push_str(&format!(
                "(dokumennya panjang: {} dari {} bagian yang dibaca; katakan itu)\n",
                all.len().div_ceil(step),
                all.len()
            ));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) static COUNTS: Mutex<Option<f64>> = Mutex::new(None);

    /// How often is the answer among the first pieces? MAKNA holds makna2.bin and soal-*.json ({"pages": [..], "asked":
    /// [[question, page], ..]}, build/banding/soal.py).
    #[test]
    #[ignore]
    fn found_by_meaning() {
        let d = std::path::PathBuf::from(std::env::var("MAKNA").unwrap());
        let mut l: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|f| {
                f.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("soal-"))
            })
            .collect();
        l.sort();
        assert!(!l.is_empty());
        for f in l {
            let name = f.file_stem().unwrap().to_string_lossy().into_owned();
            let v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
            let isi = d.join(format!("isi-{name}"));
            std::fs::create_dir_all(&isi).unwrap();
            for (i, p) in v["pages"].as_array().unwrap().iter().enumerate() {
                std::fs::write(isi.join(format!("{i:04}.txt")), p.as_str().unwrap()).unwrap();
            }
            let p = Papers::new(d.join(format!("dokumen-{name}")));
            // makna2.bin stands beside that folder
            p.learn_meanings().unwrap();
            p.look(&[isi.to_string_lossy().into_owned()]);
            let asked = v["asked"].as_array().unwrap();
            for c in [0.0, 0.15, 0.3, 0.5, 0.75, 1.0, 1.5] {
                *COUNTS.lock().unwrap() = Some(c);
                let (mut first, mut five) = (0, 0);
                for a in asked {
                    let want = format!("{:04}.txt", a[1].as_u64().unwrap());
                    let l = p.search(a[0].as_str().unwrap(), None, 5, 3);
                    first += usize::from(l.first().is_some_and(|f| f.name == want));
                    five += usize::from(l.iter().any(|f| f.name == want));
                }
                let n = asked.len() as f64 / 100.0;
                println!(
                    "{name} ({} questions, {} pages) own {c}: first {:.1}%, among five {:.1}%",
                    asked.len(),
                    v["pages"].as_array().unwrap().len(),
                    first as f64 / n,
                    five as f64 / n
                );
            }
            *COUNTS.lock().unwrap() = None;
        }
    }

    #[test]
    fn letters_of_all_kinds() {
        // each of these stopped the whole program in 0.12.0
        for (a, b) in [
            ("ifnγ", "sitokin"),
            ("kadar", "ifnγ"),
            ("kafé", "kafein"),
            ("vesikel", "naïvé"),
        ] {
            assert!(!alike(a, b) && !alike(b, a), "{a} {b}");
        }
        assert!(alike("ifnγ", "ifnγ"));
        let page = "Kadar IFNγ, TGFβ, naïvé — “kafé” é². ".repeat(200);
        let l = cut(&page);
        assert!(l.len() > 5 && l.iter().all(|p| p.len() <= PIECE * 3 / 2 + 4));
        // the end of a piece begins the next one
        assert!(l
            .windows(2)
            .all(|w| w[0].contains(&w[1][..w[1].char_indices().nth(40).unwrap().0])));
        for w in [
            "γγγγγγγγ",
            "ééééééan",
            "nyaaaa",
            "mempunyai",
            "pengé",
            "disebutkannya",
        ] {
            assert!(!roots(w).is_empty());
        }
    }

    #[test]
    fn roots_of_words() {
        let same = |a: &str, b: &str| roots(a).iter().any(|x| roots(b).contains(x));
        for (a, b) in [
            ("meneliti", "penelitian"),
            ("menulis", "tulisan"),
            ("penggunaan", "digunakan"),
            ("mengobati", "pengobatan"),
            ("menyebabkan", "disebabkan"),
            ("pemeriksaan", "diperiksa"),
            ("mengukur", "ukuran"),
            ("penghantaran", "menghantarkan"),
            ("mempengaruhi", "pengaruh"),
            ("keterlambatan", "terlambat"),
            ("mengirim", "kiriman"),
            ("menembus", "penembusan"),
        ] {
            assert!(same(a, b), "{a} {b}");
        }
        for (a, b) in [
            ("terawat", "merawat"),
            ("beragam", "keragaman"),
            ("berenang", "renang"),
            ("terasa", "merasakan"),
            ("terapinya", "terapi"),
        ] {
            assert!(same(a, b), "{a} {b}");
        }
        assert!(terms("jangan sekarang, selama ini").is_empty());
        for (a, b) in [
            ("terapi", "menerapkan"),
            ("tangan", "setang"),
            ("seragam", "keragaman"),
            ("kepala", "pala"),
            ("makan", "makna"),
            ("beras", "keras"),
            ("sekolah", "kolam"),
            ("seluler", "seluruh"),
            ("beruang", "ruangan"),
            ("pengaruh", "taruhan"),
        ] {
            assert!(!same(a, b), "{a} {b}");
        }
    }

    /// wherever a sentence stands, it is given once, and nothing that only repeats it
    #[test]
    fn seams_are_given_once() {
        let d = std::env::temp_dir().join(format!("hs-sambungan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for n in 0..60 {
            let isi = d.join(format!("isi{n}"));
            std::fs::create_dir_all(&isi).unwrap();
            let fill = |n: usize| "Kalimat lain — tentang é. ".repeat(n);
            let page = format!(
                "{}Ukuran eksosom adalah 30 sampai 150 nm. {}Eksosom juga ada di darah.",
                fill(n),
                fill(90)
            );
            std::fs::write(isi.join("a.txt"), &page).unwrap();
            let p = Papers::new(d.join(format!("simpan{n}")));
            p.look(&[isi.to_string_lossy().into_owned()]);
            let l = p.search("ukuran eksosom", None, 8, 8);
            let n_of = |w: &str| l.iter().filter(|f| f.text.contains(w)).count();
            let one = "Ukuran eksosom adalah 30 sampai 150 nm.";
            assert_eq!((n_of(one), n_of("di darah")), (1, 1), "{n}: {l:?}");
            assert!(l.iter().all(|f| page.contains(&f.text)));
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn across_languages() {
        let d = std::env::temp_dir().join(format!("hs-lintas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("isi")).unwrap();
        std::fs::write(d.join("isi/a.txt"), "The cell is what this is about.").unwrap();
        std::fs::write(d.join("isi/b.txt"), "The drug is what this is about.").unwrap();
        std::fs::write(d.join("isi/c.txt"), "Obat yang ada di sini untuk itu.").unwrap();
        super::super::meaning::tests::tiny(&d);
        let p = Papers::new(d.join("dokumen"));
        let folders = [d.join("isi").to_string_lossy().into_owned()];
        p.look(&folders);
        let q = "apa itu sel?";
        assert!(p.search(q, None, 5, 3).is_empty());
        std::fs::write(d.join("makna.bin"), b"HSMAKNA1").unwrap();
        p.learn_meanings().unwrap();
        // the one from before goes when the new one works
        assert!(!d.join("makna.bin").exists());
        p.look(&folders);
        assert_eq!(p.search(q, None, 5, 3)[0].name, "a.txt");
        // the word itself, in the question's own language, is not pushed away
        assert!(p
            .search("obat yang mana?", None, 5, 3)
            .iter()
            .take(2)
            .any(|f| f.name == "c.txt"));
        assert_eq!(p.state()["sense"]["there"], true);
        // kept for another day, and gone with its paper
        let kept = |x: &str| {
            std::fs::read_dir(d.join("dokumen"))
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|y| y == x))
                .count()
        };
        assert_eq!((kept("json"), kept("makna")), (3, 3));
        p.look(&[]);
        p.look(&[]);
        assert_eq!((kept("json"), kept("makna")), (0, 0));
        p.look(&folders);
        p.forget_meanings();
        assert!(!d.join("makna2.bin").exists() && p.search(q, None, 5, 3).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn found_by_page() {
        let d = std::env::temp_dir().join(format!("hs-dokumen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("isi/kuliah")).unwrap();
        let far = "Pendahuluan tentang hal lain yang panjang sekali. ".repeat(40);
        let (_, _, pdf) = docs::make("pdf", "EV otak", &format!("# Vesikel ekstraseluler\n\n{far}\n\nUkuran eksosom adalah 30 sampai 150 nm menurut penelitian ini.")).unwrap();
        std::fs::write(d.join("isi/kuliah/EV otak.pdf"), pdf).unwrap();
        std::fs::write(
            d.join("isi/catatan.txt"),
            "Resep soto: kunyit, serai, ayam.",
        )
        .unwrap();
        std::fs::write(d.join("isi/~$kunci.docx"), "x").unwrap();
        std::fs::write(d.join("isi/rusak.pdf"), "bukan pdf").unwrap();
        let p = Papers::new(d.join("simpan"));
        let folders = [d.join("isi").to_string_lossy().into_owned()];
        p.look(&folders);
        assert_eq!(p.state()["files"], 2, "{}", p.state());
        assert_eq!(p.state()["bad"][0]["name"], "rusak.pdf");
        let l = p.search("berapa ukuran eksosom?", None, 5, 3);
        assert!(
            l[0].name == "EV otak.pdf" && l[0].text.contains("150 nm"),
            "{l:?}"
        );
        assert!(p.search("soto", None, 5, 3)[0].name == "catatan.txt");
        assert!(p.search("yang di mana", None, 5, 3).is_empty());
        assert_eq!(p.named("ev otak")[0].name(), "EV otak.pdf");
        assert!(p.named("tidak ada ini").is_empty());
        // another run has it from what was kept, and a file that is gone is gone
        let q = Papers::new(d.join("simpan"));
        std::fs::remove_file(d.join("isi/catatan.txt")).unwrap();
        q.look(&folders);
        assert_eq!(q.names(), ["EV otak.pdf"]);
        q.look(&[]);
        assert_eq!(std::fs::read_dir(d.join("simpan")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_is_about_them() {
        for q in [
            "menurut dokumen saya, berapa ukuran eksosom?",
            "rangkum jurnal exosome 2023.pdf",
            "di tesis saya metode apa yang dipakai?",
            "cari di folder kuliah tentang sawar darah otak",
            "rangkum makalah tentang TEM",
        ] {
            assert!(about_papers(q), "{q}");
        }
        for q in [
            "buatkan dokumen word tentang banjir",
            "ada file apa di grup kantor?",
            "siapa presiden sekarang?",
            "tesis itu apa?",
        ] {
            assert!(!about_papers(q), "{q}");
        }
        assert!(
            alike("vesikel", "vesikelnya")
                && alike("vesicles", "vesicle")
                && !alike("ekstra", "eksosom")
        );
    }

    #[test]
    fn where_it_stands() {
        let got = "Potongan\n\n[1] EV otak.pdf, hal. 3:\nisi\n\n[2] B.docx:\nisi [7] lain\n";
        let m = marks(got);
        assert_eq!(m.len(), 2);
        assert_eq!(
            under("Ukurannya 150 nm [1].", &m).unwrap(),
            "📄 [1] EV otak.pdf, hal. 3"
        );
        assert_eq!(
            under("Ukurannya 150 nm.", &m).unwrap(),
            "📄 EV otak.pdf, hal. 3 · B.docx"
        );
        assert_eq!(under("x", &[]), None);
        assert_eq!(tidy("satu ve-\nsikel\n\n\nbaru"), "satu vesikel\nbaru");
    }
}
