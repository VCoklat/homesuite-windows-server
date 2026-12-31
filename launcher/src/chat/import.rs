//! The first start with chats from the usual version (0.13.0 and its Matrix server): what the chat page kept of them - every
//! room with its state, its messages and what was set for it - becomes the beginning here, under the same names. So the
//! bridges find their chats again, the assistant its notes, and the page stays signed in. Who is in which room the bridges
//! know completely; the page only of the rooms that were opened.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use base64::Engine;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use sha2::Digest;

use super::store::{known_by, Result, Store};

fn look(file: &Path) -> Option<Connection> {
    if !file.exists() {
        return None;
    }
    Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()
}

pub fn from_before(s: &mut Store, dir: &Path) -> Result<()> {
    let page = look(&dir.join("gomuks/data/gomuks.db"))
        .or_else(|| look(&dir.join("gomuks/gomuks.db")))
        .filter(|c| {
            c.prepare("SELECT 1 FROM current_state, timeline, account LIMIT 1")
                .is_ok()
        });
    let t = std::time::Instant::now();
    let n = s.whole(|s| {
        let n = match &page {
            Some(p) => chats(s, p)?,
            None => 0,
        };
        if n == 0 {
            // the bridges know rooms that are not here: they begin anew, and their old lists stay beside the new ones
            for b in ["whatsapp/whatsapp.db", "instagram/instagram.db"] {
                for end in ["", "-wal", "-shm"] {
                    let f = dir.join(format!("{b}{end}"));
                    if f.exists() {
                        let _ = std::fs::rename(&f, dir.join(format!("{b}.lama{end}")));
                    }
                }
            }
        }
        if let (true, Some(p)) = (n > 0, &page) {
            files(s, p, &dir.join("homeserver/media"))?;
        }
        for b in ["whatsapp/whatsapp.db", "instagram/instagram.db"] {
            if let (true, Some(c)) = (n > 0, look(&dir.join(b))) {
                people(s, &c)?;
            }
        }
        // a number of the other version means: up to here
        let at = s.next();
        s.set_meta("begun", at)?;
        Ok(n)
    })?;
    if n > 0 {
        println!(
            "took over {n} messages and events in {:.1} s",
            t.elapsed().as_secs_f32()
        );
    }
    Ok(())
}

