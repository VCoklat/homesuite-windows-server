//! The first start with chats from the usual version (0.13.0 and its Matrix server): what the chat page kept of them - every
//! room with its state, its messages and what was set for it - becomes the beginning here, under the same names. So the
//! bridges find their chats again, the assistant its notes, and the page stays signed in. Who is in which room the bridges
//! know completely; the page only of the rooms that were opened.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};

use super::store::{known_by, Result, Store};

fn look(file: &Path) -> Option<Connection> {
    if !file.exists() {
        return None;
    }
    Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()
}

pub fn from_before(s: &mut Store, dir: &Path) -> Result<()> {
    let page = look(&dir.join("gomuks/data/gomuks.db"))
        .or_else(|| look(&dir.join("gomuks/gomuks.db")))
        .filter(|c| c.prepare("SELECT 1 FROM current_state, timeline, account LIMIT 1").is_ok());
    let t = std::time::Instant::now();
    let n = s.whole(|s| {
        let n = match &page {
            Some(p) => chats(s, p)?,
            None => 0,
        };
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
        println!("took over {n} messages and events in {:.1} s", t.elapsed().as_secs_f32());
    }
    Ok(())
}

fn chats(s: &mut Store, p: &Connection) -> Result<usize> {
    let me: Option<(String, String, String)> = p
        .query_row("SELECT user_id, device_id, access_token FROM account LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((me, device, token)) = me else {
        return Ok(0);
    };
    s.new_user(&me, None, true)?;
    s.db.execute(
        "INSERT INTO device (user,id,name,token) VALUES (?,?,?,?)",
        params![me, device, "VH Chat", known_by(&token)],
    )?;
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
        let content = if redacted.is_some() && kind != "m.room.member" { "{}".into() } else { content };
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
        let rid = if room.is_empty() { 0 } else { *rooms.get(&room).unwrap_or(&-1) };
        if rid >= 0 {
            let c = serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or(json!({}));
            s.set_data(&r.get::<_, String>(0)?, rid, &r.get::<_, String>(2)?, &c)?;
        }
    }
    let mut q = p.prepare("SELECT room_id, user_id, receipt_type, thread_id, event_id, timestamp FROM receipt")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(rid) = rooms.get(&r.get::<_, String>(0)?) {
            let seq = s.next();
            s.db.prepare_cached("INSERT OR IGNORE INTO receipt VALUES (?,?,?,?,?,?,?)")?
                .execute(params![rid, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?, seq])?;
        }
    }
    Ok(n)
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

/// a bridge's own list of who is in its rooms, and of the users that it has made
fn people(s: &mut Store, c: &Connection) -> Result<()> {
    if let Ok(mut q) = c.prepare("SELECT user_id FROM mx_registrations") {
        for u in q.query_map([], |r| r.get::<_, String>(0))?.flatten() {
            s.new_user(&u, None, false)?;
        }
    }
    let Ok(mut q) = c.prepare("SELECT room_id, user_id, membership, displayname, avatar_url FROM mx_user_profile") else {
        return Ok(());
    };
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let (room, user, is): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let Ok(rid) = s.rid(&room) else { continue };
        if !matches!(is.as_str(), "join" | "invite") || s.state(rid, "m.room.member", &user)?.is_some() {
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
