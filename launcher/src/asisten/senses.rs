//! What is not text, put into words: voice messages, pictures, videos, documents, and what a link leads to. All of it
//! on this PC; only links ask the site that they lead to.
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};

use super::llm;
use super::read::Batch;
use super::talk::File;
use super::{dates, docs, tools, Asisten};
use crate::util::{hidden_command, random_token};

/// a chat may have so many pictures and voice messages opened a day, so that a lively group does not keep the graphics
/// card busy all day long
const A_DAY: u32 = 80;
const A_DAY_GROUP: u32 = 25;
/// of a voice message or video in a chat that is read, so much is heard; and of one that the assistant was given (seconds)
const HEARD: u32 = 300;
pub const HEARD_HERE: u32 = 3600;
/// one piece for the model
const PIECE: u32 = 60;
/// larger files are left alone
const MOST: u64 = 120 << 20;

pub const SEEN: &str = "Ini gambar dari sebuah chat. Kalau ada tulisan penting (nama acara, hari, tanggal, jam, tempat, alamat, batas daftar, biaya, hadiah, tautan, harga), salin semuanya apa adanya. Kalau hanya foto biasa, sebutkan isinya dalam satu kalimat pendek. Jangan menebak dan jangan menambah apa pun.";
const SHEET: &str = "Ini empat potongan gambar dari satu video pendek, berurutan dari kiri atas ke kanan bawah. Salin tulisan penting yang terlihat (nama tempat, alamat, acara, tanggal, harga). Lalu sebutkan dalam satu kalimat pendek video ini tentang apa. Jangan menebak.";

/// a file that is gone when this is dropped
struct Tmp(PathBuf);

