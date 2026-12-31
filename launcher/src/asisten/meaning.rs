//! What a text is about, as 256 numbers, so that an Indonesian question finds a page in English. The model is no network:
//! a list of a quarter of a million pieces of words, each with its numbers (blink-multilingual-64M by Minish Lab, MIT). A
//! text's numbers are the average of its pieces'. It is fetched once, when the person asks for it: one byte a number, read
//! from the disk piece by piece, so it takes little memory.
//!
//! Before it was potion-multilingual-128M, seven times the download: of 565 Indonesian questions (TyDi QA) 64 % had the
//! right one of 514 pages first, now 83 % (build/banding/makna.py).
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const DIM: usize = 256;
const FROM: &str = "https://huggingface.co/minishlab/blink-multilingual-64M-int8/resolve/6221f95907a4522e78e9e7663ec65bf86edcffa7/";
/// name, bytes, SHA-256
const FILES: [(&str, u64, &str); 2] = [
    (
        "tokenizer.json",
        11_647_800,
        "ef35c27d219591f17dede1e0c14f4c5b9ccf5240faad4b1bb24bcbf51470b97d",
    ),
    (
        "model.safetensors",
        64_000_088,
        "728507cfe6788644c6186c18d883c3804468cd14fa317d938a596c12b34df88d",
    ),
];
pub const SIZE: u64 = FILES[0].1 + FILES[1].1;
const MARK: &[u8; 8] = b"HSMAKNA2";
/// what was worked out with another model says nothing beside this one's numbers
pub const KIND: u64 = 2;
/// stands before a word that is looked for in the text as it is, before anything else (Chinese and Japanese ones)
const WHOLE: char = '\u{1}';
/// a longer word is cut there
const LONG: usize = 100;

