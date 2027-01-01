//! What can be asked of the chats, at the addresses and in the words of the Matrix client-server API.
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Limited};
use hyper::{header, Method, StatusCode};
use percent_encoding::percent_decode_str;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use tokio::io::AsyncWriteExt;

use super::hand;
use super::store::{
    forbidden, known_by, no, random, Error, Event, New, Part, Power, Result, Store, EVENT,
};
use super::sync::{Filter, Who};
use super::{Chat, Helper};
use crate::web::{self, set, FileOpts, Req, Resp};

/// who asks
struct Asks {
    user: String,
    device: String,
    /// a bridge or another helper, for one of its users or for a person here
    helper: Option<Arc<Helper>>,
}

struct Ask {
    method: Method,
    /// the parts of the address after /_matrix/
    path: Vec<String>,
    query: Vec<(String, String)>,
    body: Value,
    token: String,
}

impl Ask {
    fn q(&self, k: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.as_str())
    }

    fn word(&self, k: &str) -> &str {
        self.body[k].as_str().unwrap_or("")
    }
}

fn plain(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}

fn reply(status: u16, v: &Value) -> Resp {
    let mut r = web::json(v.to_string());
    *r.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    r
}

pub async fn answer(chat: Arc<Chat>, req: Req) -> Resp {
    let mut r = if req.method() == Method::OPTIONS {
        web::text(StatusCode::OK, "")
    } else {
        match go(chat, req).await {
            Ok(r) => r,
            Err(Error(status, code, why)) => {
                if status >= 500 {
                    println!("{status}: {why}");
                }
                if code == "UIA" {
                    let v =
                        json!({"flows": [{"stages": [why]}], "params": {}, "session": random(16)});
                    return reply(status, &v);
                }
                reply(status, &json!({"errcode": code, "error": why}))
            }
        }
    };
    set(&mut r, "access-control-allow-origin", "*");
    set(
        &mut r,
        "access-control-allow-methods",
        "GET, POST, PUT, DELETE, OPTIONS",
    );
    set(
        &mut r,
        "access-control-allow-headers",
        "X-Requested-With, Content-Type, Authorization",
    );
    r
}

async fn go(chat: Arc<Chat>, req: Req) -> Result<Resp> {
    let path: Vec<String> = req
        .uri()
        .path()
        .trim_start_matches("/_matrix/")
        .split('/')
        .map(plain)
        .collect();
    let query: Vec<(String, String)> = req
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (plain(k), plain(&v.replace('+', " ")))
        })
        .collect();
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_string();
    let mut ask = Ask {
        method: req.method().clone(),
        path,
        query,
        body: Value::Null,
        token,
    };
    let at: Vec<&str> = ask.path.iter().map(|s| s.as_str()).collect();
    match (ask.method.as_str(), &at[..]) {
        ("POST", ["media", "v3" | "r0" | "v1", "upload"]) => {
            let who = chat.who(&ask)?;
            let id = random(32);
            return chat.take_file(&who, &ask, req, &id).await;
        }
        ("PUT", ["media", "v3", "upload", server, id]) if *server == chat.server => {
            let who = chat.who(&ask)?;
            let mine = chat
                .st
                .lock()
                .unwrap()
                .db
                .query_row(
                    "SELECT size IS NULL FROM file WHERE id=? AND user=?",
                    [*id, &who.user],
                    |r| r.get(0),
                )
                .optional()?;
            match mine {
                Some(true) => {}
                Some(false) => return no(409, "M_CANNOT_OVERWRITE_MEDIA", "it is there already"),
                None => return forbidden("not your file"),
            }
            let id = id.to_string();
            return chat.take_file(&who, &ask, req, &id).await;
        }
        ("GET" | "HEAD", ["client", "v1", "media", "download" | "thumbnail", server, id, ..]) => {
            chat.who(&ask)?;
            return chat.give_file(&req, server, id).await;
        }
        _ => {}
    }
    if ask.method != Method::GET {
        let b = Limited::new(req.into_body(), 20 << 20)
            .collect()
            .await
            .map_err(|_| Error(413, "M_TOO_LARGE", "too large".into()))?
            .to_bytes();
        ask.body = if b.iter().all(|c| c.is_ascii_whitespace()) {
            json!({})
        } else {
            serde_json::from_slice(&b).map_err(|e| Error(400, "M_NOT_JSON", e.to_string()))?
        };
    }
    match at[..] {
        ["client", "v3" | "r0", "sync"] => return chat.sync(&ask).await.map(|v| reply(200, &v)),
        ["client", "v1", "appservice", id, "ping"] => {
            let h = chat.helper(&ask.token).filter(|h| h.id == id);
            let Some(h) = h else {
                return forbidden("not your address");
            };
            let t = Instant::now();
            let body = json!({"transaction_id": ask.body["transaction_id"]});
            return match hand::ask(&hand::http(), &h, "POST", "/_matrix/app/v1/ping", &body).await {
                Ok(200..=299) => Ok(reply(
                    200,
                    &json!({"duration_ms": t.elapsed().as_millis() as u64}),
                )),
                Ok(s) => Ok(reply(
                    502,
                    &json!({"errcode": "M_BAD_STATUS", "error": "ping", "status": s, "body": ""}),
                )),
                Err(e) => no(502, "M_CONNECTION_FAILED", &e),
            };
        }
        ["client", "v3" | "r0", "login"] if ask.method == Method::POST => {
            return chat.login(&ask).await.map(|v| reply(200, &v))
        }
        ["client", "v3" | "r0", "register"] => return chat.register(&ask).await,
        _ => {}
    }
    // A search reads years of messages. All chats share one thread: on that one, everybody else waited until it was done.
    if at[..] == ["client", "v3", "search"] {
        let c = chat.clone();
        return tokio::task::spawn_blocking(move || c.simple(&ask))
            .await
            .map_err(|_| Error(500, "M_UNKNOWN", "search".into()))?
            .map(|v| reply(200, &v));
    }
    chat.simple(&ask).map(|v| reply(200, &v))
}

/// a user's name here, from "budi", "@budi" or "@budi:home.lan"
fn full_name(u: &str, server: &str) -> String {
    let u = u.trim().to_lowercase();
    let l = u.strip_prefix('@').unwrap_or(&u);
    match l.split_once(':') {
        Some(_) => format!("@{l}"),
        None => format!("@{l}:{server}"),
    }
}

/// how many wrong passwords in a quarter of an hour
const TRIES: u32 = 10;

impl Chat {
    /// changes something, whole or not at all, and wakes up whoever follows
    pub fn write<T>(&self, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let mut s = self.st.lock().unwrap();
        let r = s.whole(f);
        let n = s.seq;
        drop(s);
        if r.is_ok() {
            self.tell(n);
        }
        r
    }

    fn helper(&self, token: &str) -> Option<Arc<Helper>> {
        let t = known_by(token);
        self.helpers
            .iter()
            .find(|h| known_by(&h.as_token) == t)
            .cloned()
    }