impl Tmp {
    fn new(dir: &Path, end: &str) -> Tmp {
        Tmp(dir.join(format!("tmp-{}{end}", random_token(8))))
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Is it one of the kinds that people send? Told by its first bytes: ffmpeg also takes lists of other files and
/// addresses, and nobody shall have it open those here.
fn a_medium(b: &[u8]) -> bool {
    let at = |n: usize, s: &[u8]| b.get(n..n + s.len()) == Some(s);
    at(0, b"OggS")
        || at(4, b"ftyp")
        || at(0, b"RIFF")
        || at(0, b"fLaC")
        || at(0, b"ID3")
        || at(0, b"#!AMR")
        || at(0, b"\x1a\x45\xdf\xa3")
        || at(0, b"\xff\xd8\xff")
        || at(0, b"\x89PNG")
        || at(0, b"GIF8")
        || at(0, b"BM")
        // MP3 and AAC without anything in front
        || b.len() > 2 && b[0] == 0xff && b[1] & 0xe0 == 0xe0
}

/// writes what came to a file, if it is a picture, sound or video
fn laid(dir: &Path, b: &[u8]) -> Result<Tmp, String> {
    if !a_medium(b) {
        return Err("jenis filenya tidak dikenal".into());
    }
    // from a file: some kinds are read back and forth
    let t = Tmp::new(dir, ".in");
    std::fs::write(&t.0, b).map_err(|e| e.to_string())?;
    Ok(t)
}

fn ffmpeg(exe: &Path, args: &[&str], from: &Path, more: &[&str], to: &Path) -> Result<(), String> {
    let out = hidden_command(exe)
        .args(["-v", "error", "-nostdin", "-y", "-threads", "2"])
        .args(["-protocol_whitelist", "file"])
        .args(args)
        .arg("-i")
        .arg(from)
        .args(more)
        .arg(to)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("ffmpeg: {e}"))?;
    let made = std::fs::metadata(to).is_ok_and(|m| m.len() > 100);
    if made {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(why
        .lines()
        .last()
        .unwrap_or("isinya tidak dikenal")
        .chars()
        .take(120)
        .collect())
}

/// how long it is in seconds, and whether its picture is higher than wide
fn shape(exe: &Path, file: &Path) -> (f64, bool) {
    let probe = exe.with_file_name(if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    });
    let said = hidden_command(&probe)
        .args(["-v", "error", "-protocol_whitelist", "file"])
        .args([
            "-show_entries",
            "format=duration:stream=width,height:stream_side_data=rotation",
        ])
        .args(["-of", "default=nw=1"])
        .arg(file)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let of = |k: &str| -> f64 {
        said.lines()
            .find_map(|l| l.strip_prefix(k)?.trim().parse().ok())
            .unwrap_or(0.0)
    };
    // filmed with a phone: lying, with a note that it stands
    let turned = (of("rotation=").abs() as i64) % 180 == 90;
    (of("duration="), (of("height=") > of("width=")) != turned)
}

/// The sound of a file, up to `most` seconds of it, as the model takes it; and how long it all is.
pub fn sound(exe: &Path, dir: &Path, b: &[u8], most: u32) -> Result<(Vec<u8>, f64), String> {
    let from = laid(dir, b)?;
    let long = shape(exe, &from.0).0;
    let to = Tmp::new(dir, ".wav");
    ffmpeg(
        exe,
        &["-t", &most.to_string()],
        &from.0,
        &[
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
        ],
        &to.0,
    )
    .map_err(|e| {
        if e.contains("does not contain any stream") || e.contains("no streams") {
            "tidak ada suaranya".to_string()
        } else {
            e
        }
    })?;
    std::fs::read(&to.0)
        .map(|w| (w, long))
        .map_err(|e| e.to_string())
}

/// Where a long sound is cut: into pieces of up to a minute, each at the quietest moment of its last fifteen seconds,
/// so that no word is cut in two.
pub fn pieces(pcm: &[u8]) -> Vec<&[u8]> {
    const SECOND: usize = 32_000;
    // a tenth of a second at a time
    const STEP: usize = SECOND / 10;
    let loud = |b: &[u8]| {
        b.chunks_exact(2)
            .map(|s| i64::from(i16::from_le_bytes([s[0], s[1]])).abs())
            .sum::<i64>()
    };
    let mut out = vec![];
    let mut rest = pcm;
    while rest.len() > (PIECE as usize + 5) * SECOND {
        let (from, to) = ((PIECE as usize - 15) * SECOND, PIECE as usize * SECOND);
        // the middle of the quietest three tenths
        let cut = (from..to - 2 * STEP)
            .step_by(STEP)
            .min_by_key(|i| loud(&rest[*i..*i + 3 * STEP]))
            .unwrap_or(to)
            + STEP * 3 / 2;
        let (a, b) = rest.split_at(cut & !1);
        out.push(a);
        rest = b;
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

/// is there anything to hear at all? Of silence, a model makes up words
fn silent(pcm: &[u8]) -> bool {
    let loud = pcm
        .chunks_exact(2)
        .filter(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 160)
        .count();
    // less than a fiftieth of it above a whisper
    loud * 2 * 50 < pcm.len()
}

/// as a file of its own kind
fn wav(pcm: &[u8]) -> Vec<u8> {
    let mut w = Vec::with_capacity(pcm.len() + 44);
    let n = pcm.len() as u32;
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(n + 36).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 1 | 1 << 16, 16_000, 32_000, 2 | 16 << 16] {
        w.extend_from_slice(&v.to_le_bytes());
    }
    w.extend_from_slice(b"data");
    w.extend_from_slice(&n.to_le_bytes());
    w.extend_from_slice(pcm);
    w
}

const SMALL: &str = "scale=w='min(1120,iw)':h='min(1120,ih)':force_original_aspect_ratio=decrease";

/// a picture small enough for a model, as JPEG
pub fn small(exe: &Path, dir: &Path, b: &[u8]) -> Result<Vec<u8>, String> {
    let (from, to) = (laid(dir, b)?, Tmp::new(dir, ".jpg"));
    ffmpeg(
        exe,
        &[],
        &from.0,
        &[
            "-frames:v",
            "1",
            "-vf",
            SMALL,
            "-q:v",
            "4",
            "-pix_fmt",
            "yuvj420p",
        ],
        &to.0,
    )?;
    std::fs::read(&to.0).map_err(|e| e.to_string())
}

/// four pictures of a video on one sheet: at its beginning, where titles stand, and along its first two minutes
pub fn sheet(exe: &Path, dir: &Path, b: &[u8]) -> Result<Vec<u8>, String> {
    let from = laid(dir, b)?;
    let (long, tall) = shape(exe, &from.0);
    let long = long.clamp(1.0, 120.0);
    // side by side if they are high, so that what is written in them stays as large as can be
    let (w, h, tile) = if tall {
        (450, 800, "4x1")
    } else {
        (640, 480, "2x2")
    };
    let to = Tmp::new(dir, ".jpg");
    ffmpeg(
        exe,
        &["-t", &format!("{long:.2}")],
        &from.0,
        &[
            "-an",
            "-vf",
            &format!(
                "fps=1/{:.3}:start_time=0:round=down,scale=w={w}:h={h}:force_original_aspect_ratio=decrease:force_divisible_by=2,tile={tile}:padding=6",
                (long / 4.0).max(0.2)
            ),
            "-frames:v",
            "1",
            "-q:v",
            "4",
            "-pix_fmt",
            "yuvj420p",
        ],
        &to.0,
    )?;
    std::fs::read(&to.0).map_err(|e| e.to_string())
}

pub fn as_url(jpeg: &[u8]) -> String {
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    )
}

impl Asisten {
    fn work_dir(&self) -> PathBuf {
        self.file
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default()
    }

