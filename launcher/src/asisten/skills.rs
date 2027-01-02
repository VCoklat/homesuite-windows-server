//! Skills: folders with a SKILL.md that says how a kind of work is done, as other assistants use them too. The model is
//! told their names, and reads one when the work fits. What is in them is read, never run.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use std::sync::OnceLock;

use regex_lite::Regex;
use serde_json::{json, Value};

/// Those that come with HomeSuite: like any other, with lines more that tell which questions they fit. "cocok": surely;
/// "mungkin": unless what stands in "bukan" is there too (a word that means something else as often: kartu, rencana, error).
/// A skill of the person's own may have them too.
const OURS: &[&str] = &[
    include_str!("skill/riset-mendalam.md"),
    include_str!("skill/cek-fakta.md"),
    include_str!("skill/tulisan-ilmiah.md"),
    include_str!("skill/dokumen-word.md"),
    include_str!("skill/excel.md"),
    include_str!("skill/presentasi.md"),
    include_str!("skill/rangkum-notulen.md"),
    include_str!("skill/tulis-pesan.md"),
    include_str!("skill/telaah-jurnal.md"),
    include_str!("skill/analisis-data.md"),
    include_str!("skill/bantuan-kode.md"),
    include_str!("skill/desain-gambar.md"),
    include_str!("skill/rencana-keputusan.md"),
    include_str!("skill/tutor.md"),
    include_str!("skill/terjemahan.md"),
];

/// what the work ends in: one of these may stand beside another skill ("riset ..., lalu buat presentasinya")
const ENDS_IN: &[&str] = &[
    "dokumen-word",
    "excel",
    "presentasi",
    "desain-gambar",
    "terjemahan",
    "tulis-pesan",
];

/// which questions a skill fits
#[derive(Default)]
struct Fits {
    surely: Option<Regex>,
    maybe: Option<Regex>,
    never: Option<Regex>,
}

impl Fits {
    fn of(head: &str) -> Fits {
        let line = |k: &str| {
            let l = head.lines().find_map(|l| l.strip_prefix(k))?;
            Regex::new(l.trim()).ok()
        };
        Fits {
            surely: line("cocok: "),
            maybe: line("mungkin: "),
            never: line("bukan: "),
        }
    }

    /// `asked` in small letters
    fn fit(&self, asked: &str) -> bool {
        let is = |r: &Option<Regex>| r.as_ref().is_some_and(|r| r.is_match(asked));
        is(&self.surely) || is(&self.maybe) && !is(&self.never)
    }
}

struct Ours {
    skill: Skill,
    text: &'static str,
    fits: Fits,
}

fn ours() -> &'static [Ours] {
    static L: OnceLock<Vec<Ours>> = OnceLock::new();
    L.get_or_init(|| {
        let one = |t: &&'static str| {
            let (name, about, at) = head(t)?;
            Some(Ours {
                skill: Skill {
                    name,
                    about,
                    folder: PathBuf::new(),
                },
                text: t[at..].trim(),
                fits: Fits::of(&t[..at]),
            })
        };
        OURS.iter().filter_map(one).collect()
    })
}

/// The person's own first, then ours: without those that are switched off, and those that the person has replaced by
/// one of the same name
pub fn all(dir: &Path, off: &[String]) -> Vec<Skill> {
    let mut l = list(dir);
    let more: Vec<Skill> = ours()
        .iter()
        .map(|o| &o.skill)
        .filter(|s| !off.contains(&s.name) && !l.iter().any(|x| plain(&x.name) == s.name))
        .cloned()
        .collect();
    l.extend(more);
    l
}

/// how the work is done that is asked for, if one of ours fits: it is short, and given at once, since a small model
/// seldom thinks of looking for it. One of the person's own goes first. Two at most, the second for what it ends in.
pub fn guide(l: &[Skill], asked: &str) -> Option<String> {
    let a = asked.to_lowercase();
    if a.split_whitespace().count() < 2 {
        return None;
    }
    let say = |name: &str, text: &str| format!("Panduan kerja \"{name}\":\n{text}");
    let mut out: Vec<String> = l
        .iter()
        .filter(|s| !s.folder.as_os_str().is_empty())
        .find_map(|s| own_guide(s, &a))
        .map(|(s, t)| say(&s.name, &t))
        .into_iter()
        .collect();
    let here = |o: &&Ours| l.iter().any(|s| *s == o.skill);
    for o in ours().iter().filter(here).filter(|o| o.fits.fit(&a)) {
        if out.len() == 2 {
            break;
        }
        if out.is_empty() || ENDS_IN.contains(&o.skill.name.as_str()) {
            out.push(say(&o.skill.name, o.text));
        }
    }
    (!out.is_empty()).then(|| out.join("\n\n"))
}

/// A skill of the person's own that fits what is asked (`asked` in small letters): by its "cocok" line, or else because
/// all words of its name are there, two at least. A long one is to be read with the tool.
fn own_guide<'a>(s: &'a Skill, asked: &str) -> Option<(&'a Skill, String)> {
    let t = fs::read_to_string(s.folder.join("SKILL.md")).ok()?;
    let (_, _, at) = head(&t)?;
    let fits = Fits::of(&t[..at]);
    let yes = if fits.surely.is_some() || fits.maybe.is_some() {
        fits.fit(asked)
    } else {
        let said: Vec<&str> = asked.split(|c: char| !c.is_alphanumeric()).collect();
        let name = s.name.to_lowercase();
        let l: Vec<&str> = name
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        l.len() > 1 && l.iter().all(|w| said.contains(w))
    };
    let text = t[at..].trim();
    yes.then(|| {
        let t = if text.chars().count() <= 2000 {
            text.to_string()
        } else {
            format!(
                "panggil pakai_skill dengan nama \"{}\" dulu, lalu ikuti.",
                s.name
            )
        };
        (s, t)
    })
}

