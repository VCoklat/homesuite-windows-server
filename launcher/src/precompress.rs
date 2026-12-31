//! Once per version, in the background at low priority: a .br and a .gz copy next to each larger text file of
//! the web apps, sent as is to browsers that take gzip. The editors are 100+ MB, so this saves the PC
//! from compressing them again for every phone, and the zip download stays smaller.
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::say;

pub fn compressible(p: &Path) -> bool {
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
            | "bin"
            | "data"
    ) || (s.contains("/fonts/")
        && p.file_name()
            .map(|n| n.to_string_lossy().chars().all(|c| c.is_ascii_digit()))
            .unwrap_or(false))
}

fn gzip_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    let mut enc = flate2::write::GzEncoder::new(
        Vec::with_capacity(raw.len() / 3),
        flate2::Compression::new(6),
    );
    enc.write_all(raw).ok()?;
    enc.finish().ok()
}

/// brotli: some 15-25% smaller than gzip for scripts; every browser of the last years takes it
pub fn brotli_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(raw.len() / 4);
    let params = brotli::enc::BrotliEncoderParams {
        // 10 instead of 9: another 7 to 10% less to send (measured on Office's own scripts), and 11 would add 2% for twice
        // the work. It is done once for each version, behind everything else.
        quality: 10,
        lgwin: if raw.len() > 4 << 20 { 24 } else { 22 },
        ..Default::default()
    };
    brotli::BrotliCompress(&mut &raw[..], &mut out, &params).ok()?;
    Some(out)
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
                let Ok(raw) = fs::read(&p) else { continue };
                for ext in ["br", "gz"] {
                    let out_p = p.with_file_name(format!(
                        "{}.{ext}",
                        p.file_name().unwrap().to_string_lossy()
                    ));
                    if out_p.exists()
                        && fs::metadata(&out_p).and_then(|g| g.modified()).ok() >= m.modified().ok()
                    {
                        continue;
                    }
                    let Some(out) = (if ext == "br" {
                        brotli_bytes(&raw)
                    } else {
                        gzip_bytes(&raw)
                    }) else {
                        continue;
                    };
                    if (out.len() as f64) < raw.len() as f64 * 0.9 {
                        let tmp = out_p.with_extension(format!("{ext}.tmp"));
                        if fs::write(&tmp, &out).is_ok()
                            && fs::rename(&tmp, &out_p).is_ok()
                            && ext == "br"
                        {
                            saved += (raw.len() - out.len()) as u64;
                        }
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
