//! What a text is about, as 256 numbers, so that an Indonesian question finds a page in English. The model is no network:
//! a list of half a million pieces of words, each with its numbers (potion-multilingual-128M by Minish Lab, MIT, made from
//! BAAI/bge-m3). A text's numbers are the average of its pieces'. It is fetched once, when the person asks for it, and
//! kept here a quarter of its size: one byte a number, read from the disk piece by piece, so it takes little memory.
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

pub const DIM: usize = 256;
const FROM: &str = "https://huggingface.co/minishlab/potion-multilingual-128M/resolve/73908c3438cf03b6a01bcb9611d62b23d0726f08/";
/// name, bytes, SHA-256
const FILES: [(&str, u64, &str); 2] = [
    (
        "tokenizer.json",
        18_616_131,
        "19f1909063da3cfe3bd83a782381f040dccea475f4816de11116444a73e1b6a1",
    ),
    (
        "model.safetensors",
        512_361_560,
        "14b5eb39cb4ce5666da8ad1f3dc6be4346e9b2d601c073302fa0a31bf7943397",
    ),
];
pub const SIZE: u64 = FILES[0].1 + FILES[1].1;
const MARK: &[u8; 8] = b"HSMAKNA1";

pub struct Meaning {
    /// the pieces in the order of their letters: where each begins in `letters`
    starts: Vec<u32>,
    letters: Vec<u8>,
    /// how likely each is, and which row of numbers is its own
    likely: Vec<f32>,
    row: Vec<u32>,
    least: f32,
    rows: Mutex<File>,
    /// where the rows begin in the file
    from: u64,
}

fn numbers<const N: usize, T>(
    f: &mut impl Read,
    n: usize,
    of: fn([u8; N]) -> T,
) -> std::io::Result<Vec<T>> {
    let mut b = vec![0u8; n * N];
    f.read_exact(&mut b)?;
    Ok(b.chunks_exact(N)
        .map(|c| of(c.try_into().expect("N bytes")))
        .collect())
}

impl Meaning {
    pub fn open(file: &Path) -> Result<Meaning, String> {
        let bad = |e: std::io::Error| e.to_string();
        let whole = fs::metadata(file).map_err(bad)?.len();
        let mut f = BufReader::new(File::open(file).map_err(bad)?);
        let mut mark = [0u8; 8];
        f.read_exact(&mut mark).map_err(bad)?;
        let head = numbers(&mut f, 2, u32::from_le_bytes).map_err(bad)?;
        let (n, long) = (head[0] as usize, head[1] as usize);
        let from = 16 + n as u64 * 12 + 4 + long as u64;
        if &mark != MARK || whole != from + n as u64 * (DIM as u64 + 4) {
            return Err("filenya tidak utuh".into());
        }
        let likely = numbers(&mut f, n, f32::from_le_bytes).map_err(bad)?;
        let row = numbers(&mut f, n, u32::from_le_bytes).map_err(bad)?;
        let starts = numbers(&mut f, n + 1, u32::from_le_bytes).map_err(bad)?;
        let mut letters = vec![0u8; long];
        f.read_exact(&mut letters).map_err(bad)?;
        let least = likely.iter().copied().fold(0.0, f32::min);
        Ok(Meaning {
            starts,
            letters,
            likely,
            row,
            least,
            rows: Mutex::new(f.into_inner()),
            from,
        })
    }

    fn piece(&self, i: usize) -> &[u8] {
        &self.letters[self.starts[i] as usize..self.starts[i + 1] as usize]
    }

    /// the likeliest way to put the text together from the pieces: their rows. What no piece has is left out.
    fn pieces(&self, text: &str) -> Vec<u32> {
        let t = tidy(text);
        let b = t.as_bytes();
        // for each place: the best way there, where its last piece begins, and that piece's row
        let mut best: Vec<(f32, usize, Option<u32>)> = vec![(f32::MIN, 0, None); b.len() + 1];
        best[0].0 = 0.0;
        for (at, c) in t.char_indices() {
            let so_far = best[at].0;
            if so_far == f32::MIN {
                continue;
            }
            // all pieces that begin like the letters from here on stand side by side: fewer with each letter
            let (mut lo, mut hi) = (0, self.row.len());
            let mut alone = false;
            for (i, c) in t[at..].char_indices() {
                let to = at + i + c.len_utf8();
                let w = &b[at..to];
                let cmp = |k: usize| {
                    let p = self.piece(k);
                    p[..p.len().min(w.len())].cmp(w)
                };
                lo = first(lo, hi, |k| cmp(k).is_ge());
                hi = first(lo, hi, |k| cmp(k).is_gt());
                if lo == hi {
                    break;
                }
                if self.piece(lo) == w {
                    alone |= i == 0;
                    let s = so_far + self.likely[lo];
                    if s > best[to].0 {
                        best[to] = (s, at, Some(self.row[lo]));
                    }
                }
            }
            let next = at + c.len_utf8();
            let s = so_far + self.least - 10.0;
            if !alone && s > best[next].0 {
                best[next] = (s, at, None);
            }
        }
        let (mut out, mut at) = (vec![], b.len());
        while at > 0 {
            out.extend(best[at].2);
            at = best[at].1;
        }
        out.reverse();
        out
    }

