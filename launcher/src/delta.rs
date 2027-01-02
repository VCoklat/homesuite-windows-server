//! An update of a part from what is here already and only what differs (build/deltas.py): 1 MB for the launcher instead of 10.
//! Nothing of it counts unless the whole part then has the hash that the release tells; else the part is fetched whole.
use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path};

use sha2::{Digest, Sha256};

/// no program of ours comes near this
const LARGEST: u64 = 400 << 20;

fn number(r: &mut dyn Read) -> Result<u64, String> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(u64::from_le_bytes(b))
}

/// bsdiff writes its numbers as a size and a sign
fn signed(b: &[u8]) -> i64 {
    let n = u64::from_le_bytes(b.try_into().unwrap());
    let v = (n & !(1 << 63)) as i64;
    if n >> 63 == 1 {
        -v
    } else {
        v
    }
}

/// The new file from the old one and its patch, written to `out`.
fn apply(old: &[u8], patch: &mut dyn Read, size: u64, out: &mut dyn Write) -> Result<(), String> {
    let mut p = brotli::Decompressor::new(patch, 1 << 16);
    let (control, extra, diff) = (number(&mut p)?, number(&mut p)?, number(&mut p)?);
    if control % 24 != 0
        || size > LARGEST
        || control > LARGEST
        || extra.checked_add(diff) != Some(size)
    {
        return Err("the patch does not fit".into());
    }
    let mut read = |n: u64| -> Result<Vec<u8>, String> {
        let mut b = vec![];
        (&mut p)
            .take(n)
            .read_to_end(&mut b)
            .map_err(|e| e.to_string())?;
        if b.len() as u64 == n {
            Ok(b)
        } else {
            Err("the patch is cut off".into())
        }
    };
    let (control, extra) = (read(control)?, read(extra)?);
    let (mut at, mut ex, mut left) = (0i64, 0usize, diff);
    let mut b = vec![0u8; 1 << 16];
    for c in control.chunks_exact(24) {
        let (add, copy, skip) = (signed(&c[..8]), signed(&c[8..16]), signed(&c[16..]));
        if add < 0 || copy < 0 || add as u64 > left {
            return Err("the patch makes no sense".into());
        }
        left -= add as u64;
        let mut n = add as usize;
        while n > 0 {
            let k = n.min(b.len());
            p.read_exact(&mut b[..k]).map_err(|e| e.to_string())?;
            for x in &mut b[..k] {
                // (beyond its ends the old file counts as nothing)
                if let Some(o) = usize::try_from(at).ok().and_then(|i| old.get(i)) {
                    *x = x.wrapping_add(*o);
                }
                at += 1;
            }
            out.write_all(&b[..k]).map_err(|e| e.to_string())?;
            n -= k;
        }
        let to = ex.checked_add(copy as usize).filter(|t| *t <= extra.len());
        let to = to.ok_or("the patch makes no sense")?;
        out.write_all(&extra[ex..to]).map_err(|e| e.to_string())?;
        ex = to;
        at = at.checked_add(skip).ok_or("the patch makes no sense")?;
    }
    if left != 0 || ex != extra.len() {
        return Err("the patch is not used up".into());
    }
    Ok(())
}

/// Builds a part's files below `dest` from those below `root` and the delta. `hash`: of the part, as components.py makes it.
pub fn build(root: &Path, delta: &Path, dest: &Path, hash: &str) -> Result<(), String> {
    let f = fs::File::open(delta).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
    let what: Vec<serde_json::Value> =
        serde_json::from_reader(z.by_name("delta.json").map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut all = Sha256::new();
    for (i, w) in what.iter().enumerate() {
        let path = w["path"].as_str().unwrap_or("");
        let inside = Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
        if path.is_empty() || !inside {
            return Err(format!("{path}: not a path of this folder"));
        }
        let (from, to) = (root.join(path), dest.join(path));
        let _ = fs::create_dir_all(to.parent().unwrap());
        let wrong = |e: std::io::Error| format!("{path}: {e}");
        match w["how"].as_str() {
            Some("same") => {
                fs::copy(&from, &to).map_err(wrong)?;
            }
            Some("patch") => {
                let old = fs::read(&from).map_err(wrong)?;
                let mut p = z
                    .by_name(&format!("{i}.patch"))
                    .map_err(|e| e.to_string())?;
                let mut out = BufWriter::new(fs::File::create(&to).map_err(wrong)?);
                apply(&old, &mut p, w["size"].as_u64().unwrap_or(0), &mut out)
                    .map_err(|e| format!("{path}: {e}"))?;
                out.flush().map_err(wrong)?;
            }
            Some("whole") => {
                let mut p = z.by_name(&format!("{i}.file")).map_err(|e| e.to_string())?;
                let mut out = fs::File::create(&to).map_err(wrong)?;
                std::io::copy(&mut p, &mut out).map_err(wrong)?;
            }
            _ => return Err(format!("{path}: unknown")),
        }
        let mut h = Sha256::new();
        std::io::copy(&mut fs::File::open(&to).map_err(wrong)?, &mut h).map_err(wrong)?;
        all.update(path.as_bytes());
        all.update(b"\0");
        all.update(h.finalize());
    }
    if crate::update::hex(&all.finalize()) != hash {
        return Err("what came out is not the new version (a file here was changed)".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// made by build/deltas.py (launcher/src/delta-uji.py) from a program of numbers
    #[test]
    fn a_part_from_its_differences() {
        let d = std::env::temp_dir().join(format!("hs-delta-{}", std::process::id()));
        let (old, new) = (d.join("old"), d.join("new"));
        fs::create_dir_all(old.join("bin")).unwrap();
        let was: Vec<u8> = (0..60_000u32)
            .flat_map(|i| (i.wrapping_mul(2_654_435_761)).to_le_bytes())
            .collect();
        fs::write(old.join("bin/a.exe"), &was).unwrap();
        fs::write(old.join("same.txt"), "as it was").unwrap();
        let zip = d.join("delta.zip");
        fs::write(&zip, include_bytes!("delta-uji.zip")).unwrap();
        let hash = include_str!("delta-uji.txt").trim();
        build(&old, &zip, &new, hash).unwrap();
        let mut now = was.clone();
        now[100_000..100_004].copy_from_slice(b"HALO");
        now.splice(150_000..150_000, *b"something new in the middle");
        now.truncate(200_000);
        assert!(fs::read(new.join("bin/a.exe")).unwrap() == now);
        assert_eq!(fs::read(new.join("neu.txt")).unwrap(), b"new here");
        assert_eq!(fs::read(new.join("same.txt")).unwrap(), b"as it was");
        // a file that somebody changed: the part has to come whole
        fs::write(old.join("same.txt"), "changed").unwrap();
        assert!(build(&old, &zip, &new, hash).is_err());
        fs::write(old.join("bin/a.exe"), &was[..1000]).unwrap();
        assert!(build(&old, &zip, &new, hash).is_err());
        assert!(build(&old, &zip, &new, "").is_err());
        let _ = fs::remove_dir_all(d);
    }

    /// by hand, with real releases: DELTA_UJI="<folder of the old one> <delta> <hash of the new one>"
    #[test]
    fn a_real_one() {
        let Ok(v) = std::env::var("DELTA_UJI") else {
            return;
        };
        let l: Vec<&str> = v.split(' ').collect();
        let d = std::env::temp_dir().join(format!("hs-delta-real-{}", std::process::id()));
        let t = std::time::Instant::now();
        build(Path::new(l[0]), Path::new(l[1]), &d, l[2]).unwrap();
        println!("built in {:?}", t.elapsed());
        let _ = fs::remove_dir_all(d);
    }
}
