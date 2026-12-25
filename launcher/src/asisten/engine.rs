//! The model on this PC: fetched once, run by llama.cpp (bin\llama) on the graphics card as far as it fits, asleep when
//! nobody asks. Which model it is depends on this very PC: the most capable one that still writes fast enough here.
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::llm::{self, Mind};
use crate::util::{hidden_command, random_token};

/// it writes at least this many tokens a second, or the next smaller one is tried
pub const FAST: f64 = 15.0;

pub struct Pack {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// its files: the address, how many bytes, and their SHA-256. The one with "mmproj" in its name are its eyes
    pub files: &'static [(&'static str, u64, &'static str)],
}

/// the most capable first (build/asisten: what they do with chats like the ones here)
pub static PACKS: &[Pack] = &[
    Pack {
        id: "bonsai-9b",
        name: "Bonsai 2 9B",
        about: "paling pintar yang muat di kartu grafis 4 GB; bisa melihat gambar",
        files: &[
            ("https://huggingface.co/prism-ml/Ternary-Bonsai-2-9B-gguf/resolve/main/Ternary-Bonsai-2-9B-Q2_0.gguf", 0, ""),
            ("https://huggingface.co/prism-ml/Ternary-Bonsai-2-9B-gguf/resolve/main/Ternary-Bonsai-2-9B-mmproj-Q8_0.gguf", 0, ""),
        ],
    },
];