    /// what the text is about; nothing if no word of it is known
    pub fn of(&self, text: &str) -> Option<[f32; DIM]> {
        let l = self.pieces(text);
        let mut sum = [0f32; DIM];
        let mut b = [0u8; DIM + 4];
        {
            let mut f = self.rows.lock().unwrap();
            for r in &l {
                f.seek(SeekFrom::Start(self.from + u64::from(*r) * b.len() as u64))
                    .ok()?;
                f.read_exact(&mut b).ok()?;
                let by = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                for (s, x) in sum.iter_mut().zip(&b[4..]) {
                    *s += f32::from(*x as i8) * by;
                }
            }
        }
        let long = sum.iter().map(|x| x * x).sum::<f32>().sqrt();
        (long > 1e-6).then(|| sum.map(|x| x / long))
    }

    /// the same in one byte a number, to be kept for each piece of a document
    pub fn small(&self, text: &str) -> [i8; DIM] {
        self.of(text)
            .map_or([0; DIM], |v| v.map(|x| (x * 127.0).round() as i8))
    }
}

pub fn near(a: &[f32; DIM], b: &[i8]) -> f32 {
    let (mut s, mut long) = (0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        let y = f32::from(*y);
        s += x * y;
        long += y * y;
    }
    s / long.sqrt().max(1.0)
}

/// the first of lo..hi for which it holds (it holds for all after it)
fn first(mut lo: usize, mut hi: usize, holds: impl Fn(usize) -> bool) -> usize {
    while lo < hi {
        let m = (lo + hi) / 2;
        if holds(m) {
            hi = m;
        } else {
            lo = m + 1;
        }
    }
    lo
}

/// as the model's own tokenizer has it: signs stand alone, one space between words, "▁" for a space and before all
fn tidy(text: &str) -> String {
    let mut spaced = String::with_capacity(text.len() * 2);
    for c in text.nfkc() {
        if c.is_ascii_punctuation() {
            spaced.extend([' ', c, ' ']);
        } else if c.is_control() {
            spaced.push(' ');
        } else if !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{feff}') {
            spaced.push(c);
        }
    }
    spaced.split_whitespace().map(|w| format!("▁{w}")).collect()
}