    /// what was made of a file once is kept for a while
    pub(super) fn kept(&self, key: &str) -> Option<String> {
        self.opened.lock().unwrap().get(key).cloned()
    }

    pub(super) fn keep(&self, key: String, what: &str) {
        let mut o = self.opened.lock().unwrap();
        if o.len() >= 24 {
            o.clear();
        }
        o.insert(key, what.into());
    }

    async fn fetch(&self, f: &File) -> Result<Vec<u8>, String> {
        if f.size > MOST {
            return Err(format!("filenya terlalu besar, {} MB", f.size >> 20));
        }
        self.mx.file(&self.bot(), &f.mxc).await
    }

    /// a picture, or a sheet of pictures from a video, as an address that holds it
    pub(super) async fn picture(&self, f: &File) -> Result<String, String> {
        let key = format!("gambar {}", f.mxc);
        if let Some(p) = self.kept(&key) {
            return Ok(p);
        }
        let b = self.fetch(f).await?;
        let (exe, dir, video) = (self.ffmpeg.clone(), self.work_dir(), f.kind == "video");
        let j = tokio::task::spawn_blocking(move || {
            if video {
                sheet(&exe, &dir, &b)
            } else {
                small(&exe, &dir, &b)
            }
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()))?;
        let p = as_url(&j);
        self.keep(key, &p);
        Ok(p)
    }

    /// the words in a voice message or a video, up to `most` seconds of it
    pub(super) async fn heard(&self, f: &File, most: u32) -> Result<String, String> {
        let key = format!("suara {most} {}", f.mxc);
        if let Some(p) = self.kept(&key) {
            return Ok(p);
        }
        if !self.can_hear() {
            return Err("pendengarannya belum dipasang".into());
        }
        let b = self.fetch(f).await?;
        let (exe, dir) = (self.ffmpeg.clone(), self.work_dir());
        let (ears, main, model) = (self.ears.clone(), self.engine.clone(), self.model());
        let t = tokio::task::spawn_blocking(move || {
            let (pcm, long) = sound(&exe, &dir, &b, most)?;
            let own = ears.first_here();
            let mut out = String::new();
            for p in pieces(&pcm) {
                if silent(p) {
                    continue;
                }
                let t = match (&own, &model) {
                    (Some(m), _) => ears.hear(m, &wav(p), "")?,
                    (None, Some(m)) => main.hear(m, &wav(p), "")?,
                    _ => return Err("tidak ada yang bisa mendengar".into()),
                };
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(t.trim());
            }
            let mut out = dates::digits(out.trim());
            if long > most as f64 + 2.0 && !out.is_empty() {
                out.push_str(&format!(" … [baru {} menit pertama]", most / 60));
            }
            Ok::<_, String>(out)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()))?;
        self.keep(key, &t);
        Ok(t)
    }

    pub(super) fn can_hear(&self) -> bool {
        self.ears.first_here().is_some() || self.model().is_some() && self.engine.state().ears
    }

    /// the words in a document
    pub(super) async fn document(&self, f: &File, most: usize) -> Result<String, String> {
        let key = format!("isi {}", f.mxc);
        if let Some(p) = self.kept(&key) {
            return Ok(docs::cut(&p, most));
        }
        let b = self.fetch(f).await?;
        let name = f.name.clone();
        let t = tokio::task::spawn_blocking(move || docs::read(&name, &b, 60_000))
            .await
            .unwrap_or_else(|_| Err("filenya rusak".into()))?;
        self.keep(key, &t);
        Ok(docs::cut(&t, most))
    }

