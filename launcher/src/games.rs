//! Games of the Game Boy family. The page (web/game) plays them on the device itself; this is the PC's half: which
//! games there are, the games in pieces, and how far each one is, which follows from device to device.
//!
//! data\games\ROM holds what was added on the page or put there by hand; GAMES_ROOT names more folders.
//! data\games\Simpanan\<game> holds its progress as mGBA keeps it, so its program for the PC reads it too: the
//! game's own save (.sav), the moment where it was left (.ss0), those saved by hand (.ss1 to .ss3); then a picture
//! of the moment, and in Lama what was replaced.
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use http_body_util::BodyExt;
use hyper::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::say;
use crate::util::*;
use crate::web::*;

/// a game comes in pieces of this size: a slow or broken line goes on where it was
const PIECE: u64 = 1 << 20;
const LARGEST: u64 = 64 << 20;
/// how many replaced progresses are kept for each game
const KEPT: usize = 20;
/// one device's progress is not kept more often than this
const APART: i64 = 30 * 60_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Game {
    id: String,
    name: String,
    system: String,
    size: u64,
    /// in a zip: its name there
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inner: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Known {
    changed: u64,
    size: u64,
    games: Vec<Game>,
}

/// daftar.json: what was found, so that a file is read only once
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Index {
    files: BTreeMap<String, Known>,
    /// names given on the page
    names: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Moment {
    /// changes with what is in it
    rev: String,
    /// ms since 1970
    time: i64,
    device: String,
    /// played so far, in all
    seconds: u64,
    save: bool,
    state: bool,
    shot: bool,
}

/// game.json in a game's folder
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Progress {
    id: String,
    name: String,
    #[serde(flatten)]
    now: Moment,
    /// saved by hand, under a number
    slots: BTreeMap<String, Moment>,
}

/// what a device sends: a line of JSON, then the parts one after the other
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Head {
    time: i64,
    device: String,
    seconds: u64,
    parts: Vec<(String, usize)>,
}

type Parts = HashMap<String, Vec<u8>>;

#[derive(Default)]
struct State {
    index: Index,
    looked: Option<Instant>,
    looking: bool,
    /// id > folder
    folders: HashMap<String, PathBuf>,
    /// the game that is being taken out of a zip
    open: Option<(String, Arc<Vec<u8>>)>,
}

pub struct Games {
    dir: PathBuf,
    more: Vec<PathBuf>,
    st: Mutex<State>,
}

fn now_ms() -> i64 {
    crate::email::now_ms()
}

fn system_of(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    ["gba", "gb", "gbc"].into_iter().find(|s| *s == ext)
}

/// is this what its name says? The fixed byte of a Game Boy Advance game, the header's sum of the others
fn genuine(system: &str, b: &[u8]) -> bool {
    if system == "gba" {
        return b.len() > 0xc0 && b[0xb2] == 0x96;
    }
    let sum = |b: &[u8]| {
        b[0x134..0x14d]
            .iter()
            .fold(0u8, |x, c| x.wrapping_sub(*c).wrapping_sub(1))
    };
    b.len() >= 0x8000 && (sum(b) == b[0x14d] || b.len().is_multiple_of(0x4000))
}

fn id_of(b: &[u8]) -> String {
    crate::update::hex(&Sha256::digest(b)[..10])
}

fn valid_id(id: &str) -> bool {
    id.len() == 20 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

/// a name that every system takes as a file's
fn file_name(name: &str) -> String {
    let n = name.replace(['/', '\\'], "_");
    let n: String = n.trim().trim_start_matches('.').chars().take(120).collect();
    crate::backup::windows_name(if n.is_empty() { "Game" } else { &n })
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |n| n.0)
}

fn gz(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    let _ = e.write_all(b);
    e.finish().unwrap_or_default()
}

fn gunzip(b: &[u8], most: u64) -> Option<Vec<u8>> {
    let mut out = vec![];
    flate2::read::GzDecoder::new(b)
        .take(most)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

/// whole or not at all
fn write(file: &Path, b: &[u8]) -> std::io::Result<()> {
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, b)?;
    fs::rename(&tmp, file)
}

const SHOT: &str = "gambar.webp";
/// the save, and the moment where the game was left
const SAVE: &str = "sav";
const STATE: &str = "ss0";

/// a game's file of that kind: named after the game, as emulators expect it
fn kind(dir: &Path, ext: &str) -> PathBuf {
    let there = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path());
    let named = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
    there.into_iter().find(named).unwrap_or_else(|| {
        // in Lama the folder is named after the time, and the game after the folder around it
        let of = match dir.parent() {
            Some(lama) if lama.ends_with("Lama") => lama.parent().unwrap_or(dir),
            _ => dir,
        };
        let name = of
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        dir.join(format!("{name}.{ext}"))
    })
}

impl Games {
    pub fn new(dir: PathBuf, more: Vec<PathBuf>) -> Arc<Games> {
        let _ = fs::create_dir_all(dir.join("ROM"));
        let index = fs::read(dir.join("daftar.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let g = Games {
            dir,
            more,
            st: Mutex::new(State {
                index,
                ..Default::default()
            }),
        };
        let mut folders = HashMap::new();
        for e in fs::read_dir(g.dir.join("Simpanan"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Some(p) = read(&e.path()) {
                folders.insert(p.id, e.path());
            }
        }
        g.st.lock().unwrap().folders = folders;
        Arc::new(g)
    }

    /// finds new and removed games; files that did not change are not read again
    fn look(&self) {
        {
            let mut st = self.st.lock().unwrap();
            if st.looking
                || st
                    .looked
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(20))
            {
                return;
            }
            st.looking = true;
        }
        let mut found = BTreeMap::new();
        let roots = std::iter::once(self.dir.join("ROM")).chain(self.more.iter().cloned());
        let mut new = 0;
        for f in roots.flat_map(|r| files_in(&r, 5)) {
            let (Ok(m), name) = (fs::metadata(&f), f.to_string_lossy().to_string()) else {
                continue;
            };
            let changed = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            // inside data the name goes without the way there: it stays right in another folder
            let key = f
                .strip_prefix(&self.dir)
                .map_or(name, |r| r.to_string_lossy().replace('\\', "/"));
            let old = self.st.lock().unwrap().index.files.get(&key).cloned();
            let known = match old.filter(|k| (k.changed, k.size) == (changed, m.len())) {
                Some(k) => k,
                None => {
                    new += 1;
                    Known {
                        changed,
                        size: m.len(),
                        games: games_in(&f),
                    }
                }
            };
            found.insert(key, known);
        }
        let mut st = self.st.lock().unwrap();
        let same = new == 0 && found.len() == st.index.files.len();
        st.index.files = found;
        if !same {
            let _ = write(
                &self.dir.join("daftar.json"),
                &serde_json::to_vec(&st.index).unwrap(),
            );
        }
        (st.looking, st.looked) = (false, Some(Instant::now()));
    }

    fn path(&self, key: &str) -> PathBuf {
        let p = Path::new(key);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.dir.join(p)
        }
    }

    /// (file, game) of an id
    fn game(&self, id: &str) -> Option<(PathBuf, Game)> {
        let st = self.st.lock().unwrap();
        let (key, g) = st
            .index
            .files
            .iter()
            .flat_map(|(k, f)| f.games.iter().map(move |g| (k, g)))
            .find(|(_, g)| g.id == id)?;
        Some((self.path(key), g.clone()))
    }

    fn list(&self) -> String {
        let st = self.st.lock().unwrap();
        let mut games: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        let shown = |id: &str, name: &str| {
            st.index
                .names
                .get(id)
                .cloned()
                .unwrap_or_else(|| name.to_string())
        };
        for (key, f) in &st.index.files {
            for g in &f.games {
                games.entry(g.id.clone()).or_insert_with(|| {
                    serde_json::json!({ "id": g.id, "name": shown(&g.id, &g.name), "system": g.system, "size": g.size,
                        "added": f.changed as i64 * 1000, "own": key.starts_with("ROM/") })
                });
            }
        }
        let folders: Vec<_> = st
            .folders
            .iter()
            .map(|(i, p)| (i.clone(), p.clone()))
            .collect();
        for (id, dir) in folders {
            let Some(p) = read(&dir) else { continue };
            let g = games.entry(id.clone()).or_insert_with(
                || serde_json::json!({ "id": id, "name": shown(&id, &p.name), "gone": true }),
            );
            if !p.now.rev.is_empty() {
                g["progress"] = serde_json::to_value(&p.now).unwrap();
            }
            g["slots"] = serde_json::to_value(&p.slots).unwrap();
        }
        let all: Vec<_> = games.into_values().collect();
        serde_json::json!({ "games": all, "looking": st.looking, "now": now_ms(), "piece": PIECE })
            .to_string()
    }

    fn piece(&self, id: &str, n: u64) -> Option<Vec<u8>> {
        let (file, g) = self.game(id)?;
        let from = n.checked_mul(PIECE).filter(|f| *f < g.size)?;
        let size = PIECE.min(g.size - from);
        if g.inner.is_none() {
            let mut f = fs::File::open(file).ok()?;
            f.seek(SeekFrom::Start(from)).ok()?;
            let mut b = vec![0; size as usize];
            f.read_exact(&mut b).ok()?;
            return Some(b);
        }
        let open = self.st.lock().unwrap().open.clone().filter(|o| o.0 == id);
        let whole = match open {
            Some(o) => o.1,
            None => {
                let (_, b) = roms_in_zip(&file)
                    .into_iter()
                    .find(|(name, _)| Some(name) == g.inner.as_ref())?;
                Arc::new(b)
            }
        };
        // held until its last piece
        self.st.lock().unwrap().open = (from + size < g.size).then(|| (id.into(), whole.clone()));
        whole
            .get(from as usize..(from + size) as usize)
            .map(<[u8]>::to_vec)
    }

    /// a file from the page: a game, or a zip with games. Gives the ids, and what was not taken
    fn add(&self, name: &str, tmp: &Path) -> serde_json::Value {
        let (mut ids, mut refused) = (vec![], vec![]);
        let b = fs::read(tmp).unwrap_or_default();
        let _ = fs::remove_file(tmp);
        let roms = if b.starts_with(b"PK\x03\x04") {
            let _ = fs::write(tmp, &b);
            let r = roms_in_zip(tmp);
            let _ = fs::remove_file(tmp);
            r
        } else {
            vec![(name.to_string(), b)]
        };
        if roms.is_empty() {
            refused.push(name.to_string());
        }
        for (name, b) in roms {
            let name = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_string();
            if !system_of(&name).is_some_and(|s| genuine(s, &b)) {
                refused.push(name);
                continue;
            }
            let id = id_of(&b);
            ids.push(id.clone());
            if self.game(&id).is_some_and(|(p, _)| p.is_file()) {
                continue;
            }
            let clean = file_name(&name);
            let (s, ext) = clean.rsplit_once('.').unwrap_or((&clean, "gba"));
            let to = (1..)
                .map(|n| {
                    if n == 1 {
                        clean.clone()
                    } else {
                        format!("{s} ({n}).{ext}")
                    }
                })
                .map(|n| self.dir.join("ROM").join(n))
                .find(|p| !p.exists())
                .unwrap();
            if let Err(e) = write(&to, &b) {
                say!("game", "{}: {e}", to.display());
                refused.push(name);
            }
        }
        self.st.lock().unwrap().looked = None;
        self.look();
        serde_json::json!({ "ids": ids, "refused": refused })
    }

    /// away from the list, not from the disk
    fn remove(&self, id: &str) -> bool {
        let Some((file, _)) = self.game(id) else {
            return false;
        };
        let own = self.dir.join("ROM");
        if !file.starts_with(&own) {
            return false;
        }
        let bin = self.dir.join("Dihapus");
        let _ = fs::create_dir_all(&bin);
        let ok = fs::rename(&file, bin.join(file.file_name().unwrap_or_default())).is_ok();
        self.st.lock().unwrap().looked = None;
        self.look();
        ok
    }

    fn rename(&self, id: &str, name: &str) {
        let mut st = self.st.lock().unwrap();
        let name: String = name.trim().chars().take(120).collect();
        if name.is_empty() {
            st.index.names.remove(id);
        } else {
            st.index.names.insert(id.into(), name);
        }
        let _ = write(
            &self.dir.join("daftar.json"),
            &serde_json::to_vec(&st.index).unwrap(),
        );
    }

    /// a game's folder, made when it has none yet
    fn folder(&self, id: &str) -> Option<PathBuf> {
        if let Some(d) = self.st.lock().unwrap().folders.get(id) {
            return Some(d.clone());
        }
        let name = self.game(id)?.1.name;
        let base = file_name(&name);
        let dir = (1..)
            .map(|n| {
                if n == 1 {
                    base.clone()
                } else {
                    format!("{base} ({n})")
                }
            })
            .map(|n| self.dir.join("Simpanan").join(n))
            .find(|p| !p.exists())?;
        fs::create_dir_all(&dir).ok()?;
        let p = Progress {
            id: id.into(),
            name,
            ..Default::default()
        };
        write(
            &dir.join("game.json"),
            &serde_json::to_vec_pretty(&p).unwrap(),
        )
        .ok()?;
        self.st
            .lock()
            .unwrap()
            .folders
            .insert(id.into(), dir.clone());
        Some(dir)
    }

    /// everything of a game's progress, for a device
    fn progress(&self, id: &str) -> Option<Vec<u8>> {
        let dir = self.st.lock().unwrap().folders.get(id)?.clone();
        let p = read(&dir).filter(|p| !p.now.rev.is_empty())?;
        let mut parts = vec![];
        let has = |there: bool, ext| there.then(|| fs::read(kind(&dir, ext)).ok()).flatten();
        if let Some(b) = has(p.now.save, SAVE) {
            parts.push(("save", gz(&b)));
        }
        if let Some(b) = has(p.now.state, STATE) {
            parts.push(("state", b));
        }
        Some(pack(&p.now, &parts))
    }

    /// A device's progress. `base` is what it began with: if another device went on from there meanwhile, nothing
    /// is changed (Err) unless the person chose (`force`). What is replaced is kept.
    fn put(
        &self,
        id: &str,
        base: &str,
        force: bool,
        head: &Head,
        mut parts: Parts,
    ) -> Result<Moment, Option<Moment>> {
        let _one = ONE.lock().unwrap();
        let dir = self.folder(id).ok_or(None)?;
        let mut p = read(&dir).ok_or(None)?;
        let save = parts
            .remove("save")
            .and_then(|b| gunzip(&b, 4 << 20))
            .filter(|b| !b.is_empty());
        let state = parts.remove("state").filter(|b| !b.is_empty());
        let mut h = Sha256::new();
        for b in [&save, &state] {
            h.update((b.as_ref().map_or(0, Vec::len) as u64).to_le_bytes());
            h.update(b.as_deref().unwrap_or_default());
        }
        let rev = crate::update::hex(&h.finalize()[..8]);
        let same = p.now.rev == rev;
        if !p.now.rev.is_empty() && !same && p.now.rev != base && !force {
            return Err(Some(p.now));
        }
        if !p.now.rev.is_empty() && !same {
            let last = kept(&dir).last().map_or(0, |k| k.1.time);
            if force
                || p.now.rev != base
                || p.now.device != head.device
                || p.now.time - last >= APART
            {
                keep(&dir, &p.now);
            }
        }
        let bad = |e: std::io::Error| {
            say!("game", "{}: {e}", dir.display());
            None
        };
        if !same {
            for (ext, b) in [(SAVE, &save), (STATE, &state)] {
                let file = kind(&dir, ext);
                match b {
                    Some(b) => write(&file, b).map_err(bad)?,
                    None => _ = fs::remove_file(&file),
                }
            }
        }
        if let Some(b) = parts.remove("shot").filter(|b| b.starts_with(b"RIFF")) {
            write(&dir.join(SHOT), &b).map_err(bad)?;
        }
        p.now = Moment {
            rev,
            time: head.time.min(now_ms()),
            device: head.device.chars().take(60).collect(),
            seconds: head.seconds.max(if same { p.now.seconds } else { 0 }),
            save: save.is_some(),
            state: state.is_some(),
            shot: dir.join(SHOT).is_file(),
        };
        write(
            &dir.join("game.json"),
            &serde_json::to_vec_pretty(&p).unwrap(),
        )
        .map_err(bad)?;
        Ok(p.now)
    }

    /// saved by hand under a number: the last one counts, the one before is kept as well
    fn put_slot(&self, id: &str, slot: &str, head: &Head, mut parts: Parts) -> Option<Moment> {
        let _one = ONE.lock().unwrap();
        let dir = self.folder(id)?;
        let mut p = read(&dir)?;
        let b = parts.remove("state").filter(|b| !b.is_empty())?;
        let file = kind(&dir, &format!("ss{slot}"));
        let _ = fs::rename(
            &file,
            dir.join(format!("simpan cepat {slot}, sebelumnya.png")),
        );
        write(&file, &b).ok()?;
        let shot = parts.remove("shot").filter(|b| b.starts_with(b"RIFF"));
        if let Some(b) = &shot {
            let _ = write(&dir.join(format!("simpan cepat {slot}.webp")), b);
        }
        let m = Moment {
            rev: id_of(&b)[..16].into(),
            time: head.time.min(now_ms()),
            device: head.device.chars().take(60).collect(),
            seconds: head.seconds,
            state: true,
            shot: shot.is_some(),
            save: false,
        };
        p.slots.insert(slot.into(), m.clone());
        write(
            &dir.join("game.json"),
            &serde_json::to_vec_pretty(&p).unwrap(),
        )
        .ok()?;
        Some(m)
    }

    /// a kept progress becomes the present one; the present one is kept
    fn bring_back(&self, id: &str, name: &str) -> Option<Moment> {
        let _one = ONE.lock().unwrap();
        let dir = self.st.lock().unwrap().folders.get(id)?.clone();
        let (from, old) = kept(&dir)
            .into_iter()
            .find(|k| k.0.file_name().is_some_and(|n| n == name))?;
        let mut p = read(&dir)?;
        if !p.now.rev.is_empty() {
            keep(&dir, &p.now);
        }
        for (there, ext) in [(old.save, SAVE), (old.state, STATE)] {
            let file = kind(&dir, ext);
            if there {
                write(&file, &fs::read(kind(&from, ext)).ok()?).ok()?;
            } else {
                let _ = fs::remove_file(file);
            }
        }
        let _ = fs::remove_file(dir.join(SHOT));
        if let Ok(b) = fs::read(from.join(SHOT)) {
            write(&dir.join(SHOT), &b).ok()?;
        }
        p.now = old;
        write(
            &dir.join("game.json"),
            &serde_json::to_vec_pretty(&p).unwrap(),
        )
        .ok()?;
        Some(p.now)
    }

    pub async fn handle(self: &Arc<Self>, req: Req) -> Resp {
        let path = req.uri().path().trim_start_matches("/hs-game/").to_string();
        let parts: Vec<String> = path
            .split('/')
            .map(|s| {
                percent_encoding::percent_decode_str(s)
                    .decode_utf8_lossy()
                    .to_string()
            })
            .collect();
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let query = |key: &str| {
            let q = req.uri().query()?;
            q.split('&').find_map(|kv| {
                let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                (k == key).then(|| {
                    percent_encoding::percent_decode_str(v)
                        .decode_utf8_lossy()
                        .to_string()
                })
            })
        };
        // a page of another site cannot send this header, so it can change nothing here
        if req.method() != Method::GET && !req.headers().contains_key("x-hs") {
            return text(StatusCode::FORBIDDEN, "x-hs is missing");
        }
        if parts.get(1).is_some_and(|id| !valid_id(id)) {
            return text(StatusCode::NOT_FOUND, "no such game");
        }
        let gone = || text(StatusCode::NOT_FOUND, "not there");
        let me = self.clone();
        let own = |s: &str| s.to_string();
        match (req.method(), parts.as_slice()) {
            (&Method::GET, ["list"]) => {
                let looks = tokio::task::spawn_blocking(move || me.look());
                // the first time, or after many new files, that takes a while: the page asks again
                let _ = tokio::time::timeout(Duration::from_millis(1500), looks).await;
                json(self.list())
            }
            (&Method::GET, ["rom", id, n]) => {
                let (id, Ok(n)) = (own(id), n.parse()) else {
                    return gone();
                };
                let br = accepts_br(&req);
                let got = tokio::task::spawn_blocking(move || {
                    let b = me.piece(&id, n)?;
                    Some(if br { brotli(&b) } else { b })
                });
                let Some(b) = got.await.ok().flatten() else {
                    return gone();
                };
                let mut r = hyper::Response::new(full(b));
                set(&mut r, "content-type", "application/octet-stream");
                set(&mut r, "cache-control", "no-store"); // the page keeps it itself
                if br {
                    set(&mut r, "content-encoding", "br");
                }
                r
            }
            (&Method::PUT, ["rom"]) => {
                let name = query("name").unwrap_or_default();
                let tmp = self.dir.join(format!(".unggah-{}", random_token(6)));
                let r = receive(req, &tmp).await;
                if let Err(e) = r {
                    let _ = fs::remove_file(&tmp);
                    return text(StatusCode::PAYLOAD_TOO_LARGE, e);
                }
                match tokio::task::spawn_blocking(move || me.add(&name, &tmp)).await {
                    Ok(v) => json(v.to_string()),
                    Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
                }
            }
            (&Method::DELETE, ["rom", id]) => {
                let id = own(id);
                let ok = tokio::task::spawn_blocking(move || me.remove(&id))
                    .await
                    .unwrap_or(false);
                json(serde_json::json!({ "ok": ok }).to_string())
            }
            (&Method::POST, ["name", id]) => {
                self.rename(id, &query("name").unwrap_or_default());
                json("{\"ok\":true}")
            }
            // is there anything newer? A few bytes, asked before a game begins
            (&Method::GET, ["moment", id]) => {
                let dir = self.st.lock().unwrap().folders.get(*id).cloned();
                match dir.and_then(|d| read(&d)).filter(|p| !p.now.rev.is_empty()) {
                    Some(p) => json(serde_json::to_string(&p.now).unwrap()),
                    None => gone(),
                }
            }
            (&Method::GET, ["progress", id]) => {
                let id = own(id);
                match tokio::task::spawn_blocking(move || me.progress(&id))
                    .await
                    .ok()
                    .flatten()
                {
                    Some(b) => bytes(b),
                    None => gone(),
                }
            }
            (&Method::PUT, ["progress", id]) => {
                let (id, base, force) = (
                    own(id),
                    query("base").unwrap_or_default(),
                    query("force").is_some(),
                );
                let Some((head, parts)) = unpack(req).await else {
                    return text(StatusCode::BAD_REQUEST, "not a progress");
                };
                let done =
                    tokio::task::spawn_blocking(move || me.put(&id, &base, force, &head, parts));
                match done.await {
                    Ok(Ok(m)) => json(serde_json::to_string(&m).unwrap()),
                    Ok(Err(Some(m))) => {
                        let mut r = json(serde_json::to_string(&m).unwrap());
                        *r.status_mut() = StatusCode::CONFLICT;
                        r
                    }
                    _ => gone(),
                }
            }
            (&Method::GET, ["slot", id, slot @ ("1" | "2" | "3")]) => {
                let file = self
                    .st
                    .lock()
                    .unwrap()
                    .folders
                    .get(*id)
                    .map(|d| kind(d, &format!("ss{slot}")));
                match file.and_then(|f| fs::read(f).ok()) {
                    Some(b) => bytes(b),
                    None => gone(),
                }
            }
            (&Method::PUT, ["slot", id, slot @ ("1" | "2" | "3")]) => {
                let (id, slot) = (own(id), own(slot));
                let Some((head, parts)) = unpack(req).await else {
                    return text(StatusCode::BAD_REQUEST, "not a state");
                };
                let done =
                    tokio::task::spawn_blocking(move || me.put_slot(&id, &slot, &head, parts));
                match done.await.ok().flatten() {
                    Some(m) => json(serde_json::to_string(&m).unwrap()),
                    None => gone(),
                }
            }
            (&Method::GET, ["shot", id, rest @ ..]) => {
                let dir = self.st.lock().unwrap().folders.get(*id).cloned();
                let file = dir.and_then(|d| match rest {
                    [] => Some(d.join(SHOT)),
                    ["slot", n @ ("1" | "2" | "3")] => {
                        Some(d.join(format!("simpan cepat {n}.webp")))
                    }
                    ["lama", name] => kept(&d)
                        .into_iter()
                        .find(|k| k.0.file_name().is_some_and(|n| n == *name))
                        .map(|k| k.0.join(SHOT)),
                    _ => None,
                });
                let Some(b) = file.and_then(|f| fs::read(f).ok()) else {
                    return gone();
                };
                let mut r = hyper::Response::new(full(b));
                set(&mut r, "content-type", "image/webp");
                // asked for with its rev in the address
                set(
                    &mut r,
                    "cache-control",
                    "private, max-age=31536000, immutable",
                );
                r
            }
            (&Method::GET, ["lama", id]) => {
                let dir = self.st.lock().unwrap().folders.get(*id).cloned();
                let all: Vec<_> = dir
                    .map(|d| kept(&d))
                    .unwrap_or_default()
                    .into_iter()
                    .rev()
                    .map(|(p, m)| serde_json::json!({ "name": p.file_name().unwrap_or_default().to_string_lossy(), "moment": m }))
                    .collect();
                json(serde_json::Value::from(all).to_string())
            }
            (&Method::POST, ["lama", id, name]) => {
                let (id, name) = (own(id), own(name));
                match tokio::task::spawn_blocking(move || me.bring_back(&id, &name))
                    .await
                    .ok()
                    .flatten()
                {
                    Some(m) => json(serde_json::to_string(&m).unwrap()),
                    None => gone(),
                }
            }
            _ => gone(),
        }
    }
}

/// progress is written by one at a time
static ONE: Mutex<()> = Mutex::new(());

fn read(dir: &Path) -> Option<Progress> {
    let p: Progress = serde_json::from_slice(&fs::read(dir.join("game.json")).ok()?).ok()?;
    valid_id(&p.id).then_some(p)
}

/// the replaced ones, oldest first
fn kept(dir: &Path) -> Vec<(PathBuf, Moment)> {
    let mut all: Vec<(PathBuf, Moment)> = fs::read_dir(dir.join("Lama"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            Some((
                e.path(),
                serde_json::from_slice(&fs::read(e.path().join("game.json")).ok()?).ok()?,
            ))
        })
        .collect();
    all.sort_by_key(|k: &(PathBuf, Moment)| (k.1.time, k.0.clone()));
    all
}

/// puts the present progress into Lama
fn keep(dir: &Path, now: &Moment) {
    if kept(dir).iter().any(|k| k.1.rev == now.rev) {
        return; // brought back from there and not played since
    }
    let t = now.time.div_euclid(1000) + local_offset() * 60;
    let (d, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let at = format!(
        "{} {:02}.{:02}.{:02}",
        date_of(d),
        s / 3600,
        s % 3600 / 60,
        s % 60
    );
    let name = file_name(format!("{at} {}", now.device).trim());
    let to = (1..)
        .map(|n| {
            if n == 1 {
                name.clone()
            } else {
                format!("{name} ({n})")
            }
        })
        .map(|n| dir.join("Lama").join(n))
        .find(|p| !p.exists())
        .unwrap();
    if fs::create_dir_all(&to).is_err() {
        return;
    }
    for (there, file) in [
        (now.save, kind(dir, SAVE)),
        (now.state, kind(dir, STATE)),
        (now.shot, dir.join(SHOT)),
    ] {
        if there {
            let _ = fs::copy(&file, to.join(file.file_name().unwrap_or_default()));
        }
    }
    let _ = fs::write(
        to.join("game.json"),
        serde_json::to_vec_pretty(now).unwrap(),
    );
    let all = kept(dir);
    for (old, _) in all.iter().take(all.len().saturating_sub(KEPT)) {
        let _ = fs::remove_dir_all(old);
    }
}

fn files_in(dir: &Path, deep: u8) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().to_lowercase());
        if name.starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() && deep > 0 => out.extend(files_in(&p, deep - 1)),
            Ok(t) if t.is_file() && (system_of(&name).is_some() || name.ends_with(".zip")) => {
                out.push(p)
            }
            _ => (),
        }
    }
    out.sort();
    out
}