fn chats(s: &mut Store, p: &Connection) -> Result<usize> {
    let me: Option<(String, String, String)> = p
        .query_row(
            "SELECT user_id, device_id, access_token FROM account LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((me, device, token)) = me else {
        return Ok(0);
    };
    s.new_user(&me, None, true)?;
    s.db.execute(
        "INSERT INTO device (user,id,name,token) VALUES (?,?,?,?)",
        params![me, device, "VH Chat", known_by(&token)],
    )?;
    keys(s, p, &me, &device)?;
    let mut rooms: HashMap<String, i64> = HashMap::new();
    let mut q = p.prepare("SELECT room_id FROM room")?;
    for r in q.query_map([], |r| r.get::<_, String>(0))? {
        let r = r?;
        rooms.insert(r.clone(), s.new_room(&r)?);
    }
    // what is no longer so, or was never shown, first; then the messages in the order of the page
    let now: HashSet<i64> = p
        .prepare("SELECT event_rowid FROM current_state")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut q = p.prepare(
        "SELECT e.rowid, e.room_id, e.event_id, e.sender, e.type, e.state_key, e.timestamp, e.content, e.redacted_by, e.relates_to, e.relation_type \
         FROM event e LEFT JOIN timeline t ON t.event_rowid=e.rowid WHERE e.event_id LIKE '$%' ORDER BY t.rowid IS NOT NULL, t.rowid, e.rowid",
    )?;
    let mut rows = q.query([])?;
    let mut n = 0;
    while let Some(r) = rows.next()? {
        let Some(rid) = rooms.get(r.get_ref(1)?.as_str().unwrap_or("")).copied() else {
            continue;
        };
        let (kind, key): (String, Option<String>) = (r.get(4)?, r.get(5)?);
        let (content, redacted): (String, Option<String>) = (r.get(7)?, r.get(8)?);
        // what was taken back stays taken back
        let content = if redacted.is_some() && kind != "m.room.member" {
            "{}".into()
        } else {
            content
        };
        let seq = s.next();
        s.db.prepare_cached("INSERT OR IGNORE INTO event (seq,rid,id,sender,type,key,ts,content,relates,rel,redacted) VALUES (?,?,?,?,?,?,?,?,?,?,?)")?
            .execute(params![
                seq, rid, r.get::<_, String>(2)?, r.get::<_, String>(3)?, kind, key, r.get::<_, i64>(6)?, content,
                r.get::<_, Option<String>>(9)?.filter(|_| redacted.is_none()),
                r.get::<_, Option<String>>(10)?, redacted
            ])?;
        if let (Some(k), true) = (&key, now.contains(&r.get(0)?)) {
            let c: Value = serde_json::from_str(&content).unwrap_or(json!({}));
            s.now_so(rid, &kind, k, seq, &c)?;
            if kind == "m.room.member" {
                known(s, k, &c)?;
            }
        }
        n += 1;
    }
    let mut q = p.prepare("SELECT user_id, '', type, content FROM account_data UNION ALL SELECT user_id, room_id, type, content FROM room_account_data")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let room: String = r.get(1)?;
        let rid = if room.is_empty() {
            0
        } else {
            *rooms.get(&room).unwrap_or(&-1)
        };
        if rid >= 0 {
            let c = serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or(json!({}));
            s.set_data(&r.get::<_, String>(0)?, rid, &r.get::<_, String>(2)?, &c)?;
        }
    }
    let mut q = p.prepare(
        "SELECT room_id, user_id, receipt_type, thread_id, event_id, timestamp FROM receipt",
    )?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(rid) = rooms.get(&r.get::<_, String>(0)?) {
            let seq = s.next();
            s.db.prepare_cached("INSERT OR IGNORE INTO receipt VALUES (?,?,?,?,?,?,?)")?
                .execute(params![
                    rid,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    seq
                ])?;
        }
    }
    Ok(n)
}

