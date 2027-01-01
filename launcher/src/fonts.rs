//! Office's large fonts (Korean, Japanese, handwritten Chinese, ...): 125 MB that hardly any document asks for. They are not in
//! the package. The one that a document does ask for is fetched once from our release and kept in the data folder, where updates
//! leave it. `fonts-far.json` and `office-fonts.bin` are made by far_fonts in build/build.py.
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::say;

const AT: &str = "https://github.com/VCoklat/homesuite-windows-server/releases";

#[derive(Default, serde::Deserialize)]
struct Known {
    /// stands in for one that cannot be fetched now
    near: String,
    /// name -> where it begins in the large file, how long it is, its SHA-256
    fonts: HashMap<String, (u64, u64, String)>,
}

pub struct Far {
    /// where they are kept
    dir: PathBuf,
    known: Known,
    /// one at a time; when it last failed
    one: Mutex<Option<Instant>>,
}

impl Far {
    pub fn new(office: &Path, data: &Path) -> Far {
        let known: Known = fs::read(office.join("fonts-far.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Far {
            dir: data.join("office-fonts"),
            known,
            one: Mutex::new(None),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.known.fonts.contains_key(name)
    }

    pub fn near(&self) -> &str {
        &self.known.near
    }

    /// The font, packed with brotli. Blocks while it is fetched.
    pub fn get(&self, name: &str) -> Result<PathBuf, String> {
        let (at, size, sum) = self.known.fonts.get(name).ok_or("no such font")?;
        let to = self
            .dir
            .join(format!("{}.br", sum.get(..32).unwrap_or(sum)));
        if to.is_file() {
            return Ok(to);
        }
        // several at once ask for the same one
        let mut failed = self.one.lock().unwrap_or_else(|e| e.into_inner());
        if to.is_file() {
            return Ok(to);
        }
        // (without internet, each of the editor's questions would wait for the same answer)
        if failed.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return Err("no internet a moment ago".into());
        }
        *failed = Some(Instant::now());
        say!("office", "fetching a font ({} KB)", size >> 10);
        let b = match std::env::var("OFFICE_FONTS_FROM") {
            // (a file: for the tests)
            Ok(f) => piece(Path::new(&f), *at, *size),
            Err(_) => fetched(
                &format!("{AT}/download/v{}/office-fonts.bin", crate::util::VERSION),
                *at,
                *size,
            )
            .or_else(|_| {
                fetched(
                    &format!("{AT}/latest/download/office-fonts.bin"),
                    *at,
                    *size,
                )
            }),
        }
        .inspect_err(|e| say!("office", "the font did not come: {e}"))?;
        if crate::update::hex(&Sha256::digest(&b)) != *sum {
            return Err("the font came damaged".into());
        }
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let tmp = to.with_extension("part");
        fs::write(&tmp, &b).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
        *failed = None;
        Ok(to)
    }
}

fn piece(f: &Path, at: u64, size: u64) -> Result<Vec<u8>, String> {
    let mut f = fs::File::open(f).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let mut b = vec![];
    f.take(size)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    Ok(b)
}

/// these bytes of the file, and no others; a line that breaks is carried on from there
fn fetched(url: &str, at: u64, size: u64) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .build();
    let mut b: Vec<u8> = vec![];
    let mut why = String::new();
    for _ in 0..4 {
        let from = at + b.len() as u64;
        let r = agent
            .get(url)
            .set("User-Agent", "homesuite")
            .set("Accept-Encoding", "identity")
            .set("Range", &format!("bytes={from}-{}", at + size - 1))
            .call()
            .map_err(|e| e.to_string())?;
        if r.status() != 206 {
            return Err(format!("the server answers {}", r.status()));
        }
        let left = size - b.len() as u64;
        if let Err(e) = r.into_reader().take(left).read_to_end(&mut b) {
            why = e.to_string();
        }
        if b.len() as u64 == size {
            return Ok(b);
        }
    }
    Err(format!("the line broke off {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_font_is_fetched_once() {
        // a server that gives the asked bytes, and breaks off the first time
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", l.local_addr().unwrap());
        let whole: Vec<u8> = (0..5000u32).map(|n| (n % 251) as u8).collect();
        let w = whole.clone();
        std::thread::spawn(move || {
            for (n, s) in l.incoming().enumerate() {
                let mut s = s.unwrap();
                let mut q = vec![0; 2000];
                let k = s.read(&mut q).unwrap();
                let q = String::from_utf8_lossy(&q[..k]).to_lowercase();
                let r = q.split("bytes=").nth(1).unwrap().lines().next().unwrap();
                let (a, z) = r.trim().split_once('-').unwrap();
                let b = &w[a.parse().unwrap()..=z.parse().unwrap()];
                let _ = write!(
                    s,
                    "HTTP/1.1 206 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    b.len()
                );
                let _ = s.write_all(if n == 0 { &b[..b.len() / 2] } else { b });
            }
        });
        assert_eq!(fetched(&url, 1000, 3000).unwrap(), &whole[1000..4000]);

        let d = std::env::temp_dir().join(format!("hs-fonts-{}", std::process::id()));
        let (office, data) = (d.join("office"), d.join("data"));
        fs::create_dir_all(&office).unwrap();
        let sum = crate::update::hex(&Sha256::digest(&whole[10..30]));
        let other = "0".repeat(64);
        fs::write(
            office.join("fonts-far.json"),
            format!("{{\"near\":\"2\",\"fonts\":{{\"103\":[10,20,\"{sum}\"],\"7\":[10,20,\"{other}\"]}}}}"),
        )
        .unwrap();
        fs::write(d.join("all.bin"), &whole).unwrap();
        std::env::set_var("OFFICE_FONTS_FROM", d.join("all.bin"));
        let f = Far::new(&office, &data);
        assert!(f.has("103") && !f.has("104") && !f.has("../103"));
        let p = f.get("103").unwrap();
        assert_eq!(fs::read(&p).unwrap(), &whole[10..30]);
        assert_eq!(f.near(), "2");
        assert!(f.get("7").is_err());
        // kept: nothing is asked for again
        fs::remove_file(d.join("all.bin")).unwrap();
        assert_eq!(f.get("103").unwrap(), p);
        let _ = fs::remove_dir_all(&d);
    }
}
