//! What the chats are kept in: one SQLite file, and a folder with the pictures and files. Everything that happens gets the
//! next number; whoever follows the chats asks for what came after the number it knows.
use std::path::{Path, PathBuf};

use rand::Rng;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub type Result<T> = std::result::Result<T, Error>;

/// what goes back to who asked: the status, the chat protocol's word for it, and one for people
#[derive(Debug)]
pub struct Error(pub u16, pub &'static str, pub String);

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Error {
        Error(500, "M_UNKNOWN", e.to_string())
    }
}

pub fn no<T>(status: u16, code: &'static str, why: &str) -> Result<T> {
    Err(Error(status, code, why.into()))
}

pub fn forbidden<T>(why: &str) -> Result<T> {
    no(403, "M_FORBIDDEN", why)
}

const TABLES: &str = "
CREATE TABLE meta (k TEXT PRIMARY KEY, v) WITHOUT ROWID;
CREATE TABLE user (id TEXT PRIMARY KEY, password TEXT, profile TEXT NOT NULL DEFAULT '{}', own INTEGER NOT NULL DEFAULT 0, keys_seq INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE TABLE device (user TEXT, id TEXT, name TEXT, token BLOB UNIQUE, keys TEXT, fallback TEXT, PRIMARY KEY (user, id)) WITHOUT ROWID;
CREATE TABLE room (rid INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE);
CREATE TABLE event (seq INTEGER PRIMARY KEY, rid INTEGER NOT NULL, id TEXT NOT NULL UNIQUE, sender TEXT NOT NULL, type TEXT NOT NULL, key TEXT,
  ts INTEGER NOT NULL, content TEXT NOT NULL, prev TEXT, relates TEXT, rel TEXT, redacted TEXT, txn TEXT);
CREATE INDEX event_room ON event (rid, seq);
CREATE INDEX event_relates ON event (relates) WHERE relates IS NOT NULL;
CREATE UNIQUE INDEX event_txn ON event (txn) WHERE txn IS NOT NULL;
CREATE TABLE state (rid INTEGER, type TEXT, key TEXT, seq INTEGER NOT NULL, PRIMARY KEY (rid, type, key)) WITHOUT ROWID;
CREATE TABLE member (user TEXT, rid INTEGER, is_ TEXT NOT NULL, seq INTEGER NOT NULL, since INTEGER NOT NULL, forgotten INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (user, rid)) WITHOUT ROWID;
CREATE INDEX member_room ON member (rid, is_, user);
CREATE TABLE receipt (rid INTEGER, user TEXT, type TEXT, thread TEXT, event TEXT NOT NULL, ts INTEGER NOT NULL, seq INTEGER NOT NULL, PRIMARY KEY (rid, user, type, thread)) WITHOUT ROWID;
CREATE INDEX receipt_seq ON receipt (seq);
CREATE TABLE data (user TEXT, rid INTEGER, type TEXT, content TEXT NOT NULL, seq INTEGER NOT NULL, PRIMARY KEY (user, rid, type)) WITHOUT ROWID;
CREATE INDEX data_seq ON data (user, seq);
CREATE TABLE note (seq INTEGER PRIMARY KEY, user TEXT NOT NULL, device TEXT NOT NULL, json TEXT NOT NULL);
CREATE TABLE once (user TEXT, device TEXT, id TEXT, json TEXT NOT NULL, PRIMARY KEY (user, device, id)) WITHOUT ROWID;
CREATE TABLE cross_key (user TEXT, kind TEXT, json TEXT NOT NULL, PRIMARY KEY (user, kind)) WITHOUT ROWID;
CREATE TABLE backup (user TEXT, version INTEGER, json TEXT NOT NULL, etag INTEGER NOT NULL DEFAULT 0, gone INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (user, version)) WITHOUT ROWID;
CREATE TABLE backup_key (user TEXT, version INTEGER, room TEXT, session TEXT, json TEXT NOT NULL, PRIMARY KEY (user, version, room, session)) WITHOUT ROWID;
CREATE TABLE filter (id INTEGER PRIMARY KEY, json TEXT NOT NULL UNIQUE);
CREATE TABLE file (id TEXT PRIMARY KEY, mime TEXT, name TEXT, size INTEGER, user TEXT) WITHOUT ROWID;
CREATE TABLE handed (id TEXT PRIMARY KEY, seq INTEGER NOT NULL) WITHOUT ROWID;
PRAGMA user_version = 1;
";

pub struct Store {
    pub db: Connection,
    pub server: String,
    pub files: PathBuf,
    /// the last number given
    pub seq: i64,
    written: i64,
}

/// an event as it is kept
pub struct Event {
    pub seq: i64,
    pub rid: i64,
    pub id: String,
    pub sender: String,
    pub kind: String,
    pub key: Option<String>,
    pub ts: i64,
    pub content: String,
    pub prev: Option<String>,
    pub redacted: Option<String>,
    pub txn: Option<String>,
}

pub const EVENT: &str =
    "e.seq, e.rid, e.id, e.sender, e.type, e.key, e.ts, e.content, e.prev, e.redacted, e.txn";

impl Event {
    pub fn of(r: &Row) -> rusqlite::Result<Event> {
        Ok(Event {
            seq: r.get(0)?,
            rid: r.get(1)?,
            id: r.get(2)?,
            sender: r.get(3)?,
            kind: r.get(4)?,
            key: r.get(5)?,
            ts: r.get(6)?,
            content: r.get(7)?,
            prev: r.get(8)?,
            redacted: r.get(9)?,
            txn: r.get(10)?,
        })
    }

    pub fn content(&self) -> Value {
        serde_json::from_str(&self.content).unwrap_or(json!({}))
    }

    /// as everybody gets it; `who`: the user and device that asks, which knows its own messages again
    pub fn json(&self, who: Option<(&str, &str)>) -> Value {
        let mut unsigned = Map::new();
        if let Some(p) = self
            .prev
            .as_deref()
            .and_then(|p| serde_json::from_str::<Value>(p).ok())
        {
            unsigned.insert("prev_content".into(), p);
        }
        if let (Some((u, d)), Some(t)) = (who, self.txn.as_deref()) {
            if let Some(t) = t
                .strip_prefix(u)
                .and_then(|t| t.strip_prefix(' '))
                .and_then(|t| t.strip_prefix(d))
                .and_then(|t| t.strip_prefix(' '))
            {
                unsigned.insert("transaction_id".into(), json!(t));
            }
        }
        let content = self.content();
        let mut v = json!({"event_id": self.id, "sender": self.sender, "type": self.kind, "origin_server_ts": self.ts});
        if let Some(k) = &self.key {
            v["state_key"] = json!(k);
        }
        if self.kind == "m.room.redaction" && content["redacts"].is_string() {
            v["redacts"] = content["redacts"].clone();
        }
        if let Some(by) = &self.redacted {
            unsigned.insert("redacted_by".into(), json!(by));
            unsigned.insert(
                "redacted_because".into(),
                json!({"event_id": by, "type": "m.room.redaction", "sender": self.sender, "origin_server_ts": self.ts, "content": {"redacts": self.id}}),
            );
        }
        v["content"] = content;
        v["unsigned"] = Value::Object(unsigned);
        v
    }
}

/// a new event
pub struct New<'a> {
    pub rid: i64,
    pub sender: &'a str,
    pub kind: &'a str,
    pub key: Option<&'a str>,
    pub content: Value,
    pub ts: Option<i64>,
    pub txn: Option<String>,
}