/// The public half of the page's keys, put together again from its own list: without them the page takes itself for a
/// stranger and wants its recovery key
fn keys(s: &mut Store, p: &Connection, me: &str, device: &str) -> Result<()> {
    let signed = |key: &str| -> Value {
        let mut out = json!({});
        let q = p.prepare("SELECT signer_user_id, signer_key, signature FROM crypto_cross_signing_signatures WHERE signed_user_id=? AND signed_key=?");
        if let Ok(mut q) = q {
            let l = q.query_map([me, key], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            });
            for (u, k, sig) in l.into_iter().flatten().flatten() {
                // a device signs under its own name, a key under itself
                let by: Option<String> = p
                    .query_row(
                        "SELECT device_id FROM crypto_device WHERE user_id=? AND signing_key=?",
                        [&u, &k],
                        |r| r.get(0),
                    )
                    .optional()
                    .unwrap_or(None);
                out[&u][format!("ed25519:{}", by.unwrap_or(k))] = json!(sig);
            }
        }
        out
    };
    if let Ok(mut q) = p.prepare("SELECT usage, key FROM crypto_cross_signing_keys WHERE user_id=?")
    {
        for (usage, k) in q
            .query_map([me], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .flatten()
        {
            let v = json!({"user_id": me, "usage": [usage], "keys": {format!("ed25519:{k}"): k}, "signatures": signed(&k)});
            s.db.execute(
                "INSERT OR IGNORE INTO cross_key VALUES (?,?,?)",
                params![me, usage, v.to_string()],
            )?;
        }
    }
    let d: Option<(String, String)> = p
        .query_row(
            "SELECT identity_key, signing_key FROM crypto_device WHERE user_id=? AND device_id=?",
            [me, device],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .unwrap_or(None);
    if let Some((identity, signing)) = d {
        let v = json!({"user_id": me, "device_id": device, "algorithms": ["m.megolm.v1.aes-sha2", "m.olm.v1.curve25519-aes-sha2"],
            "keys": {format!("curve25519:{device}"): identity, format!("ed25519:{device}"): signing}, "signatures": signed(&signing)});
        s.db.execute(
            "UPDATE device SET keys=? WHERE user=? AND id=?",
            params![v.to_string(), me, device],
        )?;
    }
    let n: Option<String> = p
        .query_row(
            "SELECT key_backup_version FROM crypto_account WHERE account_id=?",
            [me],
            |r| r.get(0),
        )
        .optional()
        .unwrap_or(None);
    if let Some(n) = n.and_then(|n| n.parse::<i64>().ok()) {
        let v = json!({"algorithm": "m.megolm_backup.v1.curve25519-aes-sha2", "auth_data": {"public_key": "", "signatures": {}}});
        s.db.execute(
            "INSERT INTO backup (user,version,json) VALUES (?,?,?)",
            params![me, n, v.to_string()],
        )?;
    }
    Ok(())
}

/// someone who is in a chat has an account here, with the name and picture that the chat shows
fn known(s: &mut Store, user: &str, c: &Value) -> Result<()> {
    s.new_user(user, None, false)?;
    let mut p = json!({});
    for k in ["displayname", "avatar_url"] {
        if c[k].as_str().is_some_and(|v| !v.is_empty()) {
            p[k] = c[k].clone();
        }
    }
    s.db.prepare_cached("UPDATE user SET profile=? WHERE id=? AND profile='{}'")?
        .execute(params![p.to_string(), user])?;
    Ok(())
}

/// Pictures and files: the other version named each after its address, its name and its kind together (Tuwunel's
/// get_media_name_sha256). The messages tell all three. What is not found by that stays there; the page shows what it kept.
fn files(s: &mut Store, p: &Connection, from: &Path) -> Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    let mut all: HashMap<String, HashSet<(String, String)>> = HashMap::new();
    let mut add = |url: &Value, names: &[&Value], kinds: &[&Value]| {
        let Some(id) = url.as_str().and_then(|u| u.strip_prefix("mxc://")) else {
            return;
        };
        let l = all.entry(id.to_string()).or_default();
        for n in names.iter().map(|n| n.as_str().unwrap_or("")).chain([""]) {
            for k in kinds.iter().filter_map(|k| k.as_str()).chain([
                "image/jpeg",
                "image/png",
                "image/webp",
                "application/octet-stream",
                "",
            ]) {
                l.insert((n.to_string(), k.to_string()));
            }
        }
    };
    let mut q = p.prepare("SELECT content FROM event WHERE content LIKE '%mxc://%'")?;
    for c in q.query_map([], |r| r.get::<_, String>(0))?.flatten() {
        let c: Value = serde_json::from_str(&c).unwrap_or_default();
        for c in [&c, &c["m.new_content"]] {
            let i = &c["info"];
            add(&c["url"], &[&c["filename"], &c["body"]], &[&i["mimetype"]]);
            let small = json!("thumbnail.jpg");
            add(
                &i["thumbnail_url"],
                &[&small, &c["filename"], &c["body"]],
                &[&i["thumbnail_info"]["mimetype"]],
            );
            add(&c["avatar_url"], &[], &[]);
        }
    }
    let mut q = p.prepare("SELECT mxc, file_name, mime_type FROM media")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let v = |i| r.get::<_, Option<String>>(i).map(|x| json!(x));
        add(&v(0)?, &[&v(1)?], &[&v(2)?]);
    }
    let (mut found, mut lost) = (0, 0);
    for (id, ways) in all {
        let Some((server, short)) = id.split_once('/') else {
            continue;
        };
        if server != s.server
            || !short
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            continue;
        }
        let hit = ways.iter().find_map(|(n, k)| {
            let f = from.join(old_name(&id, n, k));
            f.metadata().ok().map(|m| (f, m.len(), n, k))
        });
        let Some((f, size, n, k)) = hit else {
            lost += 1;
            continue;
        };
        let to = s.file_at(short);
        let _ = std::fs::create_dir_all(to.parent().unwrap());
        // the same file under a second name where that can be: no room is taken twice
        if to.exists() || std::fs::hard_link(&f, &to).is_ok() || std::fs::copy(&f, &to).is_ok() {
            let k = Some(k).filter(|k| !k.is_empty());
            s.db.prepare_cached("INSERT OR IGNORE INTO file VALUES (?,?,?,?,NULL)")?
                .execute(params![short, k, n, size as i64])?;
            found += 1;
        }
    }
    println!("took over {found} pictures and files; {lost} are only where the page kept them");
    Ok(())
}

