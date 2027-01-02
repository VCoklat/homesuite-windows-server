//! Updates that fetch only the parts that changed. Each release carries components.json (every part,
//! the files it covers and a hash of its contents) and one zip per part; the folder has its own
//! components.json, so only the parts whose hash differs are downloaded and swapped in.
//! On Linux there is one package, and it is taken whole.
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::say;
use crate::util::*;

fn get(url: &str, token: Option<&str>, accept: &str) -> Result<Vec<u8>, String> {
    let mut buf = vec![];
    ask(url, token, accept)?
        .into_reader()
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok(buf)
}

fn ask(url: &str, token: Option<&str>, accept: &str) -> Result<ureq::Response, String> {
    let mut req = ureq::get(url)
        .timeout(Duration::from_secs(1800))
        .set("User-Agent", "homesuite-updater")
        .set("Accept", accept);
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    req.call().map_err(|e| match e {
        ureq::Error::Status(404, _) if token.is_none() => {
            "release not found (a private repository needs HOMESUITE_UPDATE_TOKEN in homesuite.env)"
                .to_string()
        }
        ureq::Error::Status(401 | 403, _) => {
            "GitHub refused the token in HOMESUITE_UPDATE_TOKEN".to_string()
        }
        e => e.to_string(),
    })
}