/// a skill may be so large, and hold so many files
const LARGE: u64 = 20 << 20;
const FILES: usize = 400;
/// so much of a file is read at once, in letters
const PIECE: usize = 6000;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub about: String,
    /// nothing: it comes with HomeSuite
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

/// for the page: ours too where they are switched off
pub fn told(l: &[Skill]) -> Value {
    let own = l.iter().filter(|s| !s.folder.as_os_str().is_empty());
    let own = own.map(|s| json!({"name": s.name, "about": s.about, "id": s.folder.file_name().map(|n| n.to_string_lossy())}));
    let ours = ours().iter().map(|o| {
        json!({"name": o.skill.name, "about": o.skill.about, "ours": true, "on": l.contains(&o.skill)})
    });
    own.chain(ours).collect()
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
    if let Some(o) = ours().iter().find(|o| o.skill == *s) {
        return Ok(format!("Skill {}:\n{}", s.name, o.text));
    }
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
    fn ours_fit() {
        let none = std::env::temp_dir().join("hs-tidak-ada");
        let l = all(&none, &[]);
        assert_eq!((l.len(), ours().len()), (OURS.len(), OURS.len()));
        for (t, name) in [
            ("riset tentang pasar sagu di Papua", "riset-mendalam"),
            ("cek fakta: minum es bikin flu", "cek-fakta"),
            ("buatkan proposal acara seminar dalam Word", "dokumen-word"),
            ("sekarang anggarannya dalam Excel", "excel"),
            (
                "terakhir, buat presentasinya dalam PowerPoint",
                "presentasi",
            ),
            ("buat notulen rapat tadi", "rangkum-notulen"),
            ("tuliskan balasan email untuk dosen", "tulis-pesan"),
            ("telaah jurnal exosome yang kemarin", "telaah-jurnal"),
            ("parafrase paragraf ini", "tulisan-ilmiah"),
            ("uji statistik apa untuk tiga kelompok?", "analisis-data"),
            ("kenapa python saya error ini", "bantuan-kode"),
            ("buatkan poster lomba", "desain-gambar"),
            ("mending S3 atau kerja dulu?", "rencana-keputusan"),
            ("buat kuis biologi sel", "tutor"),
            ("terjemahkan ke Inggris: apa kabar", "terjemahan"),
        ] {
            let g = guide(&l, t).unwrap_or_default();
            assert!(
                g.starts_with(&format!("Panduan kerja \"{name}\"")),
                "{t}: {g:.60}"
            );
        }
        // words that mean something else here
        for t in [
            "kartu ATM saya hilang, harus gimana?",
            "presentasi besok jam berapa?",
            "apa benar besok libur?",
            "ada rencana apa besok?",
            "koma error lagi nih",
            "cek dengan teliti ya alamatnya",
        ] {
            assert!(guide(&l, t).is_none(), "{t}: {:?}", guide(&l, t));
        }
        // the one for the work, and the one for what it ends in
        for (t, a, b) in [
            (
                "riset harga kopi lalu buat presentasinya",
                "riset-mendalam",
                "presentasi",
            ),
            (
                "buatkan makalah tentang sel dalam Word",
                "tulisan-ilmiah",
                "dokumen-word",
            ),
            (
                "terjemahkan abstrak ini ke Inggris",
                "tulisan-ilmiah",
                "terjemahan",
            ),
        ] {
            let g = guide(&l, t).unwrap_or_default();
            let of = |n: &str| g.find(&format!("Panduan kerja \"{n}\""));
            assert!(of(a) == Some(0) && of(b).is_some(), "{t}: {g:.60}");
        }
        for (t, name) in [
            ("buatkan kartu hafalan biologi sel", "tutor"),
            ("resume pdf ini dong", "rangkum-notulen"),
            ("bantu buat rencana belajar", "rencana-keputusan"),
            ("apakah benar minum es bikin flu", "cek-fakta"),
            ("lebih baik belajar python atau excel?", "rencana-keputusan"),
        ] {
            let g = guide(&l, t).unwrap_or_default();
            assert!(
                g.starts_with(&format!("Panduan kerja \"{name}\""))
                    && g.matches("Panduan kerja").count() == 1,
                "{t}: {g:.60}"
            );
        }
        for t in [
            "besok jadwalku apa?",
            "kirim WA ke Rina: ok",
            "halo",
            "cuaca besok gimana",
        ] {
            assert!(guide(&l, t).is_none(), "{t}");
        }
        for o in ours() {
            assert!(o.text.len() < 2000 && plain(&o.skill.name) == o.skill.name);
        }
        let l = all(&none, &["excel".into()]);
        assert!(guide(&l, "buat tabel di excel").is_none() && l.len() + 1 == OURS.len());
        assert!(read(&l, "presentasi", "", 1)
            .unwrap()
            .contains("buat_dokumen"));
        let v = told(&l);
        let on = |n: &str| {
            v.as_array()
                .unwrap()
                .iter()
                .find(|s| s["name"] == n)
                .unwrap()["on"]
                .clone()
        };
        assert!(on("excel") == false && on("tutor") == true);
        // all of them are told of
        assert_eq!(for_rules(&all(&none, &[])).lines().count(), OURS.len());
    }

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
        // it fits by its name, and goes first
        let g = guide(&l, "buatkan laporan kunjungan kemarin").unwrap();
        assert!(
            g.starts_with("Panduan kerja \"Laporan Kunjungan\":\n# Langkah"),
            "{g}"
        );
        assert!(guide(&l, "laporan hari ini apa saja").is_none());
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