/// From the model's own files to the one that is used here
fn make(dir: &Path, to: &Path) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Words {
        vocab: Vec<(String, f64)>,
    }
    #[derive(Deserialize)]
    struct Tokenizer {
        model: Words,
    }
    let bad = |e: std::io::Error| e.to_string();
    let t: Tokenizer = serde_json::from_reader(BufReader::new(
        File::open(dir.join(FILES[0].0)).map_err(bad)?,
    ))
    .map_err(|e| e.to_string())?;
    // the first two stand for nothing
    let mut l: Vec<(&[u8], f64, u32)> = (0u32..)
        .zip(&t.model.vocab)
        .map(|(i, (w, s))| (if i < 2 { &b""[..] } else { w.as_bytes() }, *s, i))
        .collect();
    l.sort_unstable_by_key(|x| (x.0, x.2));
    let n = l.len();
    let mut f = BufReader::with_capacity(1 << 20, File::open(dir.join(FILES[1].0)).map_err(bad)?);
    let mut head = [0u8; 8];
    f.read_exact(&mut head).map_err(bad)?;
    let mut about = vec![0u8; u64::from_le_bytes(head).min(1 << 20) as usize];
    f.read_exact(&mut about).map_err(bad)?;
    let about: serde_json::Value = serde_json::from_slice(&about).map_err(|e| e.to_string())?;
    let e = &about["embeddings"];
    if e["dtype"] != "F32" || e["shape"] != serde_json::json!([n, DIM]) || e["data_offsets"][0] != 0
    {
        return Err("bentuk modelnya lain dari yang dikenal".into());
    }
    let part = to.with_extension("tmp");
    let mut o = BufWriter::with_capacity(1 << 20, File::create(&part).map_err(bad)?);
    let long: usize = l.iter().map(|x| x.0.len()).sum();
    let mut put = |b: &[u8]| o.write_all(b).map_err(bad);
    put(MARK)?;
    put(&(n as u32).to_le_bytes())?;
    put(&(long as u32).to_le_bytes())?;
    for x in &l {
        put(&(x.1 as f32).to_le_bytes())?;
    }
    for x in &l {
        put(&x.2.to_le_bytes())?;
    }
    let mut at = 0u32;
    put(&at.to_le_bytes())?;
    for x in &l {
        at += x.0.len() as u32;
        put(&at.to_le_bytes())?;
    }
    for x in &l {
        put(x.0)?;
    }
    let mut row = [0u8; DIM * 4];
    for _ in 0..n {
        f.read_exact(&mut row).map_err(bad)?;
        let mut v = [0f32; DIM];
        for (x, c) in v.iter_mut().zip(row.chunks_exact(4)) {
            *x = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        }
        let by = v.iter().fold(0f32, |m, x| m.max(x.abs())).max(1e-9) / 127.0;
        put(&by.to_le_bytes())?;
        put(&v.map(|x| (x / by).round() as i8 as u8))?;
    }
    o.flush().map_err(bad)?;
    drop(o);
    fs::rename(&part, to).map_err(bad)
}

/// Brings the model onto this PC. Blocks, for minutes; `got` hears how many bytes are there, and says whether to go on.
pub fn fetch(to: &Path, got: &dyn Fn(u64) -> bool) -> Result<(), String> {
    let dir: PathBuf = to.with_extension("unduh");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if crate::util::free_disk(&dir).is_some_and(|f| f < 3_000_000_000) {
        return Err("ruang disk kurang: perlu sekitar 3 GB kosong selama mengunduh".into());
    }
    let mut before = 0;
    for (name, size, sum) in FILES {
        let file = dir.join(name);
        let mut tries = 0u64;
        loop {
            let have = fs::metadata(&file).map_or(0, |m| m.len());
            if !got(before + have) {
                return Err("dihentikan".into());
            }
            if have >= size {
                break;
            }
            let r = more(&format!("{FROM}{name}"), &file, have, &|n| got(before + n));
            let now = fs::metadata(&file).map_or(0, |m| m.len());
            tries = if now > have { 0 } else { tries + 1 };
            if let Err(e) = r {
                if e == "dihentikan" || tries > 8 {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_secs(2 * tries + 1));
            }
        }
        let mut h = Sha256::new();
        std::io::copy(&mut File::open(&file).map_err(|e| e.to_string())?, &mut h)
            .map_err(|e| e.to_string())?;
        let is: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if is != sum {
            let _ = fs::remove_file(&file);
            return Err("unduhannya rusak; coba lagi".into());
        }
        before += size;
    }
    make(&dir, to)?;
    let _ = fs::remove_dir_all(&dir);
    Meaning::open(to).map(|_| ())
}

