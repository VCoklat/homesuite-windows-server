//! Skills: folders with a SKILL.md that says how a kind of work is done, as other assistants use them too. The model is
//! told their names, and reads one when the work fits. What is in them is read, never run.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// a skill may be so large, and hold so many files
const LARGE: u64 = 20 << 20;
const FILES: usize = 400;
/// so much of a file is read at once, in letters
const PIECE: usize = 6000;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub about: String,
    pub folder: PathBuf,
}

/// the head of a SKILL.md: name and description, and where the text begins
fn head(t: &str) -> Option<(String, String, usize)> {
    let t0 = t.trim_start_matches('\u{feff}');
    let skip = t.len() - t0.len();
    let rest = t0.strip_prefix("---")?;
    let end = rest.find("\n---")?;
    let (mut name, mut about, mut last) = (String::new(), String::new(), "");
    for l in rest[..end].lines() {
        let own = !l.starts_with([' ', '\t']);
        if let Some((k, v)) = l.split_once(':').filter(|_| own) {
            last = match k.trim() {
                "name" => "name",
                "description" => "about",
                _ => "",
            };
            let v = v.trim();
            // a longer text begins on the next line
            let v = if ["|", ">", "|-", ">-", ""].contains(&v) {
                ""
            } else {
                v.trim_matches(['"', '\''])
            };
            match last {
                "name" => name = v.into(),
                "about" => about = v.into(),
                _ => {}
            }
        } else if last == "about" {
            about = format!("{about} {}", l.trim())
                .trim()
                .trim_matches('"')
                .into();
        }
    }
    let body = skip + 3 + end + 4;
    (!name.is_empty()).then_some((name, about, body))
}

fn plain(name: &str) -> String {
    let t: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(64)
        .collect();
    t.trim_matches('-').into()
}

pub fn list(dir: &Path) -> Vec<Skill> {
    let mut l: Vec<Skill> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let t = fs::read_to_string(e.path().join("SKILL.md")).ok()?;
            let (name, about, _) = head(&t)?;
            Some(Skill {
                name,
                about,
                folder: e.path(),
            })
        })
        .collect();
    l.sort_by(|a, b| a.name.cmp(&b.name));
    l
}

pub fn told(l: &[Skill]) -> Value {
    l.iter()
        .map(|s| json!({"name": s.name, "about": s.about, "id": s.folder.file_name().map(|n| n.to_string_lossy())}))
        .collect()
}

/// what the model is told of them
pub fn for_rules(l: &[Skill]) -> String {
    let mut out = String::new();
    for s in l.iter().take(30) {
        let about: String = s.about.chars().take(170).collect();
        out.push_str(&format!("- {}: {about}\n", s.name));
        if out.len() > 3000 {
            break;
        }
    }
    out
}

/// the skill that is named in what was asked: "pakai skill laporan-kunjungan"
pub fn named<'a>(l: &'a [Skill], asked: &str) -> Option<&'a Skill> {
    let a = asked.to_lowercase();
    if !a.contains("skill") && !a.starts_with('/') {
        return None;
    }
    let flat = |t: &str| t.to_lowercase().replace(['-', '_'], " ");
    let a = flat(&a);
    l.iter()
        .filter(|s| a.contains(&flat(&s.name)))
        .max_by_key(|s| s.name.len())
}