fn old_name(id: &str, name: &str, kind: &str) -> String {
    const SHOWN: [&str; 26] = [
        "application/json",
        "application/ld+json",
        "audio/aac",
        "audio/flac",
        "audio/mp4",
        "audio/mpeg",
        "audio/ogg",
        "audio/wav",
        "audio/wave",
        "audio/webm",
        "audio/x-flac",
        "audio/x-pn-wav",
        "audio/x-wav",
        "image/apng",
        "image/avif",
        "image/gif",
        "image/jpeg",
        "image/png",
        "image/webp",
        "text/css",
        "text/csv",
        "text/plain",
        "video/mp4",
        "video/ogg",
        "video/quicktime",
        "video/webm",
    ];
    let essence = kind.split(';').next().unwrap_or("").trim().to_lowercase();
    let mut d = String::from(if SHOWN.contains(&essence.as_str()) {
        "inline"
    } else {
        "attachment"
    });
    if !name.is_empty() {
        // what Windows cannot have in a file's name was left out
        let n: String = name
            .chars()
            .filter(|c| {
                !matches!(c, '/' | '?' | '<' | '>' | '\\' | ':' | '*' | '|' | '"')
                    && !c.is_control()
            })
            .collect();
        let plain = n
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        d.push_str(&if plain && !n.is_empty() {
            format!("; filename={n}")
        } else if n.is_ascii() {
            format!(
                "; filename=\"{}\"",
                n.replace('\\', "\\\\").replace('"', "\\\"")
            )
        } else {
            format!(
                "; filename*=utf-8''{}",
                percent_encoding::utf8_percent_encode(&n, ATTR)
            )
        });
    }
    let mut key = format!("mxc://{id}").into_bytes();
    key.push(0xff);
    key.extend([0u8; 8]);
    key.push(0xff);
    key.extend(d.as_bytes());
    key.push(0xff);
    key.extend(kind.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(&key))
}

/// RFC 8187: these stand for themselves
const ATTR: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'!')
    .remove(b'#')
    .remove(b'$')
    .remove(b'&')
    .remove(b'+')
    .remove(b'-')
    .remove(b'.')
    .remove(b'^')
    .remove(b'_')
    .remove(b'`')
    .remove(b'|')
    .remove(b'~');

/// a bridge's own list of who is in its rooms, and of the users that it has made
fn people(s: &mut Store, c: &Connection) -> Result<()> {
    if let Ok(mut q) = c.prepare("SELECT user_id FROM mx_registrations") {
        for u in q.query_map([], |r| r.get::<_, String>(0))?.flatten() {
            s.new_user(&u, None, false)?;
        }
    }
    let Ok(mut q) = c.prepare(
        "SELECT room_id, user_id, membership, displayname, avatar_url FROM mx_user_profile",
    ) else {
        return Ok(());
    };
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let (room, user, is): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let Ok(rid) = s.rid(&room) else { continue };
        if !matches!(is.as_str(), "join" | "invite")
            || s.state(rid, "m.room.member", &user)?.is_some()
        {
            continue;
        }
        let mut c = json!({"membership": is});
        for (k, i) in [("displayname", 3), ("avatar_url", 4)] {
            if let Some(v) = r.get::<_, Option<String>>(i)?.filter(|v| !v.is_empty()) {
                c[k] = json!(v);
            }
        }
        known(s, &user, &c)?;
        s.add(super::store::New {
            rid,
            sender: &user,
            kind: "m.room.member",
            key: Some(&user),
            content: c,
            ts: Some(0),
            txn: None,
        })?;
    }
    Ok(())
}