    /// what is in a picture or a video, in the model's words
    async fn seen(&self, model: &str, f: &File) -> Result<String, String> {
        let key = format!("terlihat {}", f.mxc);
        if let Some(p) = self.kept(&key) {
            return Ok(p);
        }
        let url = self.picture(f).await?;
        let (e, m) = (self.engine.clone(), model.to_string());
        let ask = if f.kind == "video" { SHEET } else { SEEN };
        let t = tokio::task::spawn_blocking(move || {
            let mind = e.ready(&m)?;
            if !e.state().eyes {
                return Err("model ini tidak bisa melihat".to_string());
            }
            // somebody who asks something meanwhile goes first
            llm::ask(
                &mind,
                json!({"messages": [{"role": "user", "content": [{"type": "text", "text": ask}, {"type": "image_url", "image_url": {"url": url}}]}],
                       "temperature": 0.1, "max_tokens": 400, "chat_template_kwargs": {"enable_thinking": false}}),
                &e.reading,
                &mut |_| {},
            )
            .map(|s| s.text.trim().to_string())
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()))?;
        self.keep(key, &t);
        Ok(t)
    }

    /// may one more file of this chat be opened today?
    fn one_more(&self, room: &str, group: bool) -> bool {
        let day = dates::At::now().day;
        let mut o = self.today.lock().unwrap();
        if o.0 != day {
            *o = (day, Default::default());
        }
        let n = o.1.entry(room.to_string()).or_insert(0);
        *n += 1;
        *n <= if group { A_DAY_GROUP } else { A_DAY }
    }

    /// Puts what is in the files of some messages into their text, for a chat that is read. What cannot be opened stays
    /// "[foto]". False: somebody asked something meanwhile, so the rest is for later.
    pub(super) async fn open_files(&self, model: &str, room: &str, b: &mut Batch) -> bool {
        for l in b.new.iter_mut() {
            if let Some(f) = l.file.clone() {
                if self.one_more(room, b.group) {
                    let mut got: Vec<(&str, Result<String, String>)> = vec![];
                    match f.kind {
                        "suara" => got.push(("terdengar", self.heard(&f, HEARD).await)),
                        "gambar" => got.push(("terlihat", self.seen(model, &f).await)),
                        "video" => {
                            got.push(("terlihat", self.seen(model, &f).await));
                            got.push(("terdengar", self.heard(&f, HEARD).await));
                        }
                        "file" => got.push(("isinya", self.document(&f, 1500).await)),
                        _ => {}
                    }
                    if got.iter().any(|g| g.1 == Err("stopped".into())) {
                        return false;
                    }
                    for (what, r) in got {
                        match r {
                            Ok(t) if !t.is_empty() => {
                                l.text
                                    .push_str(&format!("\n({what}: {})", docs::cut(&t, 1500)));
                            }
                            Ok(_) => {}
                            Err(e) => println!("{what}: {e}"),
                        }
                    }
                }
                l.file = None;
            }
            if l.text.contains("(pratinjau:") || l.text.contains("(tautan itu:") {
                continue;
            }
            if let Some(url) = super::read::link_in(&l.text) {
                let about = tokio::task::spawn_blocking(move || about_link(&url))
                    .await
                    .ok()
                    .flatten();
                if let Some(a) = about {
                    l.text.push_str(&format!("\n(tautan itu: {a})"));
                }
            }
        }
        true
    }
}

/// What a link leads to, for the kinds that people send each other: the name of a place on a map, the title of a video.
/// Asked in the ways that these sites have for it.
pub fn about_link(url: &str) -> Option<String> {
    let host = url.split("://").nth(1)?.split('/').next()?.to_lowercase();
    let is = |l: &[&str]| {
        l.iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    };
    if is(&["maps.app.goo.gl", "goo.gl"]) || is(&["google.com"]) && url.contains("/maps") {
        let to = if url.contains("/place/") {
            url.to_string()
        } else {
            tools::leads_to(url)?
        };
        return place_in(&to).map(|p| format!("tempat di peta, {p}"));
    }
    let ask = if is(&["youtube.com", "youtu.be"]) {
        "https://www.youtube.com/oembed?format=json&url="
    } else if is(&["tiktok.com"]) {
        "https://www.tiktok.com/oembed?url="
    } else {
        return None;
    };
    let v: Value = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(12))
        .try_proxy_from_env(true)
        .build()
        .get(&format!("{ask}{}", crate::email::matrix::enc(url)))
        .call()
        .ok()?
        .into_string()
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())?;
    let (t, a) = (
        v["title"].as_str()?,
        v["author_name"].as_str().unwrap_or(""),
    );
    Some(format!(
        "video \"{}\"{}",
        docs::cut(t, 300),
        if a.is_empty() {
            String::new()
        } else {
            format!(" dari {a}")
        }
    ))
}