/// what stands in a skill, or in one of its files, piece by piece
pub fn read(l: &[Skill], name: &str, file: &str, piece: usize) -> Result<String, String> {
    let want = plain(name);
    let Some(s) = l.iter().find(|s| plain(&s.name) == want) else {
        let l: Vec<&str> = l.iter().map(|s| s.name.as_str()).collect();
        return Err(format!(
            "tidak ada skill {name}. Yang ada: {}",
            l.join(", ")
        ));
    };
    let file = if file.is_empty() { "SKILL.md" } else { file };
    let root = s.folder.canonicalize().map_err(|e| e.to_string())?;
    let p = root
        .join(file)
        .canonicalize()
        .map_err(|_| format!("tidak ada file {file} di skill itu"))?;
    if !p.starts_with(&root) || !p.is_file() {
        return Err(format!("tidak ada file {file} di skill itu"));
    }
    let t = fs::read_to_string(&p).map_err(|_| "file itu bukan tulisan")?;
    let t = if file == "SKILL.md" {
        head(&t).map_or(t.as_str(), |h| &t[h.2..])
    } else {
        &t
    };
    let all: Vec<char> = t.trim().chars().collect();
    let n = all.len().div_ceil(PIECE).max(1);
    let i = piece.clamp(1, n);
    let part: String = all[(i - 1) * PIECE..(i * PIECE).min(all.len())]
        .iter()
        .collect();
    let mut out = format!("Skill {}, {file}", s.name);
    if n > 1 {
        out.push_str(&format!(" (bagian {i} dari {n})"));
    }
    out.push_str(&format!(":\n{part}"));
    if i < n {
        out.push_str(&format!(
            "\n\n(masih ada: panggil pakai_skill lagi dengan bagian {})",
            i + 1
        ));
    }
    if file == "SKILL.md" && i == n {
        let mut l = vec![];
        files(&root, &root, &mut l);
        l.retain(|f| f != "SKILL.md");
        if !l.is_empty() {
            l.truncate(40);
            out.push_str(&format!("\n\nFile lain di skill ini (baca dengan berkas): {}\nSkrip di dalamnya tidak bisa dijalankan di sini; kerjakan maksudnya dengan alat yang ada.", l.join(", ")));
        }
    }
    Ok(out)
}

fn files(root: &Path, at: &Path, l: &mut Vec<String>) {
    for e in fs::read_dir(at).into_iter().flatten().flatten() {
        let p = e.path();
        if e.file_type().is_ok_and(|t| t.is_symlink()) || l.len() > FILES {
            continue;
        }
        if p.is_dir() {
            files(root, &p, l);
        } else if let Ok(r) = p.strip_prefix(root) {
            l.push(r.to_string_lossy().replace('\\', "/"));
        }
    }
    l.sort();
}

/// all skills in a file (.zip, .skill, or a SKILL.md itself), put into `dir`: their names
pub fn install(dir: &Path, bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut all: Vec<(PathBuf, Vec<u8>)> = vec![];
    if bytes.starts_with(b"PK") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let mut size = 0;
        for i in 0..z.len() {
            let f = z.by_index(i).map_err(|e| e.to_string())?;
            // nothing outside of the folder
            let Some(p) = f.enclosed_name() else { continue };
            if f.is_dir() {
                continue;
            }
            let mut b = vec![];
            f.take(LARGE + 1)
                .read_to_end(&mut b)
                .map_err(|e| e.to_string())?;
            size += b.len() as u64;
            if size > LARGE || all.len() > FILES * 4 {
                return Err("skill-nya terlalu besar (paling besar 20 MB)".into());
            }
            all.push((p, b));
        }
    } else {
        all.push(("SKILL.md".into(), bytes.to_vec()));
    }
    put(dir, all)
}

/// those in a folder of this PC
pub fn install_from(dir: &Path, from: &Path) -> Result<Vec<String>, String> {
    if from.is_file() {
        if fs::metadata(from).map_or(true, |m| m.len() > LARGE) {
            return Err("skill-nya terlalu besar (paling besar 20 MB)".into());
        }
        return install(dir, &fs::read(from).map_err(|e| e.to_string())?);
    }
    if !from.is_dir() {
        return Err("folder atau file itu tidak ada di PC ini".into());
    }
    let (mut l, mut all, mut size) = (vec![], vec![], 0);
    files(from, from, &mut l);
    for f in l {
        let p = from.join(&f);
        size += fs::metadata(&p).map_or(0, |m| m.len());
        if size > LARGE {
            return Err("isi folder itu terlalu besar (paling besar 20 MB)".into());
        }
        all.push((f.into(), fs::read(&p).map_err(|e| e.to_string())?));
    }
    put(dir, all)
}