fn games_in(file: &Path) -> Vec<Game> {
    let name = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let game = |name: &str, b: &[u8], inner: Option<String>| {
        let system = system_of(name)?;
        genuine(system, b).then(|| Game {
            id: id_of(b),
            name: stem(name.rsplit(['/', '\\']).next().unwrap_or(name)).to_string(),
            system: system.into(),
            size: b.len() as u64,
            inner,
        })
    };
    if name.to_lowercase().ends_with(".zip") {
        let all = roms_in_zip(file);
        return all
            .iter()
            .filter_map(|(n, b)| game(n, b, Some(n.clone())))
            .collect();
    }
    if fs::metadata(file).map_or(true, |m| m.len() > LARGEST) {
        return vec![];
    }
    fs::read(file)
        .ok()
        .and_then(|b| game(&name, &b, None))
        .into_iter()
        .collect()
}

fn roms_in_zip(file: &Path) -> Vec<(String, Vec<u8>)> {
    let Some(mut z) = fs::File::open(file)
        .ok()
        .and_then(|f| zip::ZipArchive::new(std::io::BufReader::new(f)).ok())
    else {
        return vec![];
    };
    let mut out = vec![];
    for i in 0..z.len().min(2000) {
        let Ok(e) = z.by_index(i) else { continue };
        let name = e.name().to_string();
        if system_of(&name).is_none() || e.size() > LARGEST {
            continue;
        }
        let mut b = vec![];
        if e.take(LARGEST).read_to_end(&mut b).is_ok() {
            out.push((name, b));
        }
    }
    out
}