/// what hears voice messages: small enough for the processor alone, so that the graphics card stays free for the other
pub static EARS: &[Pack] = &[Pack {
    id: "pendengaran",
    name: "Qwen3-ASR 0.6B",
    about: "mengubah pesan suara menjadi tulisan, 30 bahasa",
    files: &[
        ("https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/main/Qwen3-ASR-0.6B-Q8_0.gguf", 0, ""),
        ("https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/main/mmproj-Qwen3-ASR-0.6B-Q8_0.gguf", 0, ""),
    ],
}];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum Phase {
    /// no model yet
    #[default]
    #[serde(rename = "kosong")]
    None,
    #[serde(rename = "mengunduh")]
    Fetching,
    #[serde(rename = "memuat")]
    Loading,
    #[serde(rename = "mengukur")]
    Measuring,
    #[serde(rename = "siap")]
    Ready,
    #[serde(rename = "gagal")]
    Failed,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct State {
    pub phase: Phase,
    /// the one that runs, or is being fetched
    pub model: String,
    pub got: u64,
    pub size: u64,
    pub why: String,
    /// tokens a second, by model, as measured on this PC
    pub speeds: BTreeMap<String, f64>,
    /// what it runs on, in the engine's words
    pub device: String,
    /// how long a talk may be, in tokens
    pub ctx: usize,
    /// can it see and hear?
    pub eyes: bool,
    pub ears: bool,
}

pub struct Engine {
    /// what it can run besides the person's own files
    packs: &'static [Pack],
    exe: PathBuf,
    dir: PathBuf,
    log: PathBuf,
    port: u16,
    key: String,
    st: Mutex<State>,
    child: Mutex<Option<Child>>,
    /// one at a time: starting and changing the model
    turn: Mutex<()>,
    stop_fetching: AtomicBool,
    /// people who wait for an answer; the reading of chats lets them go first
    pub talking: AtomicUsize,
    pub reading: Arc<AtomicBool>,
    used: AtomicU64,
}

impl Engine {
    pub fn new(
        packs: &'static [Pack],
        exe: PathBuf,
        dir: PathBuf,
        log: PathBuf,
        port: u16,
    ) -> Arc<Engine> {
        let _ = fs::create_dir_all(&dir);
        let speeds = fs::read(dir.join("kecepatan.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Arc::new(Engine {
            packs,
            exe,
            dir,
            log,
            port,
            key: random_token(24),
            st: Mutex::new(State {
                speeds,
                ..State::default()
            }),
            child: Mutex::new(None),
            turn: Mutex::new(()),
            stop_fetching: AtomicBool::new(false),
            talking: AtomicUsize::new(0),
            reading: Default::default(),
            used: AtomicU64::new(0),
        })
    }

    pub fn state(&self) -> State {
        self.st.lock().unwrap().clone()
    }

    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.st.lock().unwrap())
    }

    pub fn there(&self) -> bool {
        self.exe.exists()
    }

    fn files_of(p: &Pack) -> Vec<(PathBuf, &'static str, u64, &'static str)> {
        p.files
            .iter()
            .map(|(u, n, h)| {
                (
                    PathBuf::from(u.rsplit('/').next().unwrap_or("")),
                    *u,
                    *n,
                    *h,
                )
            })
            .collect()
    }

    /// is this model on the disk?
    pub fn has(&self, id: &str) -> bool {
        match self.packs.iter().find(|p| p.id == id) {
            Some(p) => Engine::files_of(p)
                .iter()
                .all(|f| self.dir.join(&f.0).is_file()),
            None => self
                .own()
                .iter()
                .any(|f| Some(f.as_str()) == id.strip_prefix("file:")),
        }
    }

    /// files that the person put there: any GGUF that is not one of ours
    pub fn own(&self) -> Vec<String> {
        let ours: Vec<PathBuf> = PACKS
            .iter()
            .chain(EARS)
            .flat_map(|p| Engine::files_of(p).into_iter().map(|f| f.0))
            .collect();
        let mut l: Vec<String> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| PathBuf::from(e.file_name()))
            .filter(|n| {
                n.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("gguf"))
                    && !ours.contains(n)
                    && !n.to_string_lossy().to_lowercase().contains("mmproj")
            })
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        l.sort();
        l
    }

    /// everything that can be chosen, for the page
    pub fn choices(&self) -> Vec<Value> {
        let st = self.state();
        let mut l: Vec<Value> = self
            .packs
            .iter()
            .map(|p| {
                json!({"id": p.id, "name": p.name, "about": p.about, "here": self.has(p.id),
                       "size": p.files.iter().map(|f| f.1).sum::<u64>(), "speed": st.speeds.get(p.id)})
            })
            .collect();
        for f in self.own() {
            let id = format!("file:{f}");
            l.push(json!({"id": id, "name": f.trim_end_matches(".gguf"), "about": "file Anda sendiri", "here": true, "own": true,
                          "size": fs::metadata(self.dir.join(&f)).map_or(0, |m| m.len()), "speed": st.speeds.get(&id)}));
        }
        l
    }

    pub fn name_of(&self, id: &str) -> String {
        self.packs.iter().find(|p| p.id == id).map_or_else(
            || {
                id.trim_start_matches("file:")
                    .trim_end_matches(".gguf")
                    .to_string()
            },
            |p| p.name.to_string(),
        )
    }

    fn mind(&self) -> Mind {
        Mind {
            url: format!("http://127.0.0.1:{}/v1", self.port),
            key: self.key.clone(),
            model: self.state().model,
            local: true,
        }
    }

    /// the running model, started if need be. Blocks.
    pub fn ready(&self, model: &str) -> Result<Mind, String> {
        self.used.store(crate::util::now_secs(), Ordering::Relaxed);
        if self.alive() && self.state().model == model {
            return Ok(self.mind());
        }
        let _one = self.turn.lock().unwrap();
        if self.alive() && self.state().model == model {
            return Ok(self.mind());
        }
        self.start(model)?;
        Ok(self.mind())
    }

    fn alive(&self) -> bool {
        self.st.lock().unwrap().phase == Phase::Ready
            && match &mut *self.child.lock().unwrap() {
                Some(c) => matches!(c.try_wait(), Ok(None)),
                None => false,
            }
    }

    pub fn stop(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn start(&self, model: &str) -> Result<(), String> {
        self.stop();
        if !self.has(model) {
            return Err("modelnya belum diunduh".into());
        }
        let name = match self.packs.iter().find(|p| p.id == model) {
            Some(p) => Engine::files_of(p)
                .into_iter()
                .map(|f| f.0.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            None => {
                let f = model.trim_start_matches("file:").to_string();
                // its eyes, if they lie next to it: "mmproj-<the same beginning>"
                let begin: String = f
                    .split(['-', '.', '_'])
                    .take(2)
                    .collect::<Vec<_>>()
                    .join("-")
                    .to_lowercase();
                let eyes = fs::read_dir(&self.dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .find(|n| {
                        let n = n.to_lowercase().replace('_', "-");
                        n.contains("mmproj") && n.ends_with(".gguf") && n.contains(&begin)
                    });
                std::iter::once(f).chain(eyes).collect()
            }
        };
        let eyes = name.iter().find(|n| n.to_lowercase().contains("mmproj"));
        let main = name
            .iter()
            .find(|n| !n.to_lowercase().contains("mmproj"))
            .ok_or("tidak ada file modelnya")?;
        self.set(|s| {
            s.phase = Phase::Loading;
            s.model = model.into();
            s.why.clear();
        });
        if let Some(d) = self.log.parent() {
            let _ = fs::create_dir_all(d);
        }
        let log = fs::File::create(&self.log).map_err(|e| e.to_string())?;
        let mut c = hidden_command(&self.exe);
        c.arg("-m")
            .arg(self.dir.join(main))
            .args(["--host", "127.0.0.1", "--port", &self.port.to_string()])
            .args(["--api-key", &self.key])
            .args(["-np", "1", "--jinja", "--no-ui"]);
        if std::ptr::eq(self.packs, EARS) {
            c.args(["-c", "4096", "--device", "none", "--no-mmproj-offload"])
                .args(["--cache-ram", "0", "--sleep-idle-seconds", "300"]);
        } else {
            // room for a long talk and a document
            c.args(["-c", "16384"])
                // as much on the graphics card as fits, leaving a little for the screen
                .args(["--fit", "on", "--fit-target", "300", "--fit-ctx", "8192"])
                .args(["--cache-ram", "1024"])
                // a quarter of an hour unused: its memory goes back
                .args(["--sleep-idle-seconds", "900"]);
        }
        c.current_dir(self.exe.parent().unwrap_or(Path::new(".")))
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log);
        if let Some(e) = eyes {
            c.arg("--mmproj").arg(self.dir.join(e));
        }
        let child = c
            .spawn()
            .map_err(|e| format!("{}: {e}", self.exe.display()))?;
        *self.child.lock().unwrap() = Some(child);
        let begun = Instant::now();
        let url = format!("http://127.0.0.1:{}/health", self.port);
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(5))
            .try_proxy_from_env(false)
            .build();
        loop {
            std::thread::sleep(Duration::from_millis(300));
            if agent.get(&url).call().is_ok() {
                break;
            }
            let ended = match &mut *self.child.lock().unwrap() {
                Some(c) => !matches!(c.try_wait(), Ok(None)),
                None => true,
            };
            if ended || begun.elapsed() > Duration::from_secs(420) {
                self.stop();
                let why = self.last_words();
                self.set(|s| {
                    s.phase = Phase::Failed;
                    s.why = why.clone();
                });
                return Err(format!("mesin AI tidak mau menyala: {why}"));
            }
        }
        let device = self.device();
        let props = agent
            .get(&format!("http://127.0.0.1:{}/props", self.port))
            .set("authorization", &format!("Bearer {}", self.key))
            .call()
            .ok()
            .and_then(|r| r.into_string().ok())
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null);
        let ctx = props["default_generation_settings"]["n_ctx"]
            .as_u64()
            .unwrap_or(8192) as usize;
        println!(
            "{model} runs after {:.0} s on {device}",
            begun.elapsed().as_secs_f32()
        );
        self.set(|s| {
            s.phase = Phase::Ready;
            s.device = device;
            s.ctx = ctx;
            s.eyes = props["modalities"]["vision"] == true;
            s.ears = props["modalities"]["audio"] == true;
        });
        Ok(())
    }

    /// where a file of one's own is put
    pub fn folder(&self) -> String {
        self.dir.display().to_string()
    }

    pub fn failed(&self, why: &str) {
        self.set(|s| s.why = why.into());
    }

    fn words(&self) -> String {
        fs::read(&self.log)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    }

    fn last_words(&self) -> String {
        let w = self.words();
        w.lines()
            .rev()
            .find(|l| l.contains("error") || l.contains("failed"))
            .or(w.lines().rev().find(|l| !l.trim().is_empty()))
            .unwrap_or("tidak ada keterangan")
            .chars()
            .take(200)
            .collect()
    }

    /// the graphics card's name out of the engine's log, or the processor
    fn device(&self) -> String {
        let w = self.words();
        for l in w.lines() {
            // "ggml_vulkan: 0 = NVIDIA GeForce GTX 980M (NVIDIA) | uma: 0 | fp16: 0 ..."
            if let Some(i) = l.find("ggml_vulkan: 0 = ") {
                return l[i + 17..].split('|').next().unwrap_or("").trim().into();
            }
        }
        "prosesor saja".into()
    }

    // ------------------------------------------------------------------------------------ fetching
    /// how large a file is, and its SHA-256 as Hugging Face tells it
    fn ask_size(url: &str) -> Result<(u64, String), String> {
        // the answer of the site itself, not of the store it sends to
        let a = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(30))
            .build();
        let r = a
            .head(url)
            .set("user-agent", "HomeSuite")
            .call()
            .or_else(|e| match e {
                ureq::Error::Status(c, r) if (300..400).contains(&c) => Ok(r),
                e => Err(e.to_string()),
            })?;
        let h = |n: &str| r.header(n).unwrap_or("").trim_matches('"').to_string();
        let size = h("x-linked-size")
            .parse()
            .or_else(|_| h("content-length").parse())
            .unwrap_or(0);
        let sum = h("x-linked-etag");
        Ok((size, if sum.len() == 64 { sum } else { String::new() }))
    }

    fn fetch_file(&self, url: &str, to: &Path, size: u64, sum: &str) -> Result<(), String> {
        let part = to.with_extension("part");
        let mut tries = 0;
        loop {
            let have = fs::metadata(&part).map_or(0, |m| m.len());
            if size > 0 && have == size {
                break;
            }
            let r = ureq::get(url)
                .set("user-agent", "HomeSuite")
                .set("range", &format!("bytes={have}-"))
                .timeout(Duration::from_secs(6 * 3600))
                .call();
            let r = match r {
                Ok(r) => r,
                // it was whole already
                Err(ureq::Error::Status(416, _)) => break,
                Err(e) => {
                    tries += 1;
                    if tries > 20 {
                        return Err(e.to_string());
                    }
                    self.pause(5 * tries.min(12))?;
                    continue;
                }
            };
            let anew = r.status() != 206;
            let mut f = fs::OpenOptions::new()
                .create(true)
                .append(!anew)
                .write(true)
                .truncate(anew)
                .open(&part)
                .map_err(|e| e.to_string())?;
            if anew {
                self.set(|s| s.got = s.got.saturating_sub(have));
            }
            let mut from = r.into_reader();
            let mut b = vec![0u8; 1 << 18];
            loop {
                if self.stop_fetching.load(Ordering::Relaxed) {
                    return Err("dihentikan".into());
                }
                match from.read(&mut b) {
                    Ok(0) => break,
                    Ok(n) => {
                        f.write_all(&b[..n]).map_err(|e| e.to_string())?;
                        self.set(|s| s.got += n as u64);
                        tries = 0;
                    }
                    Err(_) => break,
                }
            }
            drop(f);
            let now = fs::metadata(&part).map_or(0, |m| m.len());
            if size == 0 || now == size {
                break;
            }
            if now > size {
                let _ = fs::remove_file(&part);
                self.set(|s| s.got = s.got.saturating_sub(now));
            }
            tries += 1;
            if tries > 20 {
                return Err("sambungannya terus terputus".into());
            }
            self.pause(3)?;
        }
        if !sum.is_empty() {
            let mut f = fs::File::open(&part).map_err(|e| e.to_string())?;
            let mut h = Sha256::new();
            let mut b = vec![0u8; 1 << 20];
            loop {
                let n = f.read(&mut b).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                h.update(&b[..n]);
            }
            if crate::update::hex(&h.finalize()) != sum {
                let _ = fs::remove_file(&part);
                return Err("unduhannya rusak; coba lagi".into());
            }
        }
        fs::rename(&part, to).map_err(|e| e.to_string())
    }

    fn pause(&self, seconds: u64) -> Result<(), String> {
        for _ in 0..seconds * 4 {
            if self.stop_fetching.load(Ordering::Relaxed) {
                return Err("dihentikan".into());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Ok(())
    }

    pub fn stop_fetching(&self) {
        self.stop_fetching.store(true, Ordering::Relaxed);
    }

    /// brings a model onto this PC. Blocks, for minutes.
    pub fn fetch(&self, id: &str) -> Result<(), String> {
        let p = self
            .packs
            .iter()
            .find(|p| p.id == id)
            .ok_or("model ini tidak dikenal")?;
        self.stop_fetching.store(false, Ordering::Relaxed);
        let mut files = vec![];
        for (name, url, size, sum) in Engine::files_of(p) {
            let to = self.dir.join(&name);
            if to.is_file() {
                continue;
            }
            let (s, h) = if size > 0 && !sum.is_empty() {
                (size, sum.to_string())
            } else {
                Engine::ask_size(url)?
            };
            files.push((to, url, s, h));
        }
        if files.is_empty() {
            return Ok(());
        }
        let size: u64 = files.iter().map(|f| f.2).sum();
        let got: u64 = files
            .iter()
            .map(|f| fs::metadata(f.0.with_extension("part")).map_or(0, |m| m.len()))
            .sum();
        let was = self.state();
        self.set(|s| {
            s.phase = Phase::Fetching;
            s.model = id.into();
            s.size = size;
            s.got = got;
            s.why.clear();
        });
        println!("fetching {id}: {} MB", size >> 20);
        for (to, url, size, sum) in files {
            if let Err(e) = self.fetch_file(url, &to, size, &sum) {
                self.set(|s| {
                    // one that ran before still does
                    s.phase = if was.phase == Phase::Ready {
                        Phase::Ready
                    } else {
                        Phase::Failed
                    };
                    s.model = if was.phase == Phase::Ready {
                        was.model.clone()
                    } else {
                        id.into()
                    };
                    s.why = e.clone();
                });
                return Err(e);
            }
        }
        self.set(|s| {
            s.phase = was.phase;
            s.model = was.model;
        });
        Ok(())
    }

    pub fn forget(&self, id: &str) {
        if self.state().model == id {
            self.stop();
            self.set(|s| {
                s.phase = Phase::None;
                s.model.clear();
            });
        }
        let files: Vec<PathBuf> = match self.packs.iter().find(|p| p.id == id) {
            Some(p) => Engine::files_of(p).into_iter().map(|f| f.0).collect(),
            None => return, // a file of the person's own stays where they put it
        };
        for f in files {
            let _ = fs::remove_file(self.dir.join(&f));
            let _ = fs::remove_file(self.dir.join(&f).with_extension("part"));
        }
    }

    /// how fast it writes here
    pub fn measure(&self, id: &str) -> Result<f64, String> {
        let mind = self.ready(id)?;
        self.set(|s| s.phase = Phase::Measuring);
        let ask = |most: u32| {
            llm::ask(
                &mind,
                json!({"messages": [
                    {"role": "system", "content": super::read::ask(&super::trial::sample())[0]["content"]},
                    {"role": "user", "content": "Ceritakan dengan rinci cara menyiapkan rapat dengan klien, dari undangan sampai tindak lanjut."}],
                    "max_tokens": most, "ignore_eos": true, "temperature": 0.5, "chat_template_kwargs": {"enable_thinking": false}}),
                &AtomicBool::new(false),
                &mut |_| {},
            )
        };
        // the first time some of it is still being put together (shaders)
        let r = ask(24).and_then(|a| ask(160).map(|b| (a.reading, b)));
        self.set(|s| s.phase = Phase::Ready);
        let (reading, r) = r?;
        println!("{id}: {:.1} tokens a second, reads {reading:.0}", r.speed);
        self.set(|s| {
            s.speeds.insert(id.into(), (r.speed * 10.0).round() / 10.0);
        });
        let _ = fs::write(
            self.dir.join("kecepatan.json"),
            serde_json::to_vec_pretty(&self.state().speeds).unwrap_or_default(),
        );
        Ok(r.speed)
    }

    /// the first of its models that is on the disk
    pub fn first_here(&self) -> Option<String> {
        self.packs
            .iter()
            .find(|p| self.there() && self.has(p.id))
            .map(|p| p.id.to_string())
    }

    /// The words in a sound (WAV, up to two minutes). `lang`: "id", or nothing if it is to find out. Blocks.
    pub fn hear(&self, model: &str, wav: &[u8], lang: &str) -> Result<String, String> {
        let mind = self.ready(model)?;
        let mark = format!("hs{}", random_token(16));
        let mut b: Vec<u8> = vec![];
        for (k, v) in [
            ("model", mind.model.as_str()),
            ("response_format", "json"),
            ("language", lang),
        ] {
            if v.is_empty() {
                continue;
            }
            b.extend(
                format!("--{mark}\r\ncontent-disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                    .as_bytes(),
            );
        }
        b.extend(format!("--{mark}\r\ncontent-disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\ncontent-type: audio/wav\r\n\r\n").as_bytes());
        b.extend_from_slice(wav);
        b.extend(format!("\r\n--{mark}--\r\n").as_bytes());
        let r = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(600))
            .try_proxy_from_env(false)
            .build()
            .post(&format!("{}/audio/transcriptions", mind.url))
            .set("authorization", &format!("Bearer {}", mind.key))
            .set(
                "content-type",
                &format!("multipart/form-data; boundary={mark}"),
            )
            .send_bytes(&b);
        let t = match r {
            Ok(r) => r.into_string().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(c, r)) => {
                return Err(format!(
                    "{c} {}",
                    r.into_string()
                        .unwrap_or_default()
                        .chars()
                        .take(200)
                        .collect::<String>()
                ))
            }
            Err(e) => return Err(e.to_string()),
        };
        let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
        Ok(v["text"].as_str().unwrap_or("").trim().to_string())
    }

    /// Finds the model for this PC: the first in the list that is fast enough, else the fastest that was tried.
    /// `on` hears what happens. Blocks.
    pub fn choose(&self, on: &dyn Fn(String)) -> Result<String, String> {
        let mut best: Option<(String, f64)> = None;
        for p in self.packs {
            let known = self.state().speeds.get(p.id).copied();
            let speed = match known {
                Some(s) if self.has(p.id) || s < FAST => s,
                _ => {
                    if !self.has(p.id) {
                        on(format!("Mengunduh {}…", p.name));
                        self.fetch(p.id)?;
                    }
                    on(format!("Mencoba {} di laptop ini…", p.name));
                    match self.measure(p.id) {
                        Ok(s) => s,
                        Err(e) => {
                            on(format!("{} tidak bisa dipakai di sini: {e}", p.name));
                            continue;
                        }
                    }
                }
            };
            if speed >= FAST {
                return Ok(p.id.into());
            }
            on(format!(
                "{}: {speed:.0} token per detik, terlalu lambat di sini.",
                p.name
            ));
            if self.has(p.id) && best.as_ref().map_or(true, |b| speed > b.1) {
                best = Some((p.id.into(), speed));
            }
        }
        best.map(|b| b.0)
            .ok_or("tidak ada model yang jalan di laptop ini".into())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// someone waits for an answer: the reading of chats stops for them
pub struct Talking<'a>(&'a Engine);

impl Engine {
    pub fn talking(&self) -> Talking<'_> {
        self.talking.fetch_add(1, Ordering::SeqCst);
        self.reading.store(true, Ordering::SeqCst);
        Talking(self)
    }

    pub fn busy_talking(&self) -> bool {
        self.talking.load(Ordering::SeqCst) > 0
    }
}

impl Drop for Talking<'_> {
    fn drop(&mut self) {
        self.0.talking.fetch_sub(1, Ordering::SeqCst);
    }
}