fn put(dir: &Path, all: Vec<(PathBuf, Vec<u8>)>) -> Result<Vec<String>, String> {
    let mut names = vec![];
    for (p, b) in &all {
        if p.file_name().map_or(true, |n| n != "SKILL.md") {
            continue;
        }
        let Some((name, _, _)) = head(&String::from_utf8_lossy(b)) else {
            return Err(
                "SKILL.md-nya tidak punya name dan description di antara dua baris ---".into(),
            );
        };
        let id = plain(&name);
        if id.is_empty() {
            return Err(format!("nama skill \"{name}\" tidak bisa dipakai"));
        }
        let from = p.parent().unwrap_or(Path::new(""));
        // the new one is whole before the old one goes
        let (to, new) = (dir.join(&id), dir.join(format!(".{id}.baru")));
        let _ = fs::remove_dir_all(&new);
        for (q, b) in all
            .iter()
            .filter_map(|(q, b)| q.strip_prefix(from).ok().map(|q| (q, b)))
        {
            let q = new.join(q);
            fs::create_dir_all(q.parent().unwrap_or(&new)).map_err(|e| e.to_string())?;
            fs::write(q, b).map_err(|e| e.to_string())?;
        }
        let _ = fs::remove_dir_all(&to);
        fs::rename(&new, &to).map_err(|e| e.to_string())?;
        names.push(name);
    }
    if names.is_empty() {
        return Err("tidak ada SKILL.md di situ".into());
    }
    Ok(names)
}

pub fn remove(dir: &Path, id: &str) -> Result<(), String> {
    if id.is_empty() || plain(id) != id {
        return Err("tidak dikenal".into());
    }
    fs::remove_dir_all(dir.join(id)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn put_in_and_read() {
        let d = std::env::temp_dir().join(format!("hs-skill-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let md = "---\nname: Laporan Kunjungan\ndescription: >\n  Cara menulis laporan\n  kunjungan klien\nlicense: MIT\n---\n# Langkah\nTulis singkat.";
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        let o = zip::write::SimpleFileOptions::default();
        for (n, t) in [
            ("x/SKILL.md", md),
            ("x/ref/contoh.md", "contoh"),
            ("../jahat.md", "x"),
        ] {
            z.start_file(n, o).unwrap();
            z.write_all(t.as_bytes()).unwrap();
        }
        let b = z.finish().unwrap().into_inner();
        assert_eq!(install(&d, &b).unwrap(), ["Laporan Kunjungan"]);
        assert!(!d.join("../jahat.md").exists());
        let l = list(&d);
        assert_eq!(l[0].about, "Cara menulis laporan kunjungan klien");
        assert!(for_rules(&l).starts_with("- Laporan Kunjungan: Cara"));
        let t = read(&l, "laporan-kunjungan", "", 1).unwrap();
        assert!(t.contains("# Langkah") && t.contains("ref/contoh.md") && !t.contains("license"));
        assert!(read(&l, "laporan kunjungan", "ref/contoh.md", 1)
            .unwrap()
            .ends_with("contoh"));
        for f in ["../../etc/passwd", "/etc/passwd", "tidak.md"] {
            assert!(read(&l, "laporan kunjungan", f, 1).is_err(), "{f}");
        }
        assert!(named(&l, "pakai skill laporan kunjungan untuk PT Maju").is_some());
        assert!(named(&l, "buatkan laporan kunjungan").is_none());
        assert!(install(&d, b"halo").is_err() && remove(&d, "..").is_err());
        // a long one comes in pieces
        install(
            &d,
            format!(
                "---\nname: panjang\ndescription: x\n---\n{}",
                "kata ".repeat(3000)
            )
            .as_bytes(),
        )
        .unwrap();
        let l = list(&d);
        assert!(read(&l, "panjang", "", 1)
            .unwrap()
            .contains("bagian 1 dari 3"));
        assert!(!read(&l, "panjang", "", 3).unwrap().contains("masih ada"));
        remove(&d, "panjang").unwrap();
        assert_eq!(list(&d).len(), 1);
        let _ = fs::remove_dir_all(&d);
    }
}