fn pack(m: &Moment, parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut v = serde_json::to_value(m).unwrap();
    v["parts"] = parts
        .iter()
        .map(|(n, b)| serde_json::json!([n, b.len()]))
        .collect();
    let mut out = v.to_string().into_bytes();
    out.push(b'\n');
    for (_, b) in parts {
        out.extend_from_slice(b);
    }
    out
}

fn split(b: &[u8]) -> Option<(Head, Parts)> {
    let end = b.iter().position(|c| *c == b'\n')?;
    let head: Head = serde_json::from_slice(&b[..end]).ok()?;
    let mut parts = Parts::new();
    let mut at = end + 1;
    for (name, size) in &head.parts {
        parts.insert(name.clone(), b.get(at..at.checked_add(*size)?)?.to_vec());
        at += size;
    }
    Some((head, parts))
}

async fn unpack(req: Req) -> Option<(Head, Parts)> {
    let b = http_body_util::Limited::new(req.into_body(), 8 << 20)
        .collect()
        .await
        .ok()?
        .to_bytes();
    split(&b)
}

async fn receive(req: Req, to: &Path) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let mut f = tokio::fs::File::create(to)
        .await
        .map_err(|e| e.to_string())?;
    let mut body = req.into_body().into_data_stream();
    let mut got = 0u64;
    while let Some(b) = body.next().await {
        let b = b.map_err(|e| e.to_string())?;
        got += b.len() as u64;
        // a zip may hold several
        if got > LARGEST * 4 {
            return Err("terlalu besar (paling besar 256 MB)".into());
        }
        f.write_all(&b).await.map_err(|e| e.to_string())?;
    }
    f.flush().await.map_err(|e| e.to_string())
}