    fn who(&self, a: &Ask) -> Result<Asks> {
        if a.token.is_empty() {
            return no(401, "M_MISSING_TOKEN", "sign in first");
        }
        if let Some(h) = self.helper(&a.token) {
            let user = a.q("user_id").map_or(h.bot.clone(), String::from);
            if !h.may_be(&user) {
                return forbidden("not one of your users");
            }
            if !self.st.lock().unwrap().user_there(&user)? {
                return forbidden("this user is not registered");
            }
            let device = a
                .q("device_id")
                .or(a.q("org.matrix.msc3202.device_id"))
                .unwrap_or("")
                .into();
            return Ok(Asks {
                user,
                device,
                helper: Some(h),
            });
        }
        let s = self.st.lock().unwrap();
        let got =
            s.db.prepare_cached("SELECT user, id FROM device WHERE token=?")?
                .query_row([known_by(&a.token)], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
        match got {
            Some((user, device)) => Ok(Asks {
                user,
                device,
                helper: None,
            }),
            None => no(401, "M_UNKNOWN_TOKEN", "this sign-in is not known here"),
        }
    }

    // ---- signing in

    async fn right_password(&self, user: &str, password: &str) -> Result<()> {
        let quarter = Duration::from_secs(900);
        {
            let mut w = self.wrong.lock().unwrap();
            w.retain(|_, (_, t)| t.elapsed() < quarter);
            if w.get(user).is_some_and(|(n, _)| *n >= TRIES) {
                return no(
                    429,
                    "M_LIMIT_EXCEEDED",
                    "too many wrong passwords: wait a quarter of an hour",
                );
            }
        }
        let hash: Option<String> = self
            .st
            .lock()
            .unwrap()
            .db
            .query_row("SELECT password FROM user WHERE id=?", [user], |r| r.get(0))
            .optional()?
            .flatten();
        let pw = password.to_string();
        let ok = tokio::task::spawn_blocking(move || {
            // (someone who is not there takes as long)
            match hash {
                Some(h) => bcrypt::verify(pw, &h).unwrap_or(false),
                None => {
                    let _ = bcrypt::hash(pw, 10);
                    false
                }
            }
        })
        .await
        .unwrap_or(false);
        if ok {
            self.wrong.lock().unwrap().remove(user);
            return Ok(());
        }
        let mut w = self.wrong.lock().unwrap();
        w.entry(user.into()).or_insert((0, Instant::now())).0 += 1;
        forbidden("wrong user name or password")
    }

    fn sign_in(&self, user: &str, a: &Ask) -> Result<Value> {
        let device = Some(a.word("device_id"))
            .filter(|d| !d.is_empty())
            .map_or_else(|| random(10).to_uppercase(), String::from);
        let token = random(48);
        self.write(|s| {
            s.db.execute(
                "INSERT INTO device (user,id,name,token) VALUES (?,?,?,?) ON CONFLICT (user,id) DO UPDATE SET token=excluded.token",
                params![user, device, a.word("initial_device_display_name"), known_by(&token)],
            )?;
            Ok(())
        })?;
        Ok(
            json!({"user_id": user, "access_token": token, "device_id": device, "home_server": self.server}),
        )
    }

    async fn login(&self, a: &Ask) -> Result<Value> {
        let name = a.body["identifier"]["user"]
            .as_str()
            .unwrap_or(a.word("user"));
        let user = full_name(name, &self.server);
        match a.word("type") {
            "m.login.password" => self.right_password(&user, a.word("password")).await?,
            "m.login.application_service" => match self.helper(&a.token) {
                Some(h) if h.may_be(&user) && self.st.lock().unwrap().user_there(&user)? => {}
                _ => return forbidden("not one of your users"),
            },
            _ => return no(400, "M_UNKNOWN", "this way to sign in is not known here"),
        }
        self.sign_in(&user, a)
    }

    async fn register(&self, a: &Ask) -> Result<Resp> {
        if a.path.get(3).is_some() {
            return no(404, "M_UNRECOGNIZED", "not here");
        }
        let name = a.word("username").to_lowercase();
        let user = full_name(&name, &self.server);
        let local = user[1..].split(':').next().unwrap_or("");
        let fine = !local.is_empty()
            && user.len() < 250
            && user.ends_with(&format!(":{}", self.server))
            && local
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._=-/+".contains(&b));
        if let ("m.login.application_service", h) = (a.word("type"), self.helper(&a.token)) {
            let Some(h) = h else {
                return no(401, "M_UNKNOWN_TOKEN", "not known here");
            };
            if !h.may_be(&user) {
                return no(400, "M_EXCLUSIVE", "not one of your users");
            }
            if !self.write(|s| s.new_user(&user, None, false))? {
                return no(400, "M_USER_IN_USE", "there already");
            }
            return Ok(reply(200, &json!({"user_id": user})));
        }
        let Some(word) = &self.invite else {
            return forbidden("new accounts are switched off");
        };
        if !fine {
            return no(
                400,
                "M_INVALID_USERNAME",
                "small letters, digits and . _ = - / + only",
            );
        }
        if self.helpers.iter().any(|h| h.owns(&user)) {
            return no(400, "M_EXCLUSIVE", "this name is kept for a bridge");
        }
        let there: Option<bool> = self
            .st
            .lock()
            .unwrap()
            .db
            .query_row(
                "SELECT password IS NOT NULL OR own=0 FROM user WHERE id=?",
                [&user],
                |r| r.get(0),
            )
            .optional()?;
        // (an account that came from the other version has no password here yet: whoever knows the word gives it one)
        if there == Some(true) {
            return no(400, "M_USER_IN_USE", "this name is taken");
        }
        if a.body["auth"]["type"] != "m.login.registration_token" {
            let v = json!({"flows": [{"stages": ["m.login.registration_token"]}], "params": {}, "session": random(16)});
            return Ok(reply(401, &v));
        }
        if known_by(a.body["auth"]["token"].as_str().unwrap_or("")) != known_by(word) {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let v = json!({"flows": [{"stages": ["m.login.registration_token"]}], "params": {}, "session": a.body["auth"]["session"],
                           "completed": [], "errcode": "M_FORBIDDEN", "error": "the registration token is wrong"});
            return Ok(reply(401, &v));
        }
        let pw = a.word("password").to_string();
        if pw.chars().count() < 8 {
            return no(400, "M_WEAK_PASSWORD", "at least 8 letters");
        }
        let hash = tokio::task::spawn_blocking(move || bcrypt::hash(pw, 10))
            .await
            .ok()
            .and_then(|r| r.ok())
            .ok_or(Error(500, "M_UNKNOWN", "bcrypt".into()))?;
        self.write(|s| {
            s.new_user(&user, Some(&hash), true)?;
            s.db.execute("UPDATE user SET password=? WHERE id=?", [&hash, &user])?;
            Ok(())
        })?;
        if a.body["inhibit_login"] == true {
            return Ok(reply(200, &json!({"user_id": user})));
        }
        self.sign_in(&user, a).map(|v| reply(200, &v))
    }

    // ---- what is new

    async fn sync(&self, a: &Ask) -> Result<Value> {
        let who = self.who(a)?;
        let w = Who {
            user: &who.user,
            device: &who.device,
        };
        let since = match a.q("since") {
            None | Some("") => None,
            Some(t) => Some({
                let s = self.st.lock().unwrap();
                match t.strip_prefix('s').and_then(|n| n.parse::<i64>().ok()) {
                    Some(n) => n.min(s.seq),
                    // a place of the other version: up to where its chats came over
                    None => s.meta("begun")?.unwrap_or(0),
                }
            }),
        };
        let filter = match a.q("filter") {
            Some(f) if f.starts_with('{') => serde_json::from_str(f).unwrap_or_default(),
            Some(f) => self.st.lock().unwrap().filter(f)?,
            None => json!({}),
        };
        let filter = Filter::of(&filter);
        if let Some(n) = since {
            // what was delivered is not needed any more
            let s = self.st.lock().unwrap();
            let old =
                s.db.prepare_cached("SELECT 1 FROM note WHERE user=? AND device=? AND seq<=?")?
                    .exists(params![w.user, w.device, n])?;
            if old {
                s.db.execute(
                    "DELETE FROM note WHERE user=? AND device=? AND seq<=?",
                    params![w.user, w.device, n],
                )?;
            }
        }
        let wait = a
            .q("timeout")
            .and_then(|t| t.parse().ok())
            .unwrap_or(0u64)
            .min(120_000);
        let until = tokio::time::Instant::now() + Duration::from_millis(wait);
        let mut news = self.news.subscribe();
        let mut since_now = since;
        loop {
            let _ = news.borrow_and_update();
            {
                let s = self.st.lock().unwrap();
                let t = self.typing.lock().unwrap();
                if let Some(v) = s.sync(&w, since_now, &filter, &t)? {
                    return Ok(v);
                }
                // nothing in between was for this person: not looked at again
                since_now = Some(s.seq);
            }
            let rest = tokio::time::timeout_at(until, news.changed()).await;
            if rest.is_err() {
                let n = since_now.unwrap_or(0);
                let mut v = json!({"next_batch": format!("s{n}")});
                if !w.device.is_empty() {
                    let s = self.st.lock().unwrap();
                    v["device_one_time_keys_count"] =
                        json!({"signed_curve25519": s.keys_left(w.user, w.device)?});
                }
                return Ok(v);
            }
            // what comes in one go is told in one go
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    // ---- files

    async fn take_file(&self, who: &Asks, a: &Ask, req: Req, id: &str) -> Result<Resp> {
        let mime = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        let io = |e: std::io::Error| Error(500, "M_UNKNOWN", e.to_string());
        let to = self.st.lock().unwrap().file_at(id);
        let part = to.with_extension("part");
        tokio::fs::create_dir_all(to.parent().unwrap())
            .await
            .map_err(io)?;
        let mut f = tokio::fs::File::create(&part).await.map_err(io)?;
        let mut body = req.into_body();
        let mut n = 0u64;
        let r = loop {
            match body.frame().await {
                None => break Ok(()),
                Some(Err(e)) => break Err(Error(400, "M_UNKNOWN", e.to_string())),
                Some(Ok(b)) => {
                    let Ok(b) = b.into_data() else { continue };
                    n += b.len() as u64;
                    if n > self.largest {
                        break Err(Error(413, "M_TOO_LARGE", "the file is too large".into()));
                    }
                    if let Err(e) = f.write_all(&b).await {
                        break Err(io(e));
                    }
                }
            }
        };
        let r = match r {
            Ok(()) => f.flush().await.map_err(io),
            e => e,
        };
        drop(f);
        if let Err(e) = r {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
        tokio::fs::rename(&part, &to).await.map_err(io)?;
        self.write(|s| {
            s.db.execute(
                "INSERT INTO file VALUES (?,?,?,?,?) ON CONFLICT DO UPDATE SET mime=excluded.mime, name=excluded.name, size=excluded.size",
                params![id, mime, a.q("filename"), n as i64, who.user],
            )?;
            Ok(())
        })?;
        Ok(reply(
            200,
            &json!({"content_uri": format!("mxc://{}/{id}", self.server)}),
        ))
    }

    async fn give_file(&self, req: &Req, server: &str, id: &str) -> Result<Resp> {
        let there = if server == self.server {
            let s = self.st.lock().unwrap();
            let sql = "SELECT mime, name FROM file WHERE id=? AND size IS NOT NULL";
            let f: Option<(Option<String>, Option<String>)> =
                s.db.query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?;
            f.map(|(m, n)| (m, n, s.file_at(id)))
        } else {
            None
        };
        let Some((mime, name, at)) = there else {
            return no(404, "M_NOT_FOUND", "this file is not here");
        };
        let mime = mime
            .filter(|m| header::HeaderValue::from_str(m).is_ok())
            .unwrap_or("application/octet-stream".into());
        let o = FileOpts {
            content_type: Some(&mime),
            gzip: false,
            ..Default::default()
        };
        let mut r = web::send_file(req.headers(), req.method(), &at, o).await;
        // only pictures, sound and video are shown where they are; nothing runs as a page of the chat's address
        let kind = mime.split(';').next().unwrap_or("").to_lowercase();
        let shown = (["image/", "audio/", "video/"]
            .iter()
            .any(|k| kind.starts_with(k))
            && !kind.contains("svg"))
            || kind == "text/plain";
        let mut d = String::from(if shown { "inline" } else { "attachment" });
        if let Some(n) = name.filter(|n| !n.is_empty()) {
            d.push_str(&format!(
                "; filename*=utf-8''{}",
                crate::email::matrix::enc(&n)
            ));
        }
        set(&mut r, "content-disposition", &d);
        set(&mut r, "content-security-policy", "sandbox; default-src 'none'; style-src 'unsafe-inline'; media-src 'self'; object-src 'self'");
        set(&mut r, "x-content-type-options", "nosniff");
        set(
            &mut r,
            "cache-control",
            "private, max-age=31536000, immutable",
        );
        Ok(r)
    }

    // ---- the rest: asked and answered at once

    fn simple(&self, a: &Ask) -> Result<Value> {
        let at: Vec<&str> = a.path.iter().map(|s| s.as_str()).collect();
        let m = a.method.as_str();
        if let ["client", "versions"] = at[..] {
            let v: Vec<String> = (1..=11).map(|n| format!("v1.{n}")).collect();
            return Ok(json!({"versions": v, "unstable_features": {}}));
        }
        let ["client", _, rest @ ..] = &at[..] else {
            return no(404, "M_UNRECOGNIZED", "not known here");
        };
        if let ("GET", ["login"]) = (m, rest) {
            return Ok(
                json!({"flows": [{"type": "m.login.password"}, {"type": "m.login.application_service"}]}),
            );
        }
        let who = self.who(a)?;
        let me = who.user.as_str();
        let done = Ok(json!({}));
        match (m, rest) {
            ("GET", ["account", "whoami"]) => {
                let mut v = json!({"user_id": me, "is_guest": false});
                if !who.device.is_empty() {
                    v["device_id"] = json!(who.device);
                }
                Ok(v)
            }
            ("GET", ["capabilities"]) => Ok(json!({"capabilities": {
                "m.room_versions": {"default": "11", "available": {"10": "stable", "11": "stable"}},
                "m.change_password": {"enabled": false}, "m.set_displayname": {"enabled": true}, "m.set_avatar_url": {"enabled": true}}})),
            ("GET", ["media", "config"]) => Ok(json!({"m.upload.size": self.largest})),
            ("GET", ["media", "preview_url"]) | ("GET", ["voip", "turnServer"]) => done,
            ("GET", ["publicRooms"]) | ("POST", ["publicRooms"]) => {
                Ok(json!({"chunk": [], "total_room_count_estimate": 0}))
            }
            ("POST", ["logout"]) => self.sign_out(&who, &[who.device.clone()]),
            ("POST", ["logout", "all"]) => {
                let l = self.st.lock().unwrap().devices(me)?;
                self.sign_out(&who, &l.iter().map(|d| d.0.clone()).collect::<Vec<_>>())
            }
            ("GET", ["devices"]) => {
                let l = self.st.lock().unwrap().devices(me)?;
                Ok(
                    json!({"devices": l.iter().map(|(d, n)| json!({"device_id": d, "display_name": n})).collect::<Vec<_>>()}),
                )
            }
            ("GET", ["devices", id]) => {
                let l = self.st.lock().unwrap().devices(me)?;
                match l.iter().find(|d| d.0 == *id) {
                    Some((d, n)) => Ok(json!({"device_id": d, "display_name": n})),
                    None => no(404, "M_NOT_FOUND", "no such device"),
                }
            }
            ("PUT", ["devices", id]) => self.write(|s| {
                s.db.execute(
                    "UPDATE device SET name=? WHERE user=? AND id=?",
                    params![a.word("display_name"), me, id],
                )?;
                Ok(json!({}))
            }),
            ("DELETE", ["devices", id]) => {
                self.sure(&who, a)?;
                self.sign_out(&who, &[id.to_string()])
            }
            ("POST", ["delete_devices"]) => {
                self.sure(&who, a)?;
                let l: Vec<String> =
                    serde_json::from_value(a.body["devices"].clone()).unwrap_or_default();
                self.sign_out(&who, &l)
            }
            // names and pictures
            ("GET", ["profile", user]) => self.profile(user),
            ("GET", ["profile", user, k]) => {
                let p = self.profile(user)?;
                match &p[*k] {
                    Value::Null if matches!(*k, "displayname" | "avatar_url") => done,
                    Value::Null => no(404, "M_NOT_FOUND", "not set"),
                    v => Ok(json!({*k: v})),
                }
            }
            ("PUT" | "DELETE", ["profile", user, k]) => {
                if *user != me {
                    return forbidden("not your profile");
                }
                let v = if m == "PUT" {
                    a.body[*k].clone()
                } else {
                    Value::Null
                };
                self.write(|s| s.set_profile(me, &Map::from_iter([(k.to_string(), v)])))?;
                done
            }
            ("POST", ["user_directory", "search"]) => self
                .st
                .lock()
                .unwrap()
                .find_people(me, a.word("search_term")),
            // the person's own things
            ("POST", ["user", _, "filter"]) => self.write(|s| {
                let t = a.body.to_string();
                s.db.execute("INSERT OR IGNORE INTO filter (json) VALUES (?)", [&t])?;
                let n: i64 =
                    s.db.query_row("SELECT id FROM filter WHERE json=?", [&t], |r| r.get(0))?;
                Ok(json!({"filter_id": n.to_string()}))
            }),
            ("GET", ["user", _, "filter", id]) => self.st.lock().unwrap().filter(id),
            ("GET" | "PUT" | "DELETE", ["user", user, more @ ..]) => {
                if *user != me {
                    return forbidden("not yours");
                }
                self.own(m, me, more, &a.body)
            }
            (_, ["pushrules", more @ ..]) => self.rules(m, me, more, a),
            ("GET", ["pushers"]) => Ok(json!({"pushers": []})),
            ("POST", ["pushers", "set"]) => done,
            ("GET", ["presence", ..]) => Ok(json!({"presence": "offline"})),
            ("PUT", ["presence", ..]) => done,
            // rooms
            ("GET", ["joined_rooms"]) => {
                let s = self.st.lock().unwrap();
                let l = s
                    .rooms_of(me, "join")?
                    .into_iter()
                    .map(|r| s.room_id(r))
                    .collect::<Result<Vec<_>>>()?;
                Ok(json!({"joined_rooms": l}))
            }
            ("POST", ["createRoom"]) => {
                let l = a.body["invite"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|u| u.as_str());
                self.expect(l)?;
                self.write(|s| s.create(&who.user, &a.body))
            }
            ("POST", ["join", room]) | ("POST", ["rooms", room, "join"]) => {
                self.write(|s| {
                    let rid = s.rid(room)?;
                    s.join(rid, me, who.helper.as_deref(), &a.body)
                })?;
                Ok(json!({"room_id": room}))
            }
            ("POST", ["search"]) => search(&self.st, me, a),
            (_, ["rooms", room, more @ ..]) => self.room(m, &who, room, more, a),
            // keys: the chats are not encrypted here, but the chat page wants a place for its own
            (_, ["keys", ..] | ["room_keys", ..] | ["sendToDevice", ..]) => {
                self.keys(m, &who, &rest[..], a)
            }
            _ => no(404, "M_UNRECOGNIZED", "not known here"),
        }
    }

    /// a bridge's user may be asked into a room before the bridge has told of it
    fn expect<'a>(&self, l: impl IntoIterator<Item = &'a str>) -> Result<()> {
        for u in l {
            if self.helpers.iter().any(|h| h.owns(u)) && !self.st.lock().unwrap().user_there(u)? {
                self.write(|s| s.new_user(u, None, false))?;
            }
        }
        Ok(())
    }

    fn profile(&self, user: &str) -> Result<Value> {
        self.st.lock().unwrap().profile(user)?.ok_or(Error(
            404,
            "M_NOT_FOUND",
            "no such user".into(),
        ))
    }

    fn sign_out(&self, who: &Asks, l: &[String]) -> Result<Value> {
        self.write(|s| {
            for d in l {
                for t in [
                    "device WHERE user=? AND id=?",
                    "once WHERE user=? AND device=?",
                    "note WHERE user=? AND device=?",
                ] {
                    s.db.execute(&format!("DELETE FROM {t}"), [&who.user, d])?;
                }
            }
            s.keys_changed(&who.user)?;
            Ok(json!({}))
        })
    }

    /// Something that is only done with the password once more. The first time it is asked for
    fn sure(&self, who: &Asks, a: &Ask) -> Result<()> {
        if who.helper.is_some() {
            return Ok(());
        }
        let hash: Option<String> = self.st.lock().unwrap().db.query_row(
            "SELECT password FROM user WHERE id=?",
            [&who.user],
            |r| r.get(0),
        )?;
        let Some(h) = hash else { return Ok(()) };
        let mut w = self.wrong.lock().unwrap();
        let tries = w.entry(who.user.clone()).or_insert((0, Instant::now()));
        match a.body["auth"]["password"].as_str() {
            Some(p) if tries.0 < TRIES && bcrypt::verify(p, &h).unwrap_or(false) => {
                w.remove(&who.user);
                Ok(())
            }
            Some(_) => {
                tries.0 += 1;
                forbidden("wrong password")
            }
            None => no(401, "UIA", "m.login.password"),
        }
    }

    fn own(&self, m: &str, me: &str, more: &[&str], body: &Value) -> Result<Value> {
        let room = |s: &Store, r: &str| -> Result<i64> { s.rid(r) };
        match (m, more) {
            ("GET", ["account_data", k]) => self.st.lock().unwrap().data(me, 0, k)?.ok_or(Error(
                404,
                "M_NOT_FOUND",
                "not set".into(),
            )),
            ("PUT", ["account_data", k]) => {
                self.write(|s| s.set_data(me, 0, k, body).map(|_| json!({})))
            }
            ("GET", ["rooms", r, "account_data", k]) => {
                let s = self.st.lock().unwrap();
                s.data(me, room(&s, r)?, k)?
                    .ok_or(Error(404, "M_NOT_FOUND", "not set".into()))
            }
            ("PUT", ["rooms", r, "account_data", k]) => self.write(|s| {
                let r = room(s, r)?;
                s.set_data(me, r, k, body).map(|_| json!({}))
            }),
            (_, ["rooms", r, "tags", tag @ ..]) => self.write(|s| {
                let r = room(s, r)?;
                let mut t = s.data(me, r, "m.tag")?.unwrap_or(json!({"tags": {}}));
                if !t["tags"].is_object() {
                    t["tags"] = json!({});
                }
                match (m, tag) {
                    ("GET", []) => return Ok(t),
                    ("PUT", [k]) => t["tags"][*k] = body.clone(),
                    ("DELETE", [k]) => {
                        t["tags"].as_object_mut().map(|o| o.remove(*k));
                    }
                    _ => return no(404, "M_UNRECOGNIZED", "not known here"),
                }
                s.set_data(me, r, "m.tag", &t).map(|_| json!({}))
            }),
            _ => no(404, "M_UNRECOGNIZED", "not known here"),
        }
    }

    /// what is worth a sound: kept as the setting m.push_rules
    fn rules(&self, m: &str, me: &str, more: &[&str], a: &Ask) -> Result<Value> {
        let gone = || Error(404, "M_NOT_FOUND", "no such rule".into());
        self.write(|s| {
            let mut all = s
                .data(me, 0, "m.push_rules")?
                .unwrap_or_else(|| usual_rules(me));
            let (kind, id, part) = match more {
                [] => return Ok(all),
                ["global"] => return Ok(all["global"].take()),
                ["global", k, id, part @ ..] => (*k, *id, part.first().copied()),
                _ => return Err(gone()),
            };
            if !["override", "underride", "sender", "room", "content"].contains(&kind) {
                return Err(gone());
            }
            if !all["global"][kind].is_array() {
                all["global"][kind] = json!([]);
            }
            let l = all["global"][kind].as_array_mut().unwrap();
            let at = l.iter().position(|r| r["rule_id"] == id);
            match (m, part, at) {
                ("GET", None, Some(i)) => return Ok(l[i].take()),
                ("GET", Some(p), Some(i)) => return Ok(json!({p: l[i][p]})),
                ("PUT", Some(p @ ("enabled" | "actions")), Some(i)) => l[i][p] = a.body[p].clone(),
                ("PUT", None, _) => {
                    let mut r = a.body.clone();
                    r["rule_id"] = json!(id);
                    r["default"] = json!(false);
                    r["enabled"] = at.map_or(json!(true), |i| l[i]["enabled"].clone());
                    if let Some(i) = at {
                        l.remove(i);
                    }
                    let to = |k: &str| {
                        a.q(k)
                            .and_then(|b| l.iter().position(|r| r["rule_id"] == b))
                    };
                    let i = to("before").or(to("after").map(|i| i + 1)).unwrap_or(0);
                    // the server's master switch stays the first
                    let i =
                        i.max(l.first().is_some_and(|r| r["rule_id"] == ".m.rule.master") as usize);
                    l.insert(i.min(l.len()), r);
                }
                ("DELETE", None, Some(i)) => {
                    l.remove(i);
                }
                _ => return Err(gone()),
            }
            s.set_data(me, 0, "m.push_rules", &all).map(|_| json!({}))
        })
    }

    // ---- one room

    fn room(&self, m: &str, who: &Asks, room: &str, more: &[&str], a: &Ask) -> Result<Value> {
        let me = who.user.as_str();
        let ts = a
            .q("ts")
            .filter(|_| who.helper.is_some())
            .and_then(|t| t.parse().ok());
        let txn = |t: &str| Some(format!("{me} {} {t}", who.device));
        // whoever may see the room: also someone who was asked in, or was there
        let look = || -> Result<(std::sync::MutexGuard<Store>, i64)> {
            let s = self.st.lock().unwrap();
            let rid = s.rid(room)?;
            let bot = who.helper.as_ref().is_some_and(|h| {
                s.has_one_of(h, rid, &mut Default::default())
                    .unwrap_or(false)
            });
            if !bot {
                s.must_be_in(rid, me)?;
            }
            Ok((s, rid))
        };
        match (m, more) {
            ("PUT" | "POST", ["send", kind, rest @ ..]) => {
                let t = rest.first().and_then(|t| txn(t));
                self.write(|s| {
                    let rid = s.rid(room)?;
                    s.send(rid, who, kind, None, a.body.clone(), ts, t)
                        .map(|e| json!({"event_id": e}))
                })
            }
            ("PUT", ["redact", event, t]) => self.write(|s| {
                let rid = s.rid(room)?;
                let mut c = a.body.clone();
                c["redacts"] = json!(event);
                s.send(rid, who, "m.room.redaction", None, c, ts, txn(t))
                    .map(|e| json!({"event_id": e}))
            }),
            ("GET", ["state"]) => {
                let (s, rid) = look()?;
                Ok(Value::Array(
                    s.states(rid, 0)?
                        .iter()
                        .map(|e| with_room(e.json(None), room))
                        .collect(),
                ))
            }
            ("GET", ["state", kind, rest @ ..]) => {
                let (s, rid) = look()?;
                let e = s
                    .state(rid, kind, rest.first().copied().unwrap_or(""))?
                    .ok_or(Error(404, "M_NOT_FOUND", "not set".into()))?;
                Ok(if a.q("format") == Some("event") {
                    with_room(e.json(None), room)
                } else {
                    e.content()
                })
            }
            ("PUT", ["state", kind, rest @ ..]) => {
                let key = rest.first().copied().unwrap_or("");
                self.write(|s| {
                    let rid = s.rid(room)?;
                    s.send(rid, who, kind, Some(key), a.body.clone(), ts, None)
                        .map(|e| json!({"event_id": e}))
                })
            }
            ("POST", [what @ ("invite" | "kick" | "ban" | "unban")]) => {
                let user = a.word("user_id");
                self.expect([user])?;
                self.write(|s| {
                    let rid = s.rid(room)?;
                    if *what != "ban" && *what != "unban" && !s.user_there(user)? {
                        return no(404, "M_NOT_FOUND", "no such user here");
                    }
                    let mut c = if *what == "invite" {
                        s.member_content(user, "invite")?
                    } else {
                        json!({"membership": if *what == "ban" { "ban" } else { "leave" }})
                    };
                    if let Some(r) = a.body["reason"].as_str() {
                        c["reason"] = json!(r);
                    }
                    s.send(rid, who, "m.room.member", Some(user), c, ts, None)
                        .map(|_| json!({}))
                })
            }
            ("POST", ["leave"]) => self.write(|s| {
                let rid = s.rid(room)?;
                if matches!(s.membership(rid, me)?.as_str(), "join" | "invite") {
                    let mut c = json!({"membership": "leave"});
                    if let Some(r) = a.body["reason"].as_str() {
                        c["reason"] = json!(r);
                    }
                    s.add(New {
                        rid,
                        sender: me,
                        kind: "m.room.member",
                        key: Some(me),
                        content: c,
                        ts: None,
                        txn: None,
                    })?;
                }
                Ok(json!({}))
            }),
            ("POST", ["forget"]) => self.write(|s| {
                let rid = s.rid(room)?;
                if s.joined(rid, me)? {
                    return no(400, "M_UNKNOWN", "leave it first");
                }
                s.forget(rid, me).map(|_| json!({}))
            }),
            ("GET", ["joined_members"]) => {
                let (s, rid) = look()?;
                let mut l = Map::new();
                for e in s
                    .states(rid, 0)?
                    .iter()
                    .filter(|e| e.kind == "m.room.member")
                {
                    let c = e.content();
                    if c["membership"] == "join" {
                        l.insert(e.key.clone().unwrap_or_default(), json!({"display_name": c["displayname"], "avatar_url": c["avatar_url"]}));
                    }
                }
                Ok(json!({"joined": l}))
            }
            ("GET", ["members"]) => {
                let (s, rid) = look()?;
                let fits = |c: &Value| {
                    a.q("membership").map_or(true, |m| c["membership"] == m)
                        && a.q("not_membership").map_or(true, |m| c["membership"] != m)
                };
                let l: Vec<Value> = s
                    .states(rid, 0)?
                    .iter()
                    .filter(|e| e.kind == "m.room.member" && fits(&e.content()))
                    .map(|e| with_room(e.json(None), room))
                    .collect();
                Ok(json!({"chunk": l}))
            }
            ("GET", ["messages"]) => {
                let (s, rid) = look()?;
                let part: Value = a
                    .q("filter")
                    .and_then(|f| serde_json::from_str(f).ok())
                    .unwrap_or_default();
                let part = Part::of(&part);
                let most = a
                    .q("limit")
                    .and_then(|l| l.parse().ok())
                    .or(part.limit)
                    .unwrap_or(10usize)
                    .clamp(1, 1000);
                let back = a.q("dir") != Some("f");
                let from = match a.q("from").filter(|f| !f.is_empty()) {
                    None if back => s.seq,
                    None => 0,
                    Some(f) => match f.strip_prefix('s').and_then(|n| n.parse().ok()) {
                        Some(n) => n,
                        // a place of the other version: what came over is all there is
                        None => return Ok(json!({"start": f, "chunk": [], "state": []})),
                    },
                };
                let (l, end, more) =
                    s.page(rid, from, if back { 0 } else { s.seq }, most, &part, back)?;
                let mut v = json!({"start": format!("s{from}"), "chunk": l.iter().map(|e| with_room(e.json(Some((me, &who.device))), room)).collect::<Vec<_>>()});
                if more {
                    v["end"] = json!(format!("s{end}"));
                }
                if part.lazy {
                    let mut st = vec![];
                    for u in l.iter().map(|e| e.sender.as_str()).collect::<HashSet<_>>() {
                        st.extend(
                            s.state(rid, "m.room.member", u)?
                                .map(|e| with_room(e.json(None), room)),
                        );
                    }
                    v["state"] = json!(st);
                }
                Ok(v)
            }
            ("GET", ["event", id]) => {
                let (s, rid) = look()?;
                match s.event(id)?.filter(|e| e.rid == rid) {
                    Some(e) => Ok(with_room(e.json(Some((me, &who.device))), room)),
                    None => no(404, "M_NOT_FOUND", "no such event"),
                }
            }
            ("GET", ["context", id]) => {
                let (s, rid) = look()?;
                let e = s.event(id)?.filter(|e| e.rid == rid).ok_or(Error(
                    404,
                    "M_NOT_FOUND",
                    "no such event".into(),
                ))?;
                let n = a
                    .q("limit")
                    .and_then(|l| l.parse().ok())
                    .unwrap_or(10usize)
                    .min(200)
                    / 2;
                let part = Part::default();
                let (b, start, _) = s.page(rid, e.seq - 1, 0, n, &part, true)?;
                let (f, end, _) = s.page(rid, e.seq, s.seq, n, &part, false)?;
                let j = |l: &[Event]| {
                    l.iter()
                        .map(|e| with_room(e.json(Some((me, &who.device))), room))
                        .collect::<Vec<_>>()
                };
                Ok(
                    json!({"start": format!("s{start}"), "end": format!("s{end}"), "event": with_room(e.json(None), room), "events_before": j(&b), "events_after": j(&f),
                          "state": s.states(rid, 0)?.iter().map(|e| with_room(e.json(None), room)).collect::<Vec<_>>()}),
                )
            }
            ("GET", ["relations", id, more @ ..]) => {
                let (s, rid) = look()?;
                let back = a.q("dir") != Some("f");
                let most = a
                    .q("limit")
                    .and_then(|l| l.parse().ok())
                    .unwrap_or(50i64)
                    .clamp(1, 500);
                let from = a
                    .q("from")
                    .and_then(|f| f.strip_prefix('s')?.parse().ok())
                    .unwrap_or(if back { i64::MAX } else { 0 });
                let mut q = s.db.prepare_cached(&format!(
                    "SELECT {EVENT} FROM event e WHERE e.relates=?1 AND e.rid=?2 AND (?3='' OR e.rel=?3) AND (?4='' OR e.type=?4) AND e.seq{}?5 ORDER BY e.seq {} LIMIT ?6",
                    if back { "<" } else { ">" },
                    if back { "DESC" } else { "" }
                ))?;
                let (rel, kind) = (
                    more.first().copied().unwrap_or(""),
                    more.get(1).copied().unwrap_or(""),
                );
                let l: Vec<Event> = q
                    .query_map(params![id, rid, rel, kind, from, most], Event::of)?
                    .collect::<rusqlite::Result<_>>()?;
                let mut v = json!({"chunk": l.iter().map(|e| with_room(e.json(None), room)).collect::<Vec<_>>()});
                if l.len() as i64 == most {
                    v["next_batch"] = json!(format!("s{}", l.last().map_or(0, |e| e.seq)));
                }
                Ok(v)
            }
            ("GET", ["threads"]) => Ok(json!({"chunk": []})),
            ("GET", ["timestamp_to_event"]) => {
                let (s, rid) = look()?;
                let t: i64 = a.q("ts").and_then(|t| t.parse().ok()).unwrap_or(0);
                let sql = if a.q("dir") == Some("b") {
                    "SELECT id, ts FROM event WHERE rid=? AND ts<=? ORDER BY ts DESC LIMIT 1"
                } else {
                    "SELECT id, ts FROM event WHERE rid=? AND ts>=? ORDER BY ts LIMIT 1"
                };
                s.db.query_row(sql, params![rid, t], |r| Ok(json!({"event_id": r.get::<_, String>(0)?, "origin_server_ts": r.get::<_, i64>(1)?})))
                    .optional()?
                    .ok_or(Error(404, "M_NOT_FOUND", "nothing then".into()))
            }
            ("PUT", ["typing", user]) => {
                if *user != me {
                    return forbidden("not you");
                }
                let mut s = self.st.lock().unwrap();
                let rid = s.rid(room)?;
                s.must_be_in(rid, me)?;
                let on = a.body["typing"] == true;
                let mut t = self.typing.lock().unwrap();
                let now = Instant::now();
                let r = t.entry(rid).or_default();
                let was = r.1.len();
                r.1.retain(|_, until| *until > now);
                let there = r.1.contains_key(me);
                if on {
                    let ms = a.body["timeout"].as_u64().unwrap_or(30_000).min(120_000);
                    r.1.insert(me.into(), now + Duration::from_millis(ms));
                } else {
                    r.1.remove(me);
                }
                if there != on || was != r.1.len() {
                    r.0 = s.passing()?;
                    let n = r.0;
                    drop((t, s));
                    self.tell(n);
                }
                Ok(json!({}))
            }
            ("POST", ["receipt", kind, event]) => {
                self.write(|s| {
                    let rid = s.rid(room)?;
                    s.must_be_in(rid, me)?;
                    let th = a.word("thread_id");
                    s.read_to(rid, me, kind, th, event)
                })?;
                Ok(json!({}))
            }
            ("POST", ["read_markers"]) => {
                self.write(|s| {
                    let rid = s.rid(room)?;
                    s.must_be_in(rid, me)?;
                    for k in ["m.fully_read", "m.read", "m.read.private"] {
                        if let Some(e) = a.body[k].as_str() {
                            s.read_to(rid, me, k, "", e)?;
                        }
                    }
                    Ok(())
                })?;
                Ok(json!({}))
            }
            ("GET", ["aliases"]) => Ok(json!({"aliases": []})),
            _ => no(404, "M_UNRECOGNIZED", "not known here"),
        }
    }

    // ---- keys

    fn keys(&self, m: &str, who: &Asks, rest: &[&str], a: &Ask) -> Result<Value> {
        let me = who.user.as_str();
        let dev = who.device.as_str();
        match (m, rest) {
            ("POST", ["keys", "upload"]) => self.write(|s| {
                if a.body["device_keys"].is_object() {
                    s.db.execute(
                        "UPDATE device SET keys=? WHERE user=? AND id=?",
                        params![a.body["device_keys"].to_string(), me, dev],
                    )?;
                    s.keys_changed(me)?;
                }
                for (id, k) in a.body["one_time_keys"].as_object().into_iter().flatten() {
                    s.db.execute(
                        "INSERT OR IGNORE INTO once VALUES (?,?,?,?)",
                        params![me, dev, id, k.to_string()],
                    )?;
                }
                if a.body["fallback_keys"].is_object() {
                    s.db.execute(
                        "UPDATE device SET fallback=? WHERE user=? AND id=?",
                        params![a.body["fallback_keys"].to_string(), me, dev],
                    )?;
                }
                Ok(json!({"one_time_key_counts": {"signed_curve25519": s.keys_left(me, dev)?}}))
            }),
            ("POST", ["keys", "query"]) => {
                let s = self.st.lock().unwrap();
                let mut out = json!({"device_keys": {}, "master_keys": {}, "self_signing_keys": {}, "user_signing_keys": {}, "failures": {}});
                for (u, l) in a.body["device_keys"].as_object().into_iter().flatten() {
                    out["device_keys"][u] = json!({});
                    let mut q = s.db.prepare(
                        "SELECT id, name, keys FROM device WHERE user=? AND keys IS NOT NULL",
                    )?;
                    let mut rows = q.query([u])?;
                    while let Some(r) = rows.next()? {
                        let id: String = r.get(0)?;
                        if l.as_array()
                            .is_some_and(|l| !l.is_empty() && !l.iter().any(|x| *x == id))
                        {
                            continue;
                        }
                        let mut k: Value =
                            serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default();
                        k["unsigned"] =
                            json!({"device_display_name": r.get::<_, Option<String>>(1)?});
                        out["device_keys"][u][id] = k;
                    }
                    for (to, kind) in [
                        ("master_keys", "master"),
                        ("self_signing_keys", "self_signing"),
                        ("user_signing_keys", "user_signing"),
                    ] {
                        if kind == "user_signing" && u != me {
                            continue;
                        }
                        if let Some(k) = s.cross_key(u, kind)? {
                            out[to][u] = k;
                        }
                    }
                }
                Ok(out)
            }
            ("POST", ["keys", "claim"]) => self.write(|s| {
                let mut out = json!({});
                for (u, l) in a.body["one_time_keys"].as_object().into_iter().flatten() {
                    for d in l.as_object().into_iter().flat_map(|l| l.keys()) {
                        let k: Option<(String, String)> =
                            s.db.query_row(
                                "SELECT id, json FROM once WHERE user=? AND device=? LIMIT 1",
                                [u, d],
                                |r| Ok((r.get(0)?, r.get(1)?)),
                            )
                            .optional()?;
                        if let Some((id, k)) = k {
                            s.db.execute(
                                "DELETE FROM once WHERE user=? AND device=? AND id=?",
                                [u, d, &id],
                            )?;
                            out[u][d][id] = serde_json::from_str(&k).unwrap_or_default();
                        } else if let Some(f) =
                            s.db.query_row(
                                "SELECT fallback FROM device WHERE user=? AND id=?",
                                [u, d],
                                |r| r.get::<_, Option<String>>(0),
                            )
                            .optional()?
                            .flatten()
                        {
                            out[u][d] = serde_json::from_str(&f).unwrap_or_default();
                        }
                    }
                }
                Ok(json!({"one_time_keys": out, "failures": {}}))
            }),
            ("GET", ["keys", "changes"]) => Ok(json!({"changed": [], "left": []})),
            ("POST", ["keys", "device_signing", "upload"]) => {
                let there = self.st.lock().unwrap().cross_key(me, "master")?;
                if there.is_some_and(|k| k["keys"] != a.body["master_key"]["keys"]) {
                    self.sure(who, a)?;
                }
                self.write(|s| {
                    for k in ["master", "self_signing", "user_signing"] {
                        let v = &a.body[format!("{k}_key")];
                        if v.is_object() {
                            s.db.execute("INSERT INTO cross_key VALUES (?,?,?) ON CONFLICT DO UPDATE SET json=excluded.json", params![me, k, v.to_string()])?;
                        }
                    }
                    s.keys_changed(me)?;
                    Ok(json!({}))
                })
            }
            ("POST", ["keys", "signatures", "upload"]) => self.write(|s| {
                // new signatures go beside those that a key has
                for (u, l) in a.body.as_object().into_iter().flatten() {
                    for (id, k) in l.as_object().into_iter().flatten() {
                        let add = |old: &mut Value| {
                            for (who, l) in k["signatures"].as_object().into_iter().flatten() {
                                for (key, sig) in l.as_object().into_iter().flatten() {
                                    old["signatures"][who][key] = sig.clone();
                                }
                            }
                        };
                        let dk: Option<String> =
                            s.db.query_row(
                                "SELECT keys FROM device WHERE user=? AND id=?",
                                [u, id],
                                |r| r.get(0),
                            )
                            .optional()?
                            .flatten();
                        if let Some(d) = dk {
                            let mut v = serde_json::from_str(&d).unwrap_or_default();
                            add(&mut v);
                            s.db.execute(
                                "UPDATE device SET keys=? WHERE user=? AND id=?",
                                params![v.to_string(), u, id],
                            )?;
                        } else if let Some(mut v) = s.cross_key(u, "master")? {
                            if v["keys"]
                                .as_object()
                                .is_some_and(|o| o.values().any(|x| x == id))
                            {
                                add(&mut v);
                                s.db.execute(
                                    "UPDATE cross_key SET json=? WHERE user=? AND kind='master'",
                                    params![v.to_string(), u],
                                )?;
                            }
                        }
                    }
                    s.keys_changed(u)?;
                }
                Ok(json!({"failures": {}}))
            }),
            ("PUT", ["sendToDevice", kind, _]) => self.write(|s| {
                for (u, l) in a.body["messages"].as_object().into_iter().flatten() {
                    for (d, c) in l.as_object().into_iter().flatten() {
                        let to: Vec<String> = if d == "*" {
                            s.devices(u)?.into_iter().map(|d| d.0).collect()
                        } else {
                            vec![d.clone()]
                        };
                        for d in to {
                            let n = s.next();
                            let j = json!({"type": kind, "sender": me, "content": c});
                            s.db.execute(
                                "INSERT INTO note VALUES (?,?,?,?)",
                                params![n, u, d, j.to_string()],
                            )?;
                        }
                    }
                }
                Ok(json!({}))
            }),
            (_, ["room_keys", more @ ..]) => self.write(|s| s.backups(m, me, more, a)),
            _ => no(404, "M_UNRECOGNIZED", "not known here"),
        }
    }
}

fn with_room(mut v: Value, room: &str) -> Value {
    v["room_id"] = json!(room);
    v
}

fn usual_rules(me: &str) -> Value {
    let on = json!(["notify", {"set_tweak": "sound", "value": "default"}, {"set_tweak": "highlight", "value": true}]);
    let quiet = json!(["notify"]);
    let sound = json!(["notify", {"set_tweak": "sound", "value": "default"}]);
    let is = |k: &str, v: &str| json!({"kind": "event_match", "key": k, "pattern": v});
    let rule = |id: &str, on: bool, c: Vec<Value>, a: &Value| json!({"rule_id": id, "default": true, "enabled": on, "conditions": c, "actions": a});
    let none = json!([]);
    json!({"global": {
        "override": [
            rule(".m.rule.master", false, vec![], &none),
            rule(".m.rule.suppress_notices", true, vec![is("content.msgtype", "m.notice")], &none),
            rule(".m.rule.invite_for_me", true, vec![is("type", "m.room.member"), is("content.membership", "invite"), is("state_key", me)], &sound),
            rule(".m.rule.member_event", true, vec![is("type", "m.room.member")], &none),
            rule(".m.rule.is_user_mention", true, vec![json!({"kind": "event_property_contains", "key": "content.m\\.mentions.user_ids", "value": me})], &on),
            rule(".m.rule.is_room_mention", true, vec![json!({"kind": "event_property_is", "key": "content.m\\.mentions.room", "value": true}), json!({"kind": "sender_notification_permission", "key": "room"})], &on),
            rule(".m.rule.tombstone", true, vec![is("type", "m.room.tombstone"), is("state_key", "")], &on),
            rule(".m.rule.reaction", true, vec![is("type", "m.reaction")], &none),
            rule(".m.rule.room.server_acl", true, vec![is("type", "m.room.server_acl"), is("state_key", "")], &none),
            rule(".m.rule.suppress_edits", true, vec![json!({"kind": "event_property_is", "key": "content.m\\.relates_to.rel_type", "value": "m.replace"})], &none),
        ],
        "content": [], "room": [], "sender": [],
        "underride": [
            rule(".m.rule.call", true, vec![is("type", "m.call.invite")], &sound),
            rule(".m.rule.room_one_to_one", true, vec![json!({"kind": "room_member_count", "is": "2"}), is("type", "m.room.message")], &sound),
            rule(".m.rule.message", true, vec![is("type", "m.room.message")], &quiet),
        ],
    }})
}

fn search(st: &Mutex<Store>, me: &str, a: &Ask) -> Result<Value> {
    let c = &a.body["search_categories"]["room_events"];
    let words: Vec<String> = c["search_term"]
        .as_str()
        .unwrap_or("")
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .collect();
    let part = Part::of(&c["filter"]);
    let most = part.limit.unwrap_or(10).min(100);
    let (before, after) = (
        c["event_context"]["before_limit"].as_u64(),
        c["event_context"]["after_limit"].as_u64(),
    );
    let from = a
        .q("next_batch")
        .and_then(|n| n.strip_prefix('s')?.parse().ok())
        .unwrap_or(i64::MAX);
    // Piece by piece, and the store is free between them: a search through years of messages does not hold up the others.
    const PIECE: i64 = 20_000;
    let (rooms, mut at) = {
        let s = st.lock().unwrap();
        let mut rooms = std::collections::HashMap::new();
        for r in s.rooms_of(me, "join")? {
            let id = s.room_id(r)?;
            if part.takes_room(&id) {
                rooms.insert(r, id);
            }
        }
        (rooms, from.min(s.seq + 1))
    };
    let mut found = vec![];
    let mut next = None;
    while !words.is_empty() && at > 0 && next.is_none() {
        let to = (at - PIECE).max(0);
        next = st
            .lock()
            .unwrap()
            .with_words(&words, &rooms, (to, at), most, &mut found)?;
        at = to;
        // (a lock goes to whoever asks first, which would be this loop each time)
        std::thread::sleep(Duration::from_millis(1));
    }
    let this = st.lock().unwrap();
    let all = Part::default();
    let mut l = vec![];
    for e in &found {
        let room = &rooms[&e.rid];
        let mut v = json!({"rank": 1, "result": with_room(e.json(None), room)});
        if c["event_context"].is_object() {
            let (b, start, _) = this.page(
                e.rid,
                e.seq - 1,
                0,
                before.unwrap_or(5).min(20) as usize,
                &all,
                true,
            )?;
            let (f, end, _) = this.page(
                e.rid,
                e.seq,
                this.seq,
                after.unwrap_or(5).min(20) as usize,
                &all,
                false,
            )?;
            let mut names = json!({});
            for x in b.iter().chain(&f).chain([e]) {
                if let Some(m) = this.state(e.rid, "m.room.member", &x.sender)? {
                    let c = m.content();
                    names[&x.sender] =
                        json!({"displayname": c["displayname"], "avatar_url": c["avatar_url"]});
                }
            }
            let j = |l: &[Event]| {
                l.iter()
                    .map(|e| with_room(e.json(None), room))
                    .collect::<Vec<_>>()
            };
            v["context"] = json!({"start": format!("s{start}"), "end": format!("s{end}"), "events_before": j(&b), "events_after": j(&f), "profile_info": names});
        }
        l.push(v);
    }
    let mut out = json!({"count": l.len(), "results": l, "highlights": words, "state": {}});
    if let Some(n) = next {
        out["next_batch"] = json!(n);
    }
    Ok(json!({"search_categories": {"room_events": out}}))
}

impl Store {
    /// false: there already
    pub fn new_user(&mut self, user: &str, password: Option<&str>, own: bool) -> Result<bool> {
        let n = self
            .db
            .prepare_cached("INSERT OR IGNORE INTO user (id, password, own) VALUES (?,?,?)")?
            .execute(params![user, password, own])?;
        if n == 1 && own {
            let name = user[1..].split(':').next().unwrap_or("");
            self.db.execute(
                "UPDATE user SET profile=? WHERE id=?",
                params![json!({"displayname": name}).to_string(), user],
            )?;
            self.set_data(user, 0, "m.push_rules", &usual_rules(user))?;
        }
        Ok(n == 1)
    }

    fn filter(&self, id: &str) -> Result<Value> {
        let j: Option<String> = self
            .db
            .query_row("SELECT json FROM filter WHERE id=?", [id], |r| r.get(0))
            .optional()?;
        j.and_then(|j| serde_json::from_str(&j).ok()).ok_or(Error(
            404,
            "M_NOT_FOUND",
            "no such filter".into(),
        ))
    }

    fn devices(&self, user: &str) -> Result<Vec<(String, Option<String>)>> {
        let mut q = self
            .db
            .prepare("SELECT id, name FROM device WHERE user=?")?;
        let l = q
            .query_map([user], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(l)
    }

    pub fn keys_left(&self, user: &str, device: &str) -> Result<i64> {
        Ok(self
            .db
            .prepare_cached("SELECT count(*) FROM once WHERE user=? AND device=?")?
            .query_row([user, device], |r| r.get(0))?)
    }

    fn cross_key(&self, user: &str, kind: &str) -> Result<Option<Value>> {
        let j: Option<String> = self
            .db
            .query_row(
                "SELECT json FROM cross_key WHERE user=? AND kind=?",
                [user, kind],
                |r| r.get(0),
            )
            .optional()?;
        Ok(j.and_then(|j| serde_json::from_str(&j).ok()))
    }

    fn read_to(&mut self, rid: i64, me: &str, kind: &str, thread: &str, event: &str) -> Result<()> {
        match kind {
            "m.fully_read" => self.set_data(me, rid, kind, &json!({"event_id": event})),
            "m.read" | "m.read.private" => {
                self.set_receipt(rid, me, kind, thread, event, crate::email::now_ms())
            }
            _ => no(400, "M_INVALID_PARAM", "no such receipt"),
        }
    }

    /// people one shares a chat with
    fn find_people(&self, me: &str, word: &str) -> Result<Value> {
        let w = word.to_lowercase();
        let mut q = self.db.prepare(
            "SELECT id, profile FROM user WHERE id IN (SELECT b.user FROM member a JOIN member b ON b.rid=a.rid WHERE a.user=? AND a.is_='join' AND b.is_='join') OR own=1 OR id LIKE '%bot:%' OR id LIKE '@asisten:%'",
        )?;
        let mut l = vec![];
        let mut rows = q.query([me])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let p: Value = serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or_default();
            let n = p["displayname"].as_str().unwrap_or("");
            if id.contains(&w) || n.to_lowercase().contains(&w) {
                l.push(json!({"user_id": id, "display_name": n, "avatar_url": p["avatar_url"]}));
                if l.len() == 50 {
                    break;
                }
            }
        }
        Ok(json!({"results": l, "limited": false}))
    }

    fn create(&mut self, me: &str, b: &Value) -> Result<Value> {
        let id = format!("!{}:{}", random(18), self.server);
        let rid = self.new_room(&id)?;
        let empty = vec![];
        let invite: Vec<&str> = b["invite"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(|u| u.as_str())
            .collect();
        let public = b["visibility"] == "public";
        let preset = b["preset"].as_str().unwrap_or(if public {
            "public_chat"
        } else {
            "private_chat"
        });
        let mut c = b["creation_content"].clone();
        if !c.is_object() {
            c = json!({});
        }
        c["room_version"] = json!("11");
        c["creator"] = json!(me);
        let mut power = json!({"users": {me: 100}, "users_default": 0, "events_default": 0, "state_default": 50, "ban": 50, "kick": 50, "redact": 50, "invite": 0,
            "events": {"m.room.power_levels": 100, "m.room.history_visibility": 100, "m.room.encryption": 100, "m.room.tombstone": 100, "m.room.server_acl": 100}});
        if preset == "trusted_private_chat" {
            for u in &invite {
                power["users"][*u] = json!(100);
            }
        }
        for (k, v) in b["power_level_content_override"]
            .as_object()
            .into_iter()
            .flatten()
        {
            power[k] = v.clone();
        }
        let given: Vec<(&str, &str, &Value)> = b["initial_state"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(|e| {
                Some((
                    e["type"].as_str()?,
                    e["state_key"].as_str().unwrap_or(""),
                    &e["content"],
                ))
            })
            .collect();
        let mut l: Vec<(&str, &str, Value)> = vec![
            ("m.room.create", "", c),
            ("m.room.member", me, self.member_content(me, "join")?),
            ("m.room.power_levels", "", power),
            (
                "m.room.join_rules",
                "",
                json!({"join_rule": if preset == "public_chat" { "public" } else { "invite" }}),
            ),
            (
                "m.room.history_visibility",
                "",
                json!({"history_visibility": "shared"}),
            ),
            (
                "m.room.guest_access",
                "",
                json!({"guest_access": if preset == "public_chat" { "forbidden" } else { "can_join" }}),
            ),
        ];
        for (t, k, c) in given {
            if matches!(t, "m.room.create" | "m.room.member") {
                continue;
            }
            match l.iter_mut().find(|x| x.0 == t && x.1 == k) {
                Some(x) => x.2 = c.clone(),
                None => l.push((t, k, c.clone())),
            }
        }
        if let Some(n) = b["name"].as_str().filter(|n| !n.is_empty()) {
            l.push(("m.room.name", "", json!({"name": n})));
        }
        if let Some(t) = b["topic"].as_str().filter(|n| !n.is_empty()) {
            l.push(("m.room.topic", "", json!({"topic": t})));
        }
        for (kind, key, content) in l {
            self.add(New {
                rid,
                sender: me,
                kind,
                key: Some(key),
                content,
                ts: None,
                txn: None,
            })?;
        }
        for u in invite {
            if u == me || !self.user_there(u)? {
                continue;
            }
            let mut c = self.member_content(u, "invite")?;
            if b["is_direct"] == true {
                c["is_direct"] = json!(true);
            }
            self.add(New {
                rid,
                sender: me,
                kind: "m.room.member",
                key: Some(u),
                content: c,
                ts: None,
                txn: None,
            })?;
        }
        Ok(json!({"room_id": id}))
    }

    /// a bridge's own users come into the rooms of that bridge by themselves
    fn lets_in(&self, rid: i64, me: &str, h: Option<&Helper>) -> Result<bool> {
        match h {
            Some(h) if h.owns(me) => self.has_one_of(h, rid, &mut Default::default()),
            _ => Ok(false),
        }
    }

    fn join(&mut self, rid: i64, me: &str, h: Option<&Helper>, body: &Value) -> Result<()> {
        let is = self.membership(rid, me)?;
        if is == "join" {
            return Ok(());
        }
        let open = self
            .state(rid, "m.room.join_rules", "")?
            .is_some_and(|e| e.content()["join_rule"] == "public");
        if is == "ban" || !(is == "invite" || open || self.lets_in(rid, me, h)?) {
            return forbidden("nobody asked you into this room");
        }
        let mut c = self.member_content(me, "join")?;
        if let Some(e) = self.state(rid, "m.room.member", me)? {
            if e.content()["is_direct"] == true {
                c["is_direct"] = json!(true);
            }
        }
        for (k, v) in body.as_object().into_iter().flatten() {
            if k != "membership" && k != "third_party_signed" {
                c[k] = v.clone();
            }
        }
        self.add(New {
            rid,
            sender: me,
            kind: "m.room.member",
            key: Some(me),
            content: c,
            ts: None,
            txn: None,
        })?;
        Ok(())
    }

    /// whatever someone puts into a room: may they?
    #[allow(clippy::too_many_arguments)]
    fn send(
        &mut self,
        rid: i64,
        who: &Asks,
        kind: &str,
        key: Option<&str>,
        content: Value,
        ts: Option<i64>,
        txn: Option<String>,
    ) -> Result<String> {
        let me = who.user.as_str();
        if !content.is_object() {
            return no(400, "M_BAD_JSON", "not an object");
        }
        if let Some(e) = txn
            .as_deref()
            .map(|t| self.done_before(t))
            .transpose()?
            .flatten()
        {
            return Ok(e);
        }
        if kind == "m.room.member"
            && key == Some(me)
            && content["membership"] == "join"
            && !self.joined(rid, me)?
        {
            self.join(rid, me, who.helper.as_deref(), &content)?;
            return Ok(self.state(rid, kind, me)?.map(|e| e.id).unwrap_or_default());
        }
        if !self.joined(rid, me)? {
            let leaves = kind == "m.room.member"
                && key == Some(me)
                && content["membership"] == "leave"
                && self.membership(rid, me)? == "invite";
            if self.lets_in(rid, me, who.helper.as_deref())? {
                self.join(rid, me, who.helper.as_deref(), &json!({}))?;
            } else if !leaves {
                return forbidden("you are not in this room");
            }
        }
        let p = self.power(rid)?;
        let mine = p.of(me);
        match (kind, key) {
            ("m.room.member", Some(u)) => self.may_move(rid, me, u, &p, &content)?,
            ("m.room.create", _) => return forbidden("a room is made once"),
            ("m.room.redaction", _) => {
                let id = content["redacts"].as_str().unwrap_or("").to_string();
                let Some(t) = self.event(&id)?.filter(|t| t.rid == rid) else {
                    return no(404, "M_NOT_FOUND", "no such event");
                };
                if t.sender != me && mine < p.takes("redact") {
                    return forbidden("not yours to take back");
                }
                let e = self.add(New {
                    rid,
                    sender: me,
                    kind,
                    key: None,
                    content,
                    ts,
                    txn,
                })?;
                if t.redacted.is_none() {
                    self.redact(&t, &e)?;
                }
                return Ok(e);
            }
            _ if mine < p.to_send(kind, key.is_some()) => {
                return forbidden("you may not do this in this room")
            }
            // a setting named after a user is that user's
            (_, Some(k)) if k.starts_with('@') && k != me && mine < 100 => {
                return forbidden("not yours to set")
            }
            _ => {}
        }
        if let Some(k) = key {
            if let Some(e) = self.state(rid, kind, k)? {
                if e.sender == me && e.content() == content {
                    return Ok(e.id);
                }
            }
        }
        self.add(New {
            rid,
            sender: me,
            kind,
            key,
            content,
            ts,
            txn,
        })
    }

    fn may_move(&self, rid: i64, me: &str, u: &str, p: &Power, c: &Value) -> Result<()> {
        let is = self.membership(rid, u)?;
        let (mine, theirs) = (p.of(me), p.of(u));
        let ok = match c["membership"].as_str().unwrap_or("") {
            "join" => u == me,
            "invite" => is != "join" && is != "ban" && mine >= p.takes("invite"),
            "leave" if u == me => is != "ban",
            "leave" if is == "ban" => mine >= p.takes("ban"),
            "leave" => mine >= p.takes("kick") && mine > theirs,
            "ban" => mine >= p.takes("ban") && mine > theirs,
            _ => false,
        };
        if ok {
            return Ok(());
        }
        forbidden("you may not do this in this room")
    }

    /// The last one of the people here who forgets a room takes it away
    fn forget(&mut self, rid: i64, me: &str) -> Result<()> {
        self.db.execute(
            "UPDATE member SET forgotten=1 WHERE rid=? AND user=?",
            params![rid, me],
        )?;
        let left: i64 = self.db.query_row(
            "SELECT count(*) FROM member m JOIN user u ON u.id=m.user WHERE m.rid=? AND u.own=1 AND (m.is_ IN ('join','invite') OR m.forgotten=0)",
            [rid],
            |r| r.get(0),
        )?;
        if left == 0 {
            for t in ["event", "state", "member", "receipt", "data"] {
                self.db
                    .execute(&format!("DELETE FROM {t} WHERE rid=?"), [rid])?;
            }
            self.db.execute("DELETE FROM room WHERE rid=?", [rid])?;
        }
        Ok(())
    }

    /// Every word of what is looked for, in the messages of one's own rooms. Without a list of all words beside the
    /// messages: that would be written at each message, and looked at by the assistant only
    /// The messages with all these words before `from`, down to `to`, until there are `most`. Then: where to go on.
    #[allow(clippy::too_many_arguments)]
    fn with_words(
        &self,
        words: &[String],
        rooms: &std::collections::HashMap<i64, String>,
        (to, from): (i64, i64),
        most: usize,
        found: &mut Vec<Event>,
    ) -> Result<Option<String>> {
        let mut q = self.db.prepare_cached(&format!(
                "SELECT {EVENT} FROM event e WHERE e.type='m.room.message' AND e.seq<? AND e.seq>=? ORDER BY e.seq DESC"
            ))?;
        let mut rows = q.query([from, to])?;
        while let Some(r) = rows.next()? {
            if !rooms.contains_key(&r.get(1)?) {
                continue;
            }
            let raw = r.get_ref(7)?.as_str().unwrap_or("");
            // (quick look first: most messages are passed over without being taken apart)
            if raw.is_ascii()
                && !words
                    .iter()
                    .all(|w| !w.is_ascii() || has(raw.as_bytes(), w.as_bytes()))
            {
                continue;
            }
            let e = Event::of(r)?;
            let body = e.content()["body"].as_str().unwrap_or("").to_lowercase();
            if words.iter().all(|w| body.contains(w)) {
                if found.len() == most {
                    return Ok(Some(format!("s{}", e.seq + 1)));
                }
                found.push(e);
            }
        }
        Ok(None)
    }

    /// the chat page's copy of its message keys
    fn backups(&mut self, m: &str, me: &str, more: &[&str], a: &Ask) -> Result<Value> {
        let gone = || Error(404, "M_NOT_FOUND", "no such backup".into());
        let get = |s: &Store, v: Option<&str>| -> Result<(i64, Value, i64)> {
            let sql = "SELECT version, json, etag FROM backup WHERE user=?1 AND gone=0 AND (?2 IS NULL OR version=?2) ORDER BY version DESC LIMIT 1";
            s.db.query_row(
                sql,
                params![me, v.map(|v| v.parse::<i64>().unwrap_or(-1))],
                |r| {
                    Ok((
                        r.get(0)?,
                        serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or_default(),
                        r.get(2)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(gone)
        };
        let count = |s: &Store, v: i64| -> Result<i64> {
            Ok(s.db.query_row(
                "SELECT count(*) FROM backup_key WHERE user=? AND version=?",
                params![me, v],
                |r| r.get(0),
            )?)
        };
        match (m, more) {
            ("GET", ["version", rest @ ..]) => {
                let (n, mut v, etag) = get(self, rest.first().copied())?;
                v["version"] = json!(n.to_string());
                v["etag"] = json!(etag.to_string());
                v["count"] = json!(count(self, n)?);
                Ok(v)
            }
            ("POST", ["version"]) => {
                let n: i64 = self.db.query_row(
                    "SELECT coalesce(max(version),0)+1 FROM backup WHERE user=?",
                    [me],
                    |r| r.get(0),
                )?;
                self.db.execute(
                    "INSERT INTO backup (user,version,json) VALUES (?,?,?)",
                    params![me, n, a.body.to_string()],
                )?;
                Ok(json!({"version": n.to_string()}))
            }
            ("PUT", ["version", v]) => {
                let (n, ..) = get(self, Some(v))?;
                self.db.execute(
                    "UPDATE backup SET json=? WHERE user=? AND version=?",
                    params![a.body.to_string(), me, n],
                )?;
                Ok(json!({}))
            }
            ("DELETE", ["version", v]) => {
                self.db.execute(
                    "UPDATE backup SET gone=1 WHERE user=? AND version=?",
                    params![me, v.parse::<i64>().unwrap_or(-1)],
                )?;
                self.db.execute(
                    "DELETE FROM backup_key WHERE user=? AND version=?",
                    params![me, v.parse::<i64>().unwrap_or(-1)],
                )?;
                Ok(json!({}))
            }
            (_, ["keys", at @ ..]) => {
                let (n, ..) = get(self, a.q("version"))?;
                let (room, session) = (at.first().copied(), at.get(1).copied());
                let put = |s: &Store, r: &str, id: &str, k: &Value| -> Result<()> {
                    s.db.prepare_cached("INSERT INTO backup_key VALUES (?,?,?,?,?) ON CONFLICT DO UPDATE SET json=excluded.json")?
                        .execute(params![me, n, r, id, k.to_string()])?;
                    Ok(())
                };
                match (m, room, session) {
                    ("PUT", Some(r), Some(id)) => put(self, r, id, &a.body)?,
                    ("PUT", Some(r), None) => {
                        for (id, k) in a.body["sessions"].as_object().into_iter().flatten() {
                            put(self, r, id, k)?;
                        }
                    }
                    ("PUT", None, _) => {
                        for (r, l) in a.body["rooms"].as_object().into_iter().flatten() {
                            for (id, k) in l["sessions"].as_object().into_iter().flatten() {
                                put(self, r, id, k)?;
                            }
                        }
                    }
                    ("DELETE", ..) => {
                        self.db.execute(
                            "DELETE FROM backup_key WHERE user=?1 AND version=?2 AND (?3 IS NULL OR room=?3) AND (?4 IS NULL OR session=?4)",
                            params![me, n, room, session],
                        )?;
                    }
                    ("GET", ..) => {
                        let mut q = self.db.prepare(
                            "SELECT room, session, json FROM backup_key WHERE user=?1 AND version=?2 AND (?3 IS NULL OR room=?3) AND (?4 IS NULL OR session=?4)",
                        )?;
                        let mut out = json!({});
                        let mut rows = q.query(params![me, n, room, session])?;
                        while let Some(r) = rows.next()? {
                            let (rm, id): (String, String) = (r.get(0)?, r.get(1)?);
                            out[rm]["sessions"][id] =
                                serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default();
                        }
                        return match (room, session) {
                            (Some(r), Some(id)) => match out[r]["sessions"][id].take() {
                                Value::Null => Err(gone()),
                                k => Ok(k),
                            },
                            (Some(r), None) => Ok(match out[r].take() {
                                Value::Null => json!({"sessions": {}}),
                                l => l,
                            }),
                            _ => Ok(json!({"rooms": out})),
                        };
                    }
                    _ => return no(404, "M_UNRECOGNIZED", "not known here"),
                }
                self.db.execute(
                    "UPDATE backup SET etag=etag+1 WHERE user=? AND version=?",
                    params![me, n],
                )?;
                let etag: i64 = self.db.query_row(
                    "SELECT etag FROM backup WHERE user=? AND version=?",
                    params![me, n],
                    |r| r.get(0),
                )?;
                Ok(json!({"etag": etag.to_string(), "count": count(self, n)?}))
            }
            _ => no(404, "M_UNRECOGNIZED", "not known here"),
        }
    }
}

/// is this word in there, whatever the size of its letters?
fn has(t: &[u8], w: &[u8]) -> bool {
    !w.is_empty() && t.windows(w.len()).any(|x| x.eq_ignore_ascii_case(w))
}