fn more(url: &str, file: &Path, have: u64, got: &dyn Fn(u64) -> bool) -> Result<(), String> {
    let r = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .try_proxy_from_env(true)
        .build()
        .get(url)
        .set("user-agent", "HomeSuite")
        .set("range", &format!("bytes={have}-"))
        .call()
        .map_err(|e| e.to_string())?;
    let anew = r.status() != 206;
    let mut f = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!anew)
        .truncate(anew)
        .open(file)
        .map_err(|e| e.to_string())?;
    let mut now = if anew { 0 } else { have };
    let (mut from, mut b) = (r.into_reader(), vec![0u8; 1 << 18]);
    loop {
        let n = from.read(&mut b).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        f.write_all(&b[..n]).map_err(|e| e.to_string())?;
        now += n as u64;
        if !got(now) {
            return Err("dihentikan".into());
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// a small model of five words, in the form of the real one
    pub fn tiny(dir: &Path) -> PathBuf {
        let words = [
            ("[PAD]", 0.0, 0),
            ("[UNK]", 0.0, 0),
            ("▁", -4.0, 3),
            ("▁sel", -6.0, 1),
            ("▁cell", -6.0, 1),
            ("▁obat", -6.0, 2),
            ("▁drug", -6.0, 2),
            ("s", -5.0, 3),
            ("▁ce", -5.5, 3),
        ];
        let d = dir.join("resmi");
        fs::create_dir_all(&d).unwrap();
        let vocab: Vec<_> = words.iter().map(|w| (w.0, w.1)).collect();
        fs::write(
            d.join("tokenizer.json"),
            serde_json::json!({"model": {"type": "Unigram", "vocab": vocab}}).to_string(),
        )
        .unwrap();
        let head = serde_json::json!({"embeddings": {"dtype": "F32", "shape": [words.len(), DIM], "data_offsets": [0, words.len() * DIM * 4]}}).to_string();
        let mut b = (head.len() as u64).to_le_bytes().to_vec();
        b.extend(head.as_bytes());
        for w in words {
            for i in 0..DIM {
                let x: f32 = if i == w.2 { 1.0 } else { 0.0 };
                b.extend((if w.2 == 3 { x * 0.01 } else { x }).to_le_bytes());
            }
        }
        fs::write(d.join("model.safetensors"), b).unwrap();
        let to = dir.join("makna.bin");
        make(&d, &to).unwrap();
        to
    }

    #[test]
    fn two_languages() {
        let d = std::env::temp_dir().join(format!("hs-makna-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let m = Meaning::open(&tiny(&d)).unwrap();
        // the likeliest pieces, a letter that no piece has, and nothing at all
        assert_eq!(m.pieces("cells sel"), [4, 7, 3]);
        assert_eq!(m.pieces("sel γ"), [3, 2]);
        assert_eq!(tidy("  IFNγ/ﬁbro\n(BBB) ½"), "▁IFNγ▁/▁fibro▁(▁BBB▁)▁1⁄2");
        assert!(m.of("").is_none() && m.of("γγ").is_some());
        let q = m.of("sel").unwrap();
        assert!(near(&q, &m.small("cell")) > 0.99 && near(&q, &m.small("drug")) < 0.1);
        fs::write(d.join("rusak.bin"), b"HSMAKNA1xxxxxxxxxxxxxxxxxxxxxxxxx").unwrap();
        assert!(Meaning::open(&d.join("rusak.bin")).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    /// MAKNA=<makna.bin>: the pieces and numbers of the model's own program (model2vec)
    #[test]
    #[ignore]
    fn as_the_original() {
        let m = Meaning::open(Path::new(&std::env::var("MAKNA").unwrap())).unwrap();
        for (t, ids, v) in [
            (
                "Berapa ukuran eksosom pada penelitian ini?",
                vec![200294u32, 50349, 11267, 230, 304, 841, 63579, 483, 703],
                [-0.11075, 0.10226, 0.14757],
            ),
            (
                "The extracellular vesicles crossed the blood–brain barrier (BBB) at 37 °C.",
                vec![
                    579, 4171, 8967, 120085, 35880, 66693, 281501, 68, 59712, 1102, 2842, 71,
                    125859, 13, 333, 22310, 1386, 97, 4667, 16205, 439, 4, 3,
                ],
                [-0.20038, -0.1937, 0.08301],
            ),
            (
                "IFNγ dan TGF-β1 meningkat 2,5× — ﬁbroblas CaCO₃ naïve",
                vec![
                    55447, 837, 4800, 121, 382, 79033, 18, 9267, 416, 72318, 114, 4, 2, 188, 17674,
                    290, 139938, 67299, 2039, 9686, 361, 22, 9390, 270,
                ],
                [-0.23898, -0.1242, -0.10797],
            ),
            (
                "kafé ＡＢＣ １２３ ½ ™ é",
                vec![303861, 47455, 37636, 78658, 50521, 391],
                [-0.07473, -0.07728, 0.10404],
            ),
            (
                "細胞外小胞",
                vec![4, 73438, 1996, 1126, 186631],
                [-0.10679, -0.14907, 0.00722],
            ),
        ] {
            let got = m.pieces(t);
            let of = m.of(t).unwrap();
            let far = of
                .iter()
                .zip(v)
                .map(|(a, b): (&f32, f64)| (f64::from(*a) - b).abs())
                .fold(0.0, f64::max);
            println!(
                "ASLI {} {far:.4} {t}",
                if got == ids && far < 0.01 {
                    "sama"
                } else {
                    "BEDA"
                }
            );
            assert!(got == ids && far < 0.01, "{got:?}");
        }
    }
}