/// A large file, into `to`. What is there already of it (`part`) is not fetched again: a line that breaks, or HomeSuite
/// closed halfway, costs only what was on its way.
fn fetch(url: &str, token: Option<&str>, to: &Path, size: u64) -> Result<(), String> {
    let part = to.with_extension("part");
    let mut tries = 0;
    loop {
        let have = fs::metadata(&part).map_or(0, |m| m.len());
        if size > 0 && have == size {
            break;
        }
        if size > 0 && have > size {
            let _ = fs::remove_file(&part);
            continue;
        }
        let mut req = ureq::get(url)
            .timeout(Duration::from_secs(6 * 3600))
            .set("User-Agent", "homesuite-updater")
            .set("Accept", "application/octet-stream")
            .set("Accept-Encoding", "identity");
        if have > 0 {
            req = req.set("Range", &format!("bytes={have}-"));
        }
        if let Some(t) = token {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        let why = match req.call() {
            Ok(r) => {
                let on = r.status() == 206;
                let mut f = fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .append(on)
                    .truncate(!on)
                    .open(&part)
                    .map_err(|e| format!("{}: {e}", part.display()))?;
                let mut from = r.into_reader();
                let mut b = vec![0u8; 1 << 17];
                let mut got = 0u64;
                let end = loop {
                    match from.read(&mut b) {
                        Ok(0) => break None,
                        Ok(n) => {
                            f.write_all(&b[..n])
                                .map_err(|e| format!("{}: {e}", part.display()))?;
                            got += n as u64;
                        }
                        Err(e) => break Some(e.to_string()),
                    }
                };
                if got > 0 {
                    tries = 0;
                }
                if end.is_none() && size == 0 {
                    break;
                }
                end.unwrap_or("the line broke off".into())
            }
            Err(ureq::Error::Status(c @ (401 | 403 | 404), _)) => {
                return Err(format!("the server answers {c}"))
            }
            Err(e) => e.to_string(),
        };
        if fs::metadata(&part).map_or(0, |m| m.len()) == size && size > 0 {
            break;
        }
        tries += 1;
        if tries > 20 {
            return Err(format!("{why}. What came so far is kept: update once more"));
        }
        std::thread::sleep(Duration::from_secs(tries.min(10)));
    }
    fs::rename(&part, to).map_err(|e| e.to_string())
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn run(root: &Path, cfg: &Cfg) -> Result<(), String> {
    if port_busy(cfg.port("PORTAL_PORT", 9400)) {
        return Err("HomeSuite is running: close its window first, then update".into());
    }
    // a folder with components.json and the component zips (a USB stick, a shared folder), or the newest GitHub release
    let from_dir = cfg.get("HOMESUITE_UPDATE_FROM").map(PathBuf::from);
    let repo = cfg.str("HOMESUITE_UPDATE_REPO", "VCoklat/homesuite-windows-server");
    let token = cfg.get("HOMESUITE_UPDATE_TOKEN");
    let (tag, assets) = if let Some(d) = &from_dir {
        (d.display().to_string(), vec![])
    } else {
        // the light test version goes on to its own next one, never back to the usual one, whose data differs
        let light = crate::apps::is_light(root);
        let which = if light {
            "releases?per_page=50"
        } else {
            "releases/latest"
        };
        let rel: serde_json::Value = serde_json::from_slice(&get(
            &format!("https://api.github.com/repos/{repo}/{which}"),
            token,
            "application/vnd.github+json",
        )?)
        .map_err(|e| e.to_string())?;
        let own = |r: &serde_json::Value| {
            r["tag_name"]
                .as_str()
                .is_some_and(|t| t.contains("-ringan"))
        };
        let rel = match rel {
            serde_json::Value::Array(l) => {
                l.into_iter().find(own).ok_or("no light version there")?
            }
            one => one,
        };
        (
            rel["tag_name"].as_str().unwrap_or("?").to_string(),
            rel["assets"].as_array().cloned().unwrap_or_default(),
        )
    };
    if cfg!(not(windows)) {
        return whole(root, from_dir.as_deref(), &tag, &assets, token);
    }
    let asset_url = |name: &str| -> Option<String> {
        assets
            .iter()
            .find(|a| a["name"] == name)
            .and_then(|a| {
                if token.is_some() {
                    a["url"].as_str()
                } else {
                    a["browser_download_url"].as_str()
                }
            })
            .map(|s| s.to_string())
    };
    let fetch_asset = |name: &str| -> Result<Vec<u8>, String> {
        if let Some(d) = &from_dir {
            return fs::read(d.join(name)).map_err(|e| format!("{}: {e}", d.join(name).display()));
        }
        let url = asset_url(name).ok_or_else(|| format!("{name} is not in release {tag}"))?;
        get(&url, token, "application/octet-stream")
    };
    let remote: serde_json::Value =
        serde_json::from_slice(&fetch_asset("components.json")?).map_err(|e| e.to_string())?;
    let local: serde_json::Value = fs::read(root.join("components.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let have = |name: &str| -> Option<String> {
        local["components"]
            .as_array()?
            .iter()
            .find(|c| c["name"] == name)
            .and_then(|c| c["hash"].as_str())
            .map(|s| s.to_string())
    };
    let comps = remote["components"].as_array().cloned().unwrap_or_default();
    // a part this folder has never had (the manga reader in the Lite zip, optional extras) is not added by an update
    let installed = |c: &serde_json::Value| -> bool {
        local["components"].is_null()
            || have(c["name"].as_str().unwrap_or("")).is_some()
            || c["paths"]
                .as_array()
                .map(|ps| {
                    ps.iter()
                        .any(|p| root.join(p.as_str().unwrap_or("-")).exists())
                })
                .unwrap_or(false)
    };
    let todo: Vec<&serde_json::Value> = comps
        .iter()
        .filter(|c| {
            installed(c) && have(c["name"].as_str().unwrap_or("")).as_deref() != c["hash"].as_str()
        })
        .collect();
    if todo.is_empty() {
        say!(
            "update",
            "already the newest version ({})",
            remote["version"].as_str().unwrap_or(&tag)
        );
        return Ok(());
    }
    // what differs from the very version that is here, where the release has that (not from a folder: there it costs nothing)
    let delta = |c: &serde_json::Value| -> Option<serde_json::Value> {
        let here = have(c["name"].as_str()?)?;
        let l = c["deltas"].as_array().filter(|_| from_dir.is_none())?;
        l.iter().find(|d| d["from"] == here.as_str()).cloned()
    };
    let total: u64 = todo
        .iter()
        .map(|c| {
            let d = delta(c);
            d.as_ref().unwrap_or(c)["size"].as_u64().unwrap_or(0)
        })
        .sum();
    say!(
        "update",
        "{tag}: {} parts changed, {:.1} MB to download: {}",
        todo.len(),
        total as f64 / 1e6,
        todo.iter()
            .map(|c| c["name"].as_str().unwrap_or("?"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let work = root.join(".update");
    // (what an earlier try fetched stays, under its checksum)
    for old in ["new", "old"] {
        let _ = fs::remove_dir_all(work.join(old));
    }
    let kept = work.join("unduhan");
    fs::create_dir_all(&kept).map_err(|e| e.to_string())?;
    // (parts of another version are of no use any more)
    for e in fs::read_dir(&kept).map_err(|e| e.to_string())?.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let named = |c: &serde_json::Value| {
            c["sha256"]
                .as_str()
                .is_some_and(|s| n.starts_with(&s[..s.len().min(16)]))
        };
        if !todo
            .iter()
            .any(|c| named(c) || delta(c).is_some_and(|d| named(&d)))
        {
            let _ = fs::remove_file(e.path());
        }
    }
    // download and unpack everything first; nothing in the folder changes until all of it is here
    for c in &todo {
        let name = c["name"].as_str().unwrap_or("?");
        let asset = c["asset"].as_str().unwrap_or("");
        let dest = work.join("new").join(name);
        if let Some(d) = delta(c) {
            say!(
                "update",
                "downloading what is new in {name} ({:.1} MB)",
                d["size"].as_u64().unwrap_or(0) as f64 / 1e6
            );
            let built = || -> Result<(), String> {
                let asset = d["asset"].as_str().unwrap_or("");
                let sum = d["sha256"].as_str().unwrap_or("");
                let to = kept.join(format!("{}.zip", &sum[..sum.len().min(16)]));
                if !to.exists() {
                    let url = asset_url(asset).ok_or("it is not there")?;
                    fetch(&url, token, &to, d["size"].as_u64().unwrap_or(0))?;
                }
                let b = fs::read(&to).map_err(|e| e.to_string())?;
                if hex(&Sha256::digest(&b)) != sum {
                    let _ = fs::remove_file(&to);
                    return Err("the download is damaged".into());
                }
                crate::delta::build(root, &to, &dest, c["hash"].as_str().unwrap_or("-"))
            };
            match built() {
                Ok(()) => continue,
                Err(e) => {
                    say!("update", "{name}: {e}; it is fetched whole");
                    let _ = fs::remove_dir_all(&dest);
                }
            }
        }
        say!(
            "update",
            "downloading {name} ({} MB)",
            c["size"].as_u64().unwrap_or(0) >> 20
        );
        let sum = c["sha256"].as_str().unwrap_or("");
        let file = match &from_dir {
            Some(d) => d.join(asset),
            None => {
                let to = kept.join(format!("{}.zip", &sum[..sum.len().min(16)]));
                if !to.exists() {
                    let url = asset_url(asset)
                        .ok_or_else(|| format!("{asset} is not in release {tag}"))?;
                    fetch(&url, token, &to, c["size"].as_u64().unwrap_or(0))
                        .map_err(|e| format!("{asset}: {e}"))?;
                }
                to
            }
        };
        let open = || fs::File::open(&file).map_err(|e| format!("{}: {e}", file.display()));
        let mut h = Sha256::new();
        std::io::copy(&mut open()?, &mut h).map_err(|e| e.to_string())?;
        if hex(&h.finalize()) != sum {
            if from_dir.is_none() {
                let _ = fs::remove_file(&file);
            }
            return Err(format!(
                "{asset}: the download is damaged (checksum differs); try again"
            ));
        }
        let mut z =
            zip::ZipArchive::new(std::io::BufReader::new(open()?)).map_err(|e| e.to_string())?;
        z.extract(&dest).map_err(|e| format!("{asset}: {e}"))?;
    }
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()));
    for c in &todo {
        let name = c["name"].as_str().unwrap_or("?");
        for p in c["paths"].as_array().cloned().unwrap_or_default() {
            let rel = p.as_str().unwrap_or("");
            if rel.is_empty() || rel.contains("..") {
                continue;
            }
            let target = root.join(rel);
            let new = work.join("new").join(name).join(rel);
            if target.exists() {
                let old = if exe.as_deref() == Some(rel) {
                    root.join(format!("{rel}.old"))
                } else {
                    work.join("old").join(name).join(rel)
                };
                let _ = fs::create_dir_all(old.parent().unwrap());
                let _ = fs::remove_file(&old);
                fs::rename(&target, &old).map_err(|e| {
                    format!("{rel}: {e} (is a program from this folder still open?)")
                })?;
            }
            if new.exists() {
                if let Some(d) = target.parent() {
                    let _ = fs::create_dir_all(d);
                }
                fs::rename(&new, &target).map_err(|e| format!("{rel}: {e}"))?;
            }
        }
        say!("update", "{name}: updated");
    }
    let mut written = remote.clone();
    if let Some(list) = written["components"].as_array_mut() {
        list.retain(|c| installed(c));
    }
    fs::write(
        root.join("components.json"),
        serde_json::to_vec_pretty(&written).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&work);
    say!(
        "update",
        "done: now {}. Start HomeSuite-Server.exe again.",
        remote["version"].as_str().unwrap_or(&tag)
    );
    Ok(())
}

const PACKAGE: &str = "HomeSuite-Server-linux-x64.tar.gz";

/// Linux: the whole package, beside the data, the settings and the backups
fn whole(
    root: &Path,
    from: Option<&Path>,
    tag: &str,
    assets: &[serde_json::Value],
    token: Option<&str>,
) -> Result<(), String> {
    let version = |p: &Path| {
        let t = fs::read_to_string(p.join("VERSIONS.txt")).ok()?;
        t.lines()
            .next()?
            .split_whitespace()
            .last()
            .map(String::from)
    };
    let have = version(root).unwrap_or_default();
    if from.is_none() && format!("v{have}") == tag {
        say!("update", "already the newest version ({have})");
        return Ok(());
    }
    let work = root.join(".update");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(work.join("new")).map_err(|e| e.to_string())?;
    let packed = match from {
        Some(d) => d.join(PACKAGE),
        None => {
            let a = assets.iter().find(|a| a["name"] == PACKAGE).ok_or_else(|| {
                format!("the Linux package of {tag} is not there yet: it comes about half an hour after the Windows one")
            })?;
            let url = a[if token.is_some() {
                "url"
            } else {
                "browser_download_url"
            }]
            .as_str()
            .unwrap_or("");
            say!(
                "update",
                "{tag}: downloading {} MB",
                a["size"].as_u64().unwrap_or(0) >> 20
            );
            let to = work.join(PACKAGE);
            let mut f = fs::File::create(&to).map_err(|e| e.to_string())?;
            std::io::copy(
                &mut ask(url, token, "application/octet-stream")?.into_reader(),
                &mut f,
            )
            .map_err(|e| e.to_string())?;
            to
        }
    };
    say!("update", "unpacking");
    let ok = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(&packed)
        .arg("-C")
        .arg(work.join("new"))
        .status()
        .map_err(|e| format!("tar: {e}"))?
        .success();
    let new = work.join("new/HomeSuite-Server");
    let Some(now) = version(&new).filter(|_| ok && new.join("HomeSuite-Server").is_file()) else {
        return Err(format!(
            "{}: not a whole HomeSuite package; try again",
            packed.display()
        ));
    };
    let old = work.join("old");
    fs::create_dir_all(&old).map_err(|e| e.to_string())?;
    for e in fs::read_dir(&new).map_err(|e| e.to_string())?.flatten() {
        let name = e.file_name();
        if ["data", "backups", "homesuite.env"]
            .iter()
            .any(|n| name == *n)
        {
            continue;
        }
        let target = root.join(&name);
        if target.exists() {
            fs::rename(&target, old.join(&name))
                .map_err(|e| format!("{}: {e}", target.display()))?;
        }
        fs::rename(e.path(), &target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    let _ = fs::remove_dir_all(&work);
    say!("update", "done: now {now}. Start ./HomeSuite-Server again.");
    Ok(())
}

/// what an earlier update left behind (the previous launcher, which could not be removed while it ran)
pub fn cleanup(root: &Path) {
    if let Ok(rd) = fs::read_dir(root) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().ends_with(".exe.old") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    // (what an update that broke off has fetched so far stays for the next try)
    let work = root.join(".update");
    for old in ["new", "old"] {
        let _ = fs::remove_dir_all(work.join(old));
    }
    let _ = fs::remove_dir(&work);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    /// a server that hangs up after every 40,000 bytes: each try goes on where the last one ended
    #[test]
    fn a_broken_download_goes_on() {
        let all: Vec<u8> = (0..150_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f.zip", l.local_addr().unwrap());
        let body = all.clone();
        let asked = std::thread::spawn(move || {
            let mut from = vec![];
            while from.last().map_or(true, |f| f + 40_000 < body.len()) {
                let (mut s, _) = l.accept().unwrap();
                let mut at = 0;
                for h in BufReader::new(s.try_clone().unwrap()).lines() {
                    let h = h.unwrap().to_lowercase();
                    if let Some(r) = h.strip_prefix("range: bytes=") {
                        at = r.trim_end_matches('-').parse().unwrap();
                    }
                    if h.is_empty() {
                        break;
                    }
                }
                from.push(at);
                let code = if at > 0 { "206 Partial" } else { "200 OK" };
                let left = body.len() - at;
                let head = format!("HTTP/1.1 {code}\r\ncontent-length: {left}\r\n\r\n");
                s.write_all(head.as_bytes()).unwrap();
                s.write_all(&body[at..body.len().min(at + 40_000)]).unwrap();
            }
            from
        });
        let dir = std::env::temp_dir().join(format!("hs-update-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let to = dir.join("f.zip");
        fetch(&url, None, &to, all.len() as u64).unwrap();
        assert_eq!(fs::read(&to).unwrap(), all);
        assert_eq!(asked.join().unwrap(), [0, 40_000, 80_000, 120_000]);
        let _ = fs::remove_dir_all(dir);
    }
}
