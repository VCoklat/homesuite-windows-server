//! What the programs of Windows say, taken apart. (Here, so that it is tested on Linux as well)
#![cfg_attr(not(windows), allow(dead_code))]
use super::{Battery, Job};

/// what `reg query` says, as (key, name, kind, value); a key alone has no name
pub fn values(t: &str) -> Vec<(String, String, String, String)> {
    let mut out = vec![];
    let mut key = String::new();
    for l in t.lines() {
        let l = l.trim_end();
        if l.starts_with("HKEY_") {
            key = l.to_string();
            out.push((key.clone(), String::new(), String::new(), String::new()));
        } else if let Some(r) = l.strip_prefix("    ") {
            // "    Name    REG_SZ    value": a name may have spaces in it
            let Some(i) = r.find("    REG_") else {
                continue;
            };
            let (name, rest) = (&r[..i], r[i + 4..].trim_start());
            let (kind, v) = rest.split_once("    ").unwrap_or((rest, ""));
            out.push((
                key.clone(),
                name.into(),
                kind.trim().into(),
                v.trim().into(),
            ));
        }
    }
    out
}

/// one of those notes: the name is written with every letter moved by 13, the numbers stand at fixed places
pub fn noted(name: &str, hex: &str) -> Option<(String, u64, u32)> {
    let name: String = name
        .chars()
        .map(|c| match c {
            'a'..='z' => ((c as u8 - b'a' + 13) % 26 + b'a') as char,
            'A'..='Z' => ((c as u8 - b'A' + 13) % 26 + b'A') as char,
            c => c,
        })
        .collect();
    let b: Vec<u8> = (0..hex.len() / 2)
        .filter_map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok())
        .collect();
    if b.len() < 68 || name.starts_with("UEME_") {
        return None;
    }
    let ms = u32::from_le_bytes(b[12..16].try_into().ok()?);
    let t = u64::from_le_bytes(b[60..68].try_into().ok()?);
    let at = (t / 10_000_000).checked_sub(11_644_473_600)?;
    // "{GUID}\Folder\app.exe", "Company.App_x8wek!App"
    let file = name.rsplit('\\').next()?.to_lowercase();
    Some((file, at, ms / 60_000))
}

/// out of the XML of all tasks: whether one is on, what it runs
pub fn tasks(x: &str) -> Vec<Job> {
    let of = |t: &str, tag: &str| -> String {
        t.split_once(&format!("<{tag}>"))
            .and_then(|r| r.1.split_once(&format!("</{tag}>")))
            .map_or(String::new(), |r| {
                r.0.trim()
                    .replace("&quot;", "\"")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&amp;", "&")
            })
    };
    x.split("<Task ")
        .skip(1)
        .filter_map(|t| {
            let id = of(t, "URI");
            if id.is_empty() {
                return None;
            }
            // <Enabled> of the task itself stands in <Settings>; its triggers have their own
            let set = t.split_once("<Settings>").map_or("", |s| s.1);
            let set = set.split_once("</Settings>").map_or(set, |s| s.0);
            Some(Job {
                on: of(set, "Enabled") != "false",
                command: format!("{} {}", of(t, "Command"), of(t, "Arguments"))
                    .trim()
                    .to_string(),
                author: of(t, "Author"),
                id,
            })
        })
        .collect()
}

pub fn health(x: &str) -> Option<Battery> {
    let n = |tag: &str| -> Option<u32> {
        x.split_once(&format!("<{tag}>"))?
            .1
            .split_once('<')?
            .0
            .trim()
            .parse()
            .ok()
    };
    let (new, now) = (n("DesignCapacity")?, n("FullChargeCapacity")?);
    (new > 0).then(|| Battery {
        health: (now * 100 / new).min(100),
        cycles: n("CycleCount").unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry() {
        let v = values("\r\nHKEY_CURRENT_USER\\Software\\Run\r\n    OneDrive    REG_SZ    \"C:\\OneDrive.exe\" /background\r\n    My App Two    REG_EXPAND_SZ    %ProgramFiles%\\x.exe\r\n    (Default)    REG_SZ    (value not set)\r\n\r\nHKEY_CURRENT_USER\\Software\\Run\\Sub\r\n");
        assert_eq!(v.len(), 5);
        assert_eq!(
            (v[1].1.as_str(), v[1].3.as_str()),
            ("OneDrive", "\"C:\\OneDrive.exe\" /background")
        );
        assert_eq!(
            (v[2].1.as_str(), v[2].2.as_str()),
            ("My App Two", "REG_EXPAND_SZ")
        );
        assert!(v[4].0.ends_with("\\Sub") && v[4].1.is_empty());
    }

    #[test]
    fn what_explorer_noted() {
        // 3 starts, 5 minutes in front, on 25 December 2026 at 09:10:00 UTC
        let mut b = vec![0u8; 72];
        b[4..8].copy_from_slice(&3u32.to_le_bytes());
        b[12..16].copy_from_slice(&300_000u32.to_le_bytes());
        let at = 1_798_189_800u64;
        b[60..68].copy_from_slice(&((at + 11_644_473_600) * 10_000_000).to_le_bytes());
        let hex: String = b.iter().map(|x| format!("{x:02X}")).collect();
        assert_eq!(
            noted(
                "{6Q809377-6NS0-444O-8957-N3773S02200R}\\Zvpebfbsg Bssvpr\\JVAJBEQ.RKR",
                &hex
            ),
            Some(("winword.exe".into(), at, 5))
        );
        assert_eq!(noted("HRZR_PGYFRFFVBA", &hex), None);
        assert_eq!(noted("abgrcnq.rkr", "00ff"), None);
    }

    #[test]
    fn planned_tasks() {
        let x = r#"<Tasks><!-- \Microsoft\X --><Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><RegistrationInfo><Author>Contoso</Author><URI>\Contoso\Update</URI></RegistrationInfo><Triggers><LogonTrigger><Enabled>false</Enabled></LogonTrigger></Triggers><Settings><Enabled>true</Enabled></Settings><Actions><Exec><Command>"C:\a b\u.exe"</Command><Arguments>/q &amp; go</Arguments></Exec></Actions></Task>
<Task version="1.6" xmlns="x"><RegistrationInfo><URI>\Off</URI></RegistrationInfo><Settings><Enabled>false</Enabled></Settings></Task></Tasks>"#;
        let l = tasks(x);
        assert_eq!(l.len(), 2);
        assert_eq!(
            (l[0].id.as_str(), l[0].command.as_str(), l[0].on),
            ("\\Contoso\\Update", "\"C:\\a b\\u.exe\" /q & go", true)
        );
        assert!(!l[1].on);
    }

    #[test]
    fn the_battery() {
        let b = health("<Battery><DesignCapacity>60000</DesignCapacity><FullChargeCapacity>45120</FullChargeCapacity><CycleCount>312</CycleCount></Battery>").unwrap();
        assert_eq!((b.health, b.cycles), (75, 312));
        assert!(health("<BatteryReport/>").is_none());
    }
}