pub struct Meaning {
    /// the pieces in the order of their letters: where each begins in `letters`
    starts: Vec<u32>,
    letters: Vec<u8>,
    /// which row of numbers is its own
    row: Vec<u32>,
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
        let head = numbers(&mut f, 3, u32::from_le_bytes).map_err(bad)?;
        let (n, long, rows) = (head[0] as usize, head[1] as usize, u64::from(head[2]));
        let from = 20 + n as u64 * 8 + 4 + long as u64;
        if &mark != MARK || whole != from + rows * DIM as u64 {
            return Err("filenya tidak utuh".into());
        }
        let row = numbers(&mut f, n, u32::from_le_bytes).map_err(bad)?;
        let starts = numbers(&mut f, n + 1, u32::from_le_bytes).map_err(bad)?;
        let mut letters = vec![0u8; long];
        f.read_exact(&mut letters).map_err(bad)?;
        Ok(Meaning {
            starts,
            letters,
            row,
            rows: Mutex::new(f.into_inner()),
            from,
        })
    }

    fn piece(&self, i: usize) -> &[u8] {
        &self.letters[self.starts[i] as usize..self.starts[i + 1] as usize]
    }

    /// the longest piece that `text` begins with, looked for behind `before`: how many bytes of it, and its row
    fn longest(&self, before: &str, text: &str) -> Option<(usize, u32)> {
        // all pieces that begin like the letters so far stand side by side: fewer with each letter
        let (mut lo, mut hi) = (0, self.row.len());
        let mut w = Vec::with_capacity(32);
        let mut narrow = |w: &[u8]| {
            let cmp = |k: usize| {
                let p = self.piece(k);
                p[..p.len().min(w.len())].cmp(w)
            };
            lo = first(lo, hi, |k| cmp(k).is_ge());
            hi = first(lo, hi, |k| cmp(k).is_gt());
            (lo < hi).then_some(lo)
        };
        if !before.is_empty() {
            w.extend(before.as_bytes());
            narrow(&w)?;
        }
        let mut best = None;
        for (i, c) in text.char_indices() {
            let to = i + c.len_utf8();
            w.extend(&text.as_bytes()[i..to]);
            let Some(k) = narrow(&w) else { break };
            if self.piece(k) == w {
                best = Some((to, self.row[k]));
            }
        }
        best
    }

    /// The rows of the pieces that a text is put together from, as the model's own tokenizer has them: from the left the
    /// longest that fits. A word that cannot be put together is left out as a whole.
    fn pieces(&self, text: &str) -> Vec<u32> {
        let mut out = vec![];
        // the words that count as they stand; what is between them goes the usual way
        let (mut at, mut from) = (0, 0);
        while let Some(c) = text[at..].chars().next() {
            let whole = (c as u32 >= 0x3040)
                .then(|| self.longest(WHOLE.encode_utf8(&mut [0; 4]), &text[at..]))
                .flatten();
            if let Some((long, row)) = whole {
                self.usual(&text[from..at], &mut out);
                out.push(row);
                at += long;
                from = at;
            } else {
                at += c.len_utf8();
            }
        }
        self.usual(&text[from..], &mut out);
        out
    }

    fn usual(&self, text: &str, out: &mut Vec<u32>) {
        for word in tidy(text).split(' ').filter(|w| !w.is_empty()) {
            let mut rest = word;
            while !rest.is_empty() {
                let cut = rest.char_indices().nth(LONG).map_or(rest.len(), |c| c.0);
                let (part, more) = rest.split_at(cut);
                rest = more;
                let (had, mut at) = (out.len(), 0);
                while at < part.len() {
                    let before = if at == 0 { "" } else { "##" };
                    let Some((long, row)) = self.longest(before, &part[at..]) else {
                        out.truncate(had);
                        break;
                    };
                    out.push(row);
                    at += long;
                }
            }
        }
    }

    /// what the text is about; nothing if no word of it is known
    pub fn of(&self, text: &str) -> Option<[f32; DIM]> {
        // each row is read once, however often its word stands there, and in the order of the file
        let mut l = self.pieces(text);
        l.sort_unstable();
        let mut sum = [0f32; DIM];
        let mut b = [0u8; DIM];
        {
            let mut f = self.rows.lock().unwrap();
            for same in l.chunk_by(|a, b| a == b) {
                let (r, times) = (same[0], same.len() as f32);
                f.seek(SeekFrom::Start(self.from + u64::from(r) * b.len() as u64))
                    .ok()?;
                f.read_exact(&mut b).ok()?;
                for (s, x) in sum.iter_mut().zip(&b) {
                    *s += f32::from(*x as i8) * times;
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

/// as the model's own tokenizer has it: small letters, signs and Chinese letters stand alone, one space between words
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    for c in text.chars() {
        if c.is_whitespace() {
            out.push(' ');
        } else if c.is_control() || unseen(c) {
        } else if alone(c) {
            out.extend([' ', c, ' ']);
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// letters that show nothing
fn unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{e000}'..='\u{f8ff}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{fffd}')
}

/// punctuation (Unicode's P, and all signs of ASCII), and Chinese letters
fn alone(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c, '¡' | '§' | '«' | '¶' | '·' | '»' | '¿' | '\u{37e}' | '\u{387}' | '\u{55a}'..='\u{55f}' | '\u{589}' | '\u{58a}'
            | '\u{5be}' | '\u{5c0}' | '\u{5c3}' | '\u{5f3}' | '\u{5f4}' | '\u{60c}' | '\u{60d}' | '\u{61b}' | '\u{61d}'..='\u{61f}'
            | '\u{66a}'..='\u{66d}' | '\u{6d4}' | '\u{964}' | '\u{965}' | '\u{970}' | '\u{e4f}' | '\u{e5a}' | '\u{e5b}'
            | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{2043}' | '\u{2045}'..='\u{2051}' | '\u{2053}'..='\u{205e}'
            | '\u{207d}' | '\u{207e}' | '\u{208d}' | '\u{208e}' | '\u{2308}'..='\u{230b}' | '\u{2329}' | '\u{232a}'
            | '\u{2768}'..='\u{2775}' | '\u{27e6}'..='\u{27ef}' | '\u{2e00}'..='\u{2e2e}' | '\u{2e30}'..='\u{2e4f}'
            | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301f}' | '\u{3030}' | '\u{303d}'
            | '\u{30a0}' | '\u{30fb}' | '\u{fe10}'..='\u{fe19}' | '\u{fe30}'..='\u{fe52}' | '\u{fe54}'..='\u{fe61}'
            | '\u{ff01}'..='\u{ff03}' | '\u{ff05}'..='\u{ff0a}' | '\u{ff0c}'..='\u{ff0f}' | '\u{ff1a}' | '\u{ff1b}' | '\u{ff1f}'
            | '\u{ff20}' | '\u{ff3b}'..='\u{ff3d}' | '\u{ff3f}' | '\u{ff5b}' | '\u{ff5d}' | '\u{ff5f}'..='\u{ff65}'
            | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{2ceaf}'
            | '\u{2f800}'..='\u{2fa1f}')
}

/// From the model's own files to the one that is used here
fn make(dir: &Path, to: &Path) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Words {
        vocab: std::collections::HashMap<String, u32>,
    }
    #[derive(Deserialize)]
    struct Whole {
        id: u32,
        content: String,
    }
    #[derive(Deserialize)]
    struct Tokenizer {
        model: Words,
        #[serde(default)]
        added_tokens: Vec<Whole>,
    }
    let bad = |e: std::io::Error| e.to_string();
    let t: Tokenizer = serde_json::from_reader(BufReader::new(
        File::open(dir.join(FILES[0].0)).map_err(bad)?,
    ))
    .map_err(|e| e.to_string())?;
    // these stand for nothing
    let none = |w: &str| ["[PAD]", "[UNK]"].contains(&w);
    let whole = t.added_tokens.into_iter();
    let whole = whole
        .filter(|w| !none(&w.content))
        .map(|w| (format!("{WHOLE}{}", w.content), w.id));
    let words = t.model.vocab.into_iter().filter(|w| !none(&w.0));
    let mut l: Vec<(String, u32)> = words.chain(whole).collect();
    l.sort_unstable();
    let mut f = BufReader::with_capacity(1 << 20, File::open(dir.join(FILES[1].0)).map_err(bad)?);
    let mut head = [0u8; 8];
    f.read_exact(&mut head).map_err(bad)?;
    let mut about = vec![0u8; u64::from_le_bytes(head).min(1 << 20) as usize];
    f.read_exact(&mut about).map_err(bad)?;
    let about: serde_json::Value = serde_json::from_slice(&about).map_err(|e| e.to_string())?;
    let e = &about["embeddings"];
    let rows = e["shape"][0].as_u64().unwrap_or(0);
    if e["dtype"] != "I8"
        || e["shape"][1] != DIM
        || e["data_offsets"][0] != 0
        || l.iter().any(|w| u64::from(w.1) >= rows)
    {
        return Err("bentuk modelnya lain dari yang dikenal".into());
    }
    let part = to.with_extension("tmp");
    let mut o = BufWriter::with_capacity(1 << 20, File::create(&part).map_err(bad)?);
    let long: usize = l.iter().map(|x| x.0.len()).sum();
    let mut put = |b: &[u8]| o.write_all(b).map_err(bad);
    put(MARK)?;
    put(&(l.len() as u32).to_le_bytes())?;
    put(&(long as u32).to_le_bytes())?;
    put(&(rows as u32).to_le_bytes())?;
    for x in &l {
        put(&x.1.to_le_bytes())?;
    }
    let mut at = 0u32;
    put(&at.to_le_bytes())?;
    for x in &l {
        at += x.0.len() as u32;
        put(&at.to_le_bytes())?;
    }
    for x in &l {
        put(x.0.as_bytes())?;
    }
    let n = std::io::copy(&mut f.take(rows * DIM as u64), &mut o).map_err(bad)?;
    if n != rows * DIM as u64 {
        return Err("filenya tidak utuh".into());
    }
    o.flush().map_err(bad)?;
    drop(o);
    fs::rename(&part, to).map_err(bad)
}

/// Brings the model onto this PC. Blocks, for minutes; `got` hears how many bytes are there, and says whether to go on.
pub fn fetch(to: &Path, got: &dyn Fn(u64) -> bool) -> Result<(), String> {
    let dir: PathBuf = to.with_extension("unduh");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if crate::util::free_disk(&dir).is_some_and(|f| f < 500_000_000) {
        return Err("ruang disk kurang: perlu sekitar 500 MB kosong selama mengunduh".into());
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

    /// a small model of a few words, in the form of the real one
    pub fn tiny(dir: &Path) -> PathBuf {
        let words = [
            ("[PAD]", 0),
            ("[UNK]", 0),
            ("?", 3),
            ("sel", 1),
            ("cell", 1),
            ("obat", 2),
            ("drug", 2),
            ("##s", 3),
            ("ce", 3),
            ("細", 3),
            ("細胞", 1),
        ];
        let d = dir.join("resmi");
        fs::create_dir_all(&d).unwrap();
        let vocab: std::collections::HashMap<_, _> =
            words.iter().zip(0..).map(|(w, i)| (w.0, i)).collect();
        let added = [(0, "[PAD]"), (1, "[UNK]"), (10, "細胞")]
            .map(|(id, w)| serde_json::json!({"id": id, "content": w}));
        fs::write(
            d.join("tokenizer.json"),
            serde_json::json!({"model": {"type": "WordPiece", "vocab": vocab}, "added_tokens": added}).to_string(),
        )
        .unwrap();
        let head = serde_json::json!({"embeddings": {"dtype": "I8", "shape": [words.len(), DIM], "data_offsets": [0, words.len() * DIM]}}).to_string();
        let mut b = (head.len() as u64).to_le_bytes().to_vec();
        b.extend(head.as_bytes());
        for w in words {
            b.extend((0..DIM).map(|i| match (i == w.1, w.1) {
                (true, 3) => 1u8,
                (true, _) => 100,
                _ => 0,
            }));
        }
        fs::write(d.join("model.safetensors"), b).unwrap();
        let to = dir.join("makna2.bin");
        make(&d, &to).unwrap();
        to
    }

    #[test]
    fn two_languages() {
        let d = std::env::temp_dir().join(format!("hs-makna-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let m = Meaning::open(&tiny(&d)).unwrap();
        // the longest pieces, a word that no pieces make, and nothing at all
        assert_eq!(m.pieces("Cells SEL?"), [4, 7, 3, 2]);
        assert_eq!(m.pieces("selγ sel"), [3]);
        assert_eq!(m.pieces("sel細胞細 細"), [3, 10, 9, 9]);
        assert_eq!(m.pieces(&"s".repeat(300)), [0u32; 0]);
        let l = |t| tidy(t).split_whitespace().collect::<Vec<_>>().join("|");
        assert_eq!(l("  IFNγ/x\n(BB\u{ad}B) ½–İ"), "ifnγ|/|x|(|bbb|)|½|–|i̇");
        assert!(m.of("").is_none() && m.of("γγ").is_none());
        let q = m.of("sel").unwrap();
        assert!(near(&q, &m.small("cell")) > 0.99 && near(&q, &m.small("drug")) < 0.1);
        fs::write(d.join("rusak.bin"), b"HSMAKNA2xxxxxxxxxxxxxxxxxxxxxxxxx").unwrap();
        assert!(Meaning::open(&d.join("rusak.bin")).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    /// MAKNA=<folder>: fetches the real one there, and compares the pieces and numbers with those of the original program
    /// (build/banding/makna.py)
    #[test]
    #[ignore]
    fn as_the_original() {
        let file = Path::new(&std::env::var("MAKNA").unwrap()).join("makna2.bin");
        fetch(&file, &|_| true).unwrap();
        let m = Meaning::open(&file).unwrap();
        let mut bad = 0;
        for (t, ids, v) in [
            (
                "Berapa ukuran eksosom pada penelitian ini?",
                vec![
                    50432u32, 64310, 31556, 32374, 18837, 28132, 78802, 27253, 32,
                ],
                [0.05108, -0.03321, 0.04342],
            ),
            (
                "The extracellular vesicles crossed the blood–brain barrier (BBB) at 37 °C.",
                vec![
                    25719, 121722, 172672, 150757, 53043, 108126, 25719, 38225, 3308, 46110, 98851,
                    9, 157834, 10, 25802, 27983, 33140, 15,
                ],
                [0.0212, -0.09478, -0.0424],
            ),
            (
                "IFNγ dan TGF-β1 meningkat 2,5× — ﬁbroblas CaCO₃ naïve",
                vec![
                    26923, 18776, 19396, 26137, 49105, 18892, 14, 476, 18850, 52779, 19, 13, 22,
                    19273, 3309, 17352, 39259, 206784, 55339, 18741, 23382, 25812, 21116, 26071,
                ],
                [-0.01531, 0.01148, -0.04083],
            ),
            (
                "kafé ＡＢＣ １２３ ½ ™ é",
                vec![
                    52744, 18777, 17561, 21766, 22047, 17539, 21325, 21723, 97, 3415, 111,
                ],
                [0.10801, 0.05952, -0.04188],
            ),
            (
                "細胞外小胞 です。",
                vec![220782, 6430, 6797, 11437, 30751, 4276],
                [0.07872, 0.10044, -0.01086],
            ),
            (
                "İstanbul ΣΑΣ Straße don't a\u{ad}b x\u{200b}y 😀 안녕",
                vec![
                    40956, 48583, 19433, 80700, 26835, 8, 59, 25965, 149342, 18420, 16509, 20458,
                ],
                [-0.02621, 0.00308, 0.04317],
            ),
        ] {
            let got = m.pieces(t);
            let of = m.of(t).unwrap();
            let far = of
                .iter()
                .zip(v)
                .map(|(a, b): (&f32, f64)| (f64::from(*a) - b).abs())
                .fold(0.0, f64::max);
            let same = got == ids && far < 0.001;
            println!(
                "ASLI {} {far:.4} {t} {got:?}",
                if same { "sama" } else { "BEDA" }
            );
            bad += u32::from(!same);
        }
        assert_eq!(bad, 0);
    }
}