fn accepts_br(req: &Req) -> bool {
    let a = req
        .headers()
        .get("accept-encoding")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    a.split(',')
        .any(|e| e.trim().split(';').next() == Some("br"))
}

fn brotli(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() / 2);
    let p = brotli::enc::BrotliEncoderParams {
        quality: 5,
        size_hint: b.len(),
        ..Default::default()
    };
    match brotli::BrotliCompress(&mut &b[..], &mut out, &p) {
        Ok(_) => out,
        Err(_) => vec![],
    }
}

fn bytes(b: Vec<u8>) -> Resp {
    let mut r = hyper::Response::new(full(b));
    set(&mut r, "content-type", "application/octet-stream");
    set(&mut r, "cache-control", "no-store");
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom(fill: u8, size: usize) -> Vec<u8> {
        let mut b: Vec<u8> = (0..size).map(|i| (i as u8).wrapping_mul(fill)).collect();
        b[0xb2] = 0x96;
        b
    }

    fn there(name: &str) -> (PathBuf, Arc<Games>) {
        let t = std::env::temp_dir().join(format!("hs-game-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(t.join("lain/sub")).unwrap();
        let g = Games::new(t.join("games"), vec![t.join("lain")]);
        (t, g)
    }

    fn listed(g: &Games) -> Vec<serde_json::Value> {
        let v: serde_json::Value = serde_json::from_str(&g.list()).unwrap();
        v["games"].as_array().unwrap().clone()
    }

    #[test]
    fn games_are_found_and_come_in_pieces() {
        let (t, g) = there("find");
        let (a, b) = (rom(3, 2_500_000), rom(5, 70_000));
        fs::write(t.join("lain/sub/Satu (USA).gba"), &a).unwrap();
        fs::write(t.join("lain/notes.txt"), "x").unwrap();
        fs::write(t.join("lain/bukan.gba"), "x").unwrap();
        let mut z = zip::ZipWriter::new(fs::File::create(t.join("lain/dua.zip")).unwrap());
        z.start_file("map/Dua.gba", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(&b).unwrap();
        z.finish().unwrap();
        g.look();
        let l = listed(&g);
        assert_eq!(l.len(), 2, "{l:?}");
        let id = |name: &str| {
            l.iter().find(|g| g["name"] == name).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let got: Vec<u8> = (0..3)
            .flat_map(|n| g.piece(&id("Satu (USA)"), n).unwrap())
            .collect();
        assert!(got == a && g.piece(&id("Satu (USA)"), 3).is_none());
        assert!(g.piece(&id("Dua"), 0).unwrap() == b);
        // added on the page: known ones are not stored twice, what is no game is refused
        let add = |name: &str, b: &[u8]| {
            let tmp = t.join("tmp");
            fs::write(&tmp, b).unwrap();
            g.add(name, &tmp)
        };
        assert_eq!(
            add("Satu lagi.gba", &a)["ids"][0],
            id("Satu (USA)").as_str()
        );
        assert_eq!(add("foto.jpg", b"JFIF")["refused"][0], "foto.jpg");
        let c = rom(7, 40_000);
        let r = add("../Tiga: besar?.gba", &c);
        assert!(t.join("games/ROM/Tiga_ besar_.gba").is_file(), "{r}");
        let three = r["ids"][0].as_str().unwrap().to_string();
        g.rename(&three, "Nama lain");
        assert!(listed(&g)
            .iter()
            .any(|g| g["name"] == "Nama lain" && g["own"] == true));
        // removed: only what was added here
        assert!(!g.remove(&id("Satu (USA)")) && g.remove(&three));
        assert_eq!(listed(&g).len(), 2);
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn progress_follows_and_is_never_lost() {
        let (t, g) = there("save");
        fs::write(t.join("lain/Judul.gba"), rom(3, 50_000)).unwrap();
        g.look();
        let id = listed(&g)[0]["id"].as_str().unwrap().to_string();
        let now = now_ms();
        let send = |base: &str, force, device: &str, time, save: &str, state: &str| {
            let head = Head {
                time,
                device: device.into(),
                seconds: 60,
                parts: vec![],
            };
            let parts = Parts::from([
                (
                    "save".into(),
                    if save.is_empty() {
                        vec![]
                    } else {
                        gz(save.as_bytes())
                    },
                ),
                ("state".into(), state.as_bytes().to_vec()),
                ("shot".into(), b"RIFFxx".to_vec()),
            ]);
            g.put(&id, base, force, &head, parts)
        };
        let one = send("", false, "HP", now - 9_000_000, "save 1", "state 1").unwrap();
        assert!(one.save && one.state && one.shot);
        // the laptop goes on from there
        let (head, parts) = split(&g.progress(&id).unwrap()).unwrap();
        assert_eq!(
            (head.device.as_str(), gunzip(&parts["save"], 99).unwrap()),
            ("HP", b"save 1".to_vec())
        );
        let two = send(&one.rev, false, "Laptop", now - 8_000_000, "save 2", "").unwrap();
        assert!(!two.state && split(&g.progress(&id).unwrap()).unwrap().1.len() == 1);
        // the phone played on without a line from the first one: asked, nothing lost
        assert_eq!(
            send(&one.rev, false, "HP", now, "save 1b", "s")
                .unwrap_err()
                .unwrap(),
            two
        );
        let dir = t.join("games/Simpanan/Judul");
        assert_eq!(fs::read_to_string(dir.join("Judul.sav")).unwrap(), "save 2");
        // the same once more is no conflict
        assert_eq!(
            send(&one.rev, false, "Laptop", now - 7_999_000, "save 2", "")
                .unwrap()
                .rev,
            two.rev
        );
        let three = send(&one.rev, true, "HP", now, "save 1b", "s").unwrap();
        let old = kept(&dir);
        assert_eq!(
            old.iter().map(|k| k.1.device.as_str()).collect::<Vec<_>>(),
            ["HP", "Laptop"]
        );
        // the laptop's comes back, and the phone's is kept
        let name = old[1].0.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(g.bring_back(&id, &name).unwrap().rev, two.rev);
        assert_eq!(fs::read_to_string(dir.join("Judul.sav")).unwrap(), "save 2");
        assert_eq!(kept(&dir).last().unwrap().1.rev, three.rev);
        // one device that goes on and on fills nothing
        let mut rev = two.rev;
        for i in 0..50 {
            rev = send(
                &rev,
                false,
                "Laptop",
                now - 100_000 + i * 1000,
                &format!("save {i}"),
                "",
            )
            .unwrap()
            .rev;
        }
        assert!(kept(&dir).len() <= 5, "{}", kept(&dir).len());
        // after a new start it is all still known, also when the game is gone
        fs::remove_file(t.join("lain/Judul.gba")).unwrap();
        let again = Games::new(t.join("games"), vec![]);
        again.look();
        let l = listed(&again);
        assert!(
            l.len() == 1 && l[0]["gone"] == true && l[0]["progress"]["rev"] == rev.as_str(),
            "{l:?}"
        );
        let _ = fs::remove_dir_all(&t);
    }
}