pub fn random(n: usize) -> String {
    const L: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut r = rand::rngs::OsRng;
    (0..n).map(|_| L[r.gen_range(0..L.len())] as char).collect()
}

/// a sign-in's word is not kept, only what it can be known by
pub fn known_by(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// a number that may have been written as a word
fn num(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .or_else(|| v.as_str()?.trim().parse().ok())
}

impl Store {
    pub fn open(dir: &Path, server: &str) -> Result<Store> {
        let files = dir.join("media");
        std::fs::create_dir_all(&files).map_err(|e| Error(500, "M_UNKNOWN", e.to_string()))?;
        let mut db = Connection::open(dir.join("chat.db"))?;
        // written to the disk in larger pieces; a power cut costs the last moments, never the file
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-8000; PRAGMA temp_store=MEMORY; PRAGMA journal_size_limit=8000000; PRAGMA busy_timeout=20000;",
        )?;
        db.set_prepared_statement_cache_capacity(80);
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 0 {
            let t = db.transaction()?;
            t.execute_batch(TABLES)?;
            t.commit()?;
        }
        let mut s = Store {
            db,
            server: server.into(),
            files,
            seq: 0,
            written: 0,
        };
        // who types gets numbers too, and they are not written down each time: go on well after them
        s.written = s.meta("seq")?.unwrap_or(0);
        s.seq = if s.written > 0 { s.written + 1000 } else { 0 };
        Ok(s)
    }

    pub fn meta(&self, k: &str) -> Result<Option<i64>> {
        Ok(self
            .db
            .prepare_cached("SELECT v FROM meta WHERE k=?")?
            .query_row([k], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, k: &str, v: i64) -> Result<()> {
        self.db
            .prepare_cached(
                "INSERT INTO meta VALUES (?,?) ON CONFLICT (k) DO UPDATE SET v=excluded.v",
            )?
            .execute(params![k, v])?;
        Ok(())
    }

    /// all of it, or nothing
    pub fn whole<T>(&mut self, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        if !self.db.is_autocommit() {
            return f(self);
        }
        let was = self.seq;
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let r = f(self).and_then(|v| {
            if self.seq != was {
                self.set_meta("seq", self.seq)?;
            }
            self.db.execute_batch("COMMIT")?;
            self.written = self.seq;
            Ok(v)
        });
        if r.is_err() {
            let _ = self.db.execute_batch("ROLLBACK");
            self.seq = was;
        }
        r
    }

    pub fn next(&mut self) -> i64 {
        self.seq += 1;
        self.seq
    }

    /// a number for something that is not kept
    pub fn passing(&mut self) -> Result<i64> {
        let n = self.next();
        if n - self.written > 1500 {
            self.set_meta("seq", n)?;
            self.written = n;
        }
        Ok(n)
    }

    // ---- people

    pub fn user_there(&self, user: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM user WHERE id=?")?
            .exists([user])?)
    }

    pub fn profile(&self, user: &str) -> Result<Option<Value>> {
        let p: Option<String> = self
            .db
            .prepare_cached("SELECT profile FROM user WHERE id=?")?
            .query_row([user], |r| r.get(0))
            .optional()?;
        Ok(p.and_then(|p| serde_json::from_str(&p).ok()))
    }

    pub fn member_content(&self, user: &str, is: &str) -> Result<Value> {
        let mut c = json!({"membership": is});
        let p = self.profile(user)?.unwrap_or_default();
        for k in ["displayname", "avatar_url"] {
            if p[k].as_str().is_some_and(|v| !v.is_empty()) {
                c[k] = p[k].clone();
            }
        }
        Ok(c)
    }

    /// a new name or picture, which all chats of that person see
    pub fn set_profile(&mut self, user: &str, change: &Map<String, Value>) -> Result<()> {
        let mut p = self
            .profile(user)?
            .ok_or(Error(404, "M_NOT_FOUND", "no such user".into()))?;
        let was = p.clone();
        for (k, v) in change {
            if v.is_null() {
                p.as_object_mut().map(|o| o.remove(k));
            } else {
                p[k] = v.clone();
            }
        }
        if p == was {
            return Ok(());
        }
        self.db
            .prepare_cached("UPDATE user SET profile=? WHERE id=?")?
            .execute([p.to_string().as_str(), user])?;
        if p["displayname"] == was["displayname"] && p["avatar_url"] == was["avatar_url"] {
            return Ok(());
        }
        for rid in self.rooms_of(user, "join")? {
            let mut c = self.member_content(user, "join")?;
            // what else stood there stays
            if let Some(Value::Object(o)) =
                self.state(rid, "m.room.member", user)?.map(|e| e.content())
            {
                for (k, v) in o {
                    if !matches!(k.as_str(), "displayname" | "avatar_url" | "reason")
                        && c[&k].is_null()
                    {
                        c[&k] = v;
                    }
                }
            }
            self.add(New {
                rid,
                sender: user,
                kind: "m.room.member",
                key: Some(user),
                content: c,
                ts: None,
                txn: None,
            })?;
        }
        Ok(())
    }

    // ---- rooms

    pub fn rid(&self, room: &str) -> Result<i64> {
        self.db
            .prepare_cached("SELECT rid FROM room WHERE id=?")?
            .query_row([room], |r| r.get(0))
            .optional()?
            .ok_or(Error(404, "M_NOT_FOUND", "no such room".into()))
    }

    pub fn room_id(&self, rid: i64) -> Result<String> {
        Ok(self
            .db
            .prepare_cached("SELECT id FROM room WHERE rid=?")?
            .query_row([rid], |r| r.get(0))?)
    }

    pub fn new_room(&mut self, id: &str) -> Result<i64> {
        self.db.execute("INSERT INTO room (id) VALUES (?)", [id])?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn membership(&self, rid: i64, user: &str) -> Result<String> {
        Ok(self
            .db
            .prepare_cached("SELECT is_ FROM member WHERE user=? AND rid=?")?
            .query_row(params![user, rid], |r| r.get(0))
            .optional()?
            .unwrap_or_else(|| "leave".into()))
    }

    pub fn joined(&self, rid: i64, user: &str) -> Result<bool> {
        Ok(self.membership(rid, user)? == "join")
    }

    pub fn must_be_in(&self, rid: i64, user: &str) -> Result<()> {
        if self.joined(rid, user)? {
            return Ok(());
        }
        forbidden("you are not in this room")
    }

    pub fn rooms_of(&self, user: &str, is: &str) -> Result<Vec<i64>> {
        let mut q = self
            .db
            .prepare_cached("SELECT rid FROM member WHERE user=? AND is_=?")?;
        let l = q
            .query_map([user, is], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(l)
    }

    pub fn members(&self, rid: i64, is: &str) -> Result<Vec<String>> {
        let mut q = self
            .db
            .prepare_cached("SELECT user FROM member WHERE rid=? AND is_=?")?;
        let l = q
            .query_map(params![rid, is], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(l)
    }

    pub fn state(&self, rid: i64, kind: &str, key: &str) -> Result<Option<Event>> {
        Ok(self
            .db
            .prepare_cached(&format!(
                "SELECT {EVENT} FROM state s JOIN event e ON e.seq=s.seq WHERE s.rid=? AND s.type=? AND s.key=?"
            ))?
            .query_row(params![rid, kind, key], Event::of)
            .optional()?)
    }

    /// everything that is so now in a room, of what came after `after`
    pub fn states(&self, rid: i64, after: i64) -> Result<Vec<Event>> {
        let mut q = self.db.prepare_cached(&format!(
            "SELECT {EVENT} FROM state s JOIN event e ON e.seq=s.seq WHERE s.rid=? AND s.seq>? ORDER BY e.seq"
        ))?;
        let l = q
            .query_map([rid, after], Event::of)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(l)
    }

    pub fn event(&self, id: &str) -> Result<Option<Event>> {
        Ok(self
            .db
            .prepare_cached(&format!("SELECT {EVENT} FROM event e WHERE e.id=?"))?
            .query_row([id], Event::of)
            .optional()?)
    }

    /// The event of a request that was made before: asked twice, done once
    pub fn done_before(&self, txn: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .prepare_cached("SELECT id FROM event WHERE txn=?")?
            .query_row([txn], |r| r.get(0))
            .optional()?)
    }

    /// how much someone may do, and how much a thing takes
    pub fn power(&self, rid: i64) -> Result<Power> {
        let at = self.state(rid, "m.room.power_levels", "")?;
        let made = if at.is_none() {
            self.state(rid, "m.room.create", "")?.map(|e| e.sender)
        } else {
            None
        };
        Ok(Power {
            levels: at.map(|e| e.content()).unwrap_or(json!({})),
            made,
        })
    }

    /// writes an event down, and what follows from it
    pub fn add(&mut self, n: New) -> Result<String> {
        let id = format!("${}", random(43));
        self.add_as(n, &id, false).map(|_| id)
    }

    pub fn add_as(&mut self, n: New, id: &str, quietly: bool) -> Result<i64> {
        let mut prev = None;
        if let (Some(k), false) = (n.key, quietly) {
            prev = self.state(n.rid, n.kind, k)?.map(|e| e.content);
        }
        let seq = self.next();
        let rel = &n.content["m.relates_to"];
        let (relates, kind) = (rel["event_id"].as_str(), rel["rel_type"].as_str());
        self.db
            .prepare_cached("INSERT INTO event (seq,rid,id,sender,type,key,ts,content,prev,relates,rel,txn) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)")?
            .execute(params![
                seq, n.rid, id, n.sender, n.kind, n.key,
                n.ts.unwrap_or_else(crate::email::now_ms),
                n.content.to_string(), prev,
                relates.filter(|_| kind.is_some()), kind, n.txn
            ])?;
        if let Some(k) = n.key {
            self.now_so(n.rid, n.kind, k, seq, &n.content)?;
        }
        Ok(seq)
    }

    pub fn now_so(
        &mut self,
        rid: i64,
        kind: &str,
        key: &str,
        seq: i64,
        content: &Value,
    ) -> Result<()> {
        self.db
            .prepare_cached(
                "INSERT INTO state VALUES (?,?,?,?) ON CONFLICT DO UPDATE SET seq=excluded.seq",
            )?
            .execute(params![rid, kind, key, seq])?;
        if kind == "m.room.member" {
            let is = content["membership"].as_str().unwrap_or("leave");
            self.db
                .prepare_cached(
                    "INSERT INTO member (user,rid,is_,seq,since) VALUES (?1,?2,?3,?4,?4) ON CONFLICT DO UPDATE SET is_=excluded.is_, seq=excluded.seq, \
                     since=CASE WHEN member.is_=excluded.is_ THEN member.since ELSE excluded.since END, forgotten=0",
                )?
                .execute(params![key, rid, is, seq])?;
        }
        Ok(())
    }

    /// someone's message is taken back: what it said is gone here too
    pub fn redact(&mut self, target: &Event, by: &str) -> Result<()> {
        let left = match (target.kind.as_str(), &target.content()) {
            ("m.room.member", c) => json!({"membership": c["membership"]}),
            (
                "m.room.create"
                | "m.room.power_levels"
                | "m.room.join_rules"
                | "m.room.history_visibility",
                c,
            ) => c.clone(),
            _ => json!({}),
        };
        self.db
            .prepare_cached("UPDATE event SET content=?, prev=NULL, redacted=?, relates=NULL, rel=NULL WHERE seq=?")?
            .execute(params![left.to_string(), by, target.seq])?;
        Ok(())
    }

    // ---- what a person has of their own beside the chats

    pub fn data(&self, user: &str, rid: i64, kind: &str) -> Result<Option<Value>> {
        let c: Option<String> = self
            .db
            .prepare_cached("SELECT content FROM data WHERE user=? AND rid=? AND type=?")?
            .query_row(params![user, rid, kind], |r| r.get(0))
            .optional()?;
        Ok(c.and_then(|c| serde_json::from_str(&c).ok()))
    }

    pub fn set_data(&mut self, user: &str, rid: i64, kind: &str, content: &Value) -> Result<()> {
        if self.data(user, rid, kind)?.as_ref() == Some(content) {
            return Ok(());
        }
        let seq = self.next();
        self.db
            .prepare_cached("INSERT INTO data VALUES (?,?,?,?,?) ON CONFLICT DO UPDATE SET content=excluded.content, seq=excluded.seq")?
            .execute(params![user, rid, kind, content.to_string(), seq])?;
        Ok(())
    }

    /// read up to here; never back again
    pub fn set_receipt(
        &mut self,
        rid: i64,
        user: &str,
        kind: &str,
        thread: &str,
        event: &str,
        ts: i64,
    ) -> Result<()> {
        let was: Option<String> = self
            .db
            .prepare_cached(
                "SELECT event FROM receipt WHERE rid=? AND user=? AND type=? AND thread=?",
            )?
            .query_row(params![rid, user, kind, thread], |r| r.get(0))
            .optional()?;
        if let Some(w) = was {
            let at = |e: &str| -> Result<i64> { Ok(self.event(e)?.map_or(0, |e| e.seq)) };
            if w == event || at(&w)? > at(event)? && at(event)? > 0 {
                return Ok(());
            }
        }
        let seq = self.next();
        self.db
            .prepare_cached("INSERT INTO receipt VALUES (?,?,?,?,?,?,?) ON CONFLICT DO UPDATE SET event=excluded.event, ts=excluded.ts, seq=excluded.seq")?
            .execute(params![rid, user, kind, thread, event, ts, seq])?;
        Ok(())
    }

    /// m.receipt as it is sent on: those of a room after a number. Private ones only to their owner
    pub fn receipts(&self, rid: i64, after: i64, to: i64, who: &str) -> Result<Option<Value>> {
        let mut q = self.db.prepare_cached(
            "SELECT user, type, thread, event, ts FROM receipt WHERE rid=?1 AND seq>?2 AND seq<=?3 AND (type='m.read' OR type='m.read.private' AND user=?4)",
        )?;
        let mut out = json!({});
        let mut rows = q.query(params![rid, after, to, who])?;
        while let Some(r) = rows.next()? {
            let (u, k, th, e): (String, String, String, String) =
                (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            let mut v = json!({"ts": r.get::<_, i64>(4)?});
            if !th.is_empty() {
                v["thread_id"] = json!(th);
            }
            out[e][k][u] = v;
        }
        Ok(Some(out).filter(|o| o.as_object().is_some_and(|o| !o.is_empty())))
    }

    pub fn file_at(&self, id: &str) -> PathBuf {
        self.files.join(&id[..2.min(id.len())]).join(id)
    }

    pub fn keys_changed(&mut self, user: &str) -> Result<()> {
        let n = self.next();
        self.db
            .execute("UPDATE user SET keys_seq=? WHERE id=?", params![n, user])?;
        Ok(())
    }
}

pub struct Power {
    levels: Value,
    /// who made a room without levels may do everything in it
    made: Option<String>,
}

impl Power {
    pub fn of(&self, user: &str) -> i64 {
        if self.made.as_deref() == Some(user) {
            return 100;
        }
        num(&self.levels["users"][user])
            .or_else(|| num(&self.levels["users_default"]))
            .unwrap_or(0)
    }

    pub fn takes(&self, what: &str) -> i64 {
        num(&self.levels[what]).unwrap_or(match what {
            "invite" => 0,
            _ => 50,
        })
    }

    pub fn to_send(&self, kind: &str, state: bool) -> i64 {
        num(&self.levels["events"][kind])
            .or_else(|| {
                num(&self.levels[if state {
                    "state_default"
                } else {
                    "events_default"
                }])
            })
            .unwrap_or(if state && self.made.is_none() { 50 } else { 0 })
    }
}

/// what a program or browser wants to hear of: of these kinds, not of those, so many
#[derive(Clone, Default)]
pub struct Part {
    types: Option<Vec<String>>,
    not: Vec<String>,
    pub rooms: Option<Vec<String>>,
    pub not_rooms: Vec<String>,
    senders: Option<Vec<String>>,
    pub limit: Option<usize>,
    pub lazy: bool,
}

fn fits(l: &[String], t: &str) -> bool {
    l.iter().any(|x| match x.strip_suffix('*') {
        Some(a) => t.starts_with(a),
        None => x == t,
    })
}

impl Part {
    pub fn of(v: &Value) -> Part {
        let l = |k: &str| {
            v[k].as_array().map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect::<Vec<_>>()
            })
        };
        Part {
            types: l("types"),
            not: l("not_types").unwrap_or_default(),
            rooms: l("rooms"),
            not_rooms: l("not_rooms").unwrap_or_default(),
            senders: l("senders"),
            limit: v["limit"].as_u64().map(|n| n as usize),
            lazy: v["lazy_load_members"] == true,
        }
    }

    pub fn takes(&self, kind: &str) -> bool {
        self.types.as_ref().map_or(true, |l| fits(l, kind)) && !fits(&self.not, kind)
    }

    pub fn takes_from(&self, e: &Event) -> bool {
        self.takes(&e.kind)
            && self
                .senders
                .as_ref()
                .map_or(true, |l| l.contains(&e.sender))
    }

    pub fn takes_room(&self, id: &str) -> bool {
        self.rooms.as_ref().map_or(true, |l| fits(l, id)) && !fits(&self.not_rooms, id)
    }

    /// nothing at all: not worth a look
    pub fn nothing(&self) -> bool {
        self.types.as_ref().is_some_and(|l| l.is_empty())
            || self.not_rooms.iter().any(|r| r == "*")
            || self.not.iter().any(|r| r == "*")
    }
}
