//! Once per version, in the background at low priority: a .gz copy next to each larger text file of
//! the web apps, sent as is to browsers that take gzip. The editors are 100+ MB, so this saves the PC
//! from compressing them again for every phone, and the zip download stays smaller.
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::say;

fn compressible(p: &Path) -> bool {
    let s = p.to_string_lossy().replace('\\', "/");
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "js" | "mjs"
            | "css"
            | "json"
            | "html"
            | "svg"
            | "wasm"
            | "txt"
            | "ttf"
            | "otf"
            | "ico"
            | "xml"
            | "webmanifest"
    ) || (s.contains("/fonts/")
        && p.file_name()
            .map(|n| n.to_string_lossy().chars().all(|c| c.is_ascii_digit()))
            .unwrap_or(false))
}

pub fn run(root: &Path, dirs: &[&str]) {
    crate::util::background_thread();
    let stamp = fs::read_to_string(root.join("VERSIONS.txt")).unwrap_or_default();
    for d in dirs {
        let dir = root.join(d);
        let marker = dir.join(".precompressed");
        if !dir.is_dir() || fs::read_to_string(&marker).ok().as_deref() == Some(stamp.as_str()) {
            continue;
        }
        let mut saved = 0u64;
        let mut stack = vec![dir.clone()];
        while let Some(cur) = stack.pop() {
            let Ok(rd) = fs::read_dir(&cur) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let Ok(m) = e.metadata() else { continue };
                if m.is_dir() {
                    stack.push(p);
                    continue;
                }
                let name = p.to_string_lossy();
                if name.ends_with(".gz")
                    || name.ends_with(".br")
                    || m.len() < 8192
                    || !compressible(&p)
                {
                    continue;
                }
                let gz =
                    p.with_file_name(format!("{}.gz", p.file_name().unwrap().to_string_lossy()));
                if fs::metadata(&gz).and_then(|g| g.modified()).ok() >= m.modified().ok()
                    && gz.exists()
                {
                    continue;
                }
                let Ok(raw) = fs::read(&p) else { continue };
                let mut enc = flate2::write::GzEncoder::new(
                    Vec::with_capacity(raw.len() / 3),
                    flate2::Compression::new(6),
                );
                if enc.write_all(&raw).is_err() {
                    continue;
                }
                let Ok(out) = enc.finish() else { continue };
                if (out.len() as f64) < raw.len() as f64 * 0.9 {
                    let tmp = gz.with_extension("gz.tmp");
                    if fs::write(&tmp, &out).is_ok() && fs::rename(&tmp, &gz).is_ok() {
                        saved += (raw.len() - out.len()) as u64;
                    }
                }
            }
        }
        let _ = fs::write(&marker, &stamp);
        if saved > 0 {
            say!(
                "launcher",
                "{d}: prepared compressed copies ({} MB less to send)",
                saved >> 20
            );
        }
    }
}