/// .../maps/place/Kopi+Klotok/@-6.8,107.6,17z/... > "Kopi Klotok"
fn place_in(url: &str) -> Option<String> {
    let p = url.split("/place/").nth(1).or(url.split("?q=").nth(1))?;
    let p = p.split(['/', '&', '?']).next()?.replace('+', " ");
    let p = percent_encoding::percent_decode_str(&p)
        .decode_utf8_lossy()
        .trim()
        .to_string();
    (p.chars().any(|c| c.is_alphabetic())).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f64, loud: f64) -> Vec<u8> {
        (0..(seconds * 16_000.0) as usize)
            .flat_map(|i| (((i as f64 * 0.17).sin() * loud) as i16).to_le_bytes())
            .collect()
    }

    #[test]
    fn long_sounds_are_cut_where_it_is_quiet() {
        let mut p = tone(50.0, 9000.0);
        p.extend(tone(0.6, 5.0));
        p.extend(tone(40.0, 9000.0));
        let l = pieces(&p);
        assert_eq!(l.len(), 2);
        assert!((l[0].len() as f64 / 32_000.0 - 50.3).abs() < 0.3);
        assert_eq!(l.iter().map(|x| x.len()).sum::<usize>(), p.len());
        assert_eq!(pieces(&tone(64.0, 9000.0)).len(), 1);
        assert!((5..=7).contains(&pieces(&tone(300.0, 9000.0)).len()));
        assert!(pieces(&[]).is_empty());
        assert!(silent(&tone(3.0, 40.0)) && !silent(&tone(3.0, 3000.0)));
        let w = wav(&tone(1.0, 100.0));
        assert_eq!(
            (w.len(), &w[..4], &w[36..40]),
            (32_044, &b"RIFF"[..], &b"data"[..])
        );
        assert_eq!(
            &w[20..36],
            [1, 0, 1, 0, 0x80, 0x3e, 0, 0, 0, 0x7d, 0, 0, 2, 0, 16, 0]
        );
    }

    /// needs ffmpeg on PATH; does nothing without it
    #[test]
    fn a_video_becomes_a_sheet_and_words() {
        let exe = PathBuf::from("ffmpeg");
        let dir = std::env::temp_dir().join(format!("hs-senses-{}", random_token(6)));
        std::fs::create_dir_all(&dir).unwrap();
        for (size, sheet_is) in [("360x640", (1818, 800)), ("640x360", (1286, 726))] {
            let v = dir.join("v.mp4");
            let made = hidden_command(&exe)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("testsrc2=s={size}:d=5"))
                .args(["-f", "lavfi", "-i", "sine=d=5", "-c:v", "mpeg4"])
                .arg(&v)
                .status();
            if !made.is_ok_and(|s| s.success()) {
                eprintln!("no ffmpeg here");
                return;
            }
            let b = std::fs::read(&v).unwrap();
            let j = sheet(&exe, &dir, &b).unwrap();
            // the size of a JPEG stands behind its SOF0 mark
            let i = j.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
            let n = |k: usize| u32::from(j[i + k]) << 8 | u32::from(j[i + k + 1]);
            assert_eq!((n(7), n(5)), sheet_is, "{size}");
            let (pcm, long) = sound(&exe, &dir, &b, 3).unwrap();
            assert!((long - 5.0).abs() < 0.3 && (pcm.len() as i64 - 96_000).abs() < 4000);
        }
        let none = small(&exe, &dir, b"#EXTM3U");
        assert!(none.is_err());
        // nothing is left behind
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_media_go_to_ffmpeg() {
        assert!(
            a_medium(b"OggS\0\x02")
                && a_medium(b"\0\0\0\x18ftypmp42")
                && a_medium(b"\xff\xd8\xff\xe0")
        );
        assert!(
            !a_medium(b"#EXTM3U\nhttp://127.0.0.1/")
                && !a_medium(b"ffconcat version 1.0")
                && !a_medium(b"")
        );
    }

    #[test]
    fn places_in_addresses() {
        assert_eq!(
            place_in(
                "https://www.google.com/maps/place/Kopi+Klotok+Bandung/@-6.8,107.6,17z/data=!3m1"
            )
            .as_deref(),
            Some("Kopi Klotok Bandung")
        );
        assert_eq!(
            place_in("https://www.google.com/maps?q=Caf%C3%A9+Dua+Pintu,+Lembang&ftid=1")
                .as_deref(),
            Some("Café Dua Pintu, Lembang")
        );
        assert_eq!(
            place_in("https://www.google.com/maps/@-6.8,107.6,17z"),
            None
        );
        assert_eq!(place_in("https://www.google.com/maps?q=-6.8,107.6"), None);
    }
}
