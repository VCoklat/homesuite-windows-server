//! Hands the events on to the programs that speak for users of their own (bridges, email, the assistant), one parcel after
//! the other. Where it got to is written down: nothing is lost while one of them is off.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use http_body_util::BodyExt;
use hyper::{header, Request};
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use super::store::{Event, Result, Store, EVENT};
use super::{Chat, Helper};
use crate::web::{full, Body};

pub type Http = Client<HttpConnector, Body>;

pub fn http() -> Http {
    Client::builder(TokioExecutor::new()).build_http()
}

/// asks a helper something; its status
pub async fn ask(
    http: &Http,
    h: &Helper,
    method: &str,
    path: &str,
    body: &Value,
) -> std::result::Result<u16, String> {
    let r = Request::builder()
        .method(method)
        .uri(format!("{}{path}", h.url))
        .header(header::AUTHORIZATION, format!("Bearer {}", h.hs_token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(full(body.to_string()))
        .map_err(|e| e.to_string())?;
    let go = async {
        let r = http.request(r).await.map_err(|e| e.to_string())?;
        let s = r.status().as_u16();
        let _ = r.into_body().collect().await;
        Ok(s)
    };
    tokio::time::timeout(Duration::from_secs(120), go)
        .await
        .map_err(|_| "no answer".to_string())?
}

impl Store {
    /// does it have to do with this helper: one of its users is in the room, wrote it, or is asked in or put out by it?
    fn concerns(&self, h: &Helper, e: &Event, rooms: &mut HashMap<i64, bool>) -> Result<bool> {
        if h.owns(&e.sender)
            || e.kind == "m.room.member" && e.key.as_deref().is_some_and(|k| h.owns(k))
        {
            return Ok(true);
        }
        self.has_one_of(h, e.rid, rooms)
    }

    pub fn has_one_of(&self, h: &Helper, rid: i64, rooms: &mut HashMap<i64, bool>) -> Result<bool> {
        if let Some(y) = rooms.get(&rid) {
            return Ok(*y);
        }
        let y = self.joined(rid, &h.bot)? || self.members(rid, "join")?.iter().any(|m| h.owns(m));
        rooms.insert(rid, y);
        Ok(y)
    }

    fn parcel(&self, h: &Helper, from: i64) -> Result<(i64, Vec<Value>, Vec<Value>)> {
        let mut rooms = HashMap::new();
        let (mut events, mut small, mut end) = (vec![], vec![], self.seq);
        let mut q = self.db.prepare_cached(&format!(
            "SELECT {EVENT} FROM event e WHERE e.seq>? ORDER BY e.seq"
        ))?;
        let mut rows = q.query([from])?;
        while let Some(r) = rows.next()? {
            let e = Event::of(r)?;
            if events.len() == 50 {
                end = e.seq - 1;
                break;
            }
            if self.concerns(h, &e, &mut rooms)? {
                let mut v = e.json(None);
                v["room_id"] = json!(self.room_id(e.rid)?);
                events.push(v);
            }
        }
        if h.ephemeral {
            let mut q = self
                .db
                .prepare_cached("SELECT DISTINCT rid FROM receipt WHERE seq>? AND seq<=?")?;
            let l: Vec<i64> = q.query_map([from, end], |r| r.get(0))?.flatten().collect();
            for rid in l {
                if !self.has_one_of(h, rid, &mut rooms)? {
                    continue;
                }
                if let Some(mut c) = self.receipts(rid, from, end, "")? {
                    // its own users' reading is no news to it
                    for kinds in c.as_object_mut().into_iter().flat_map(|o| o.values_mut()) {
                        for who in kinds
                            .as_object_mut()
                            .into_iter()
                            .flat_map(|o| o.values_mut())
                        {
                            if let Some(o) = who.as_object_mut() {
                                o.retain(|u, _| !h.owns(u));
                            }
                        }
                    }
                    let any = c.as_object().is_some_and(|o| {
                        o.values()
                            .any(|k| k["m.read"].as_object().is_some_and(|w| !w.is_empty()))
                    });
                    if any {
                        small.push(json!({"type": "m.receipt", "room_id": self.room_id(rid)?, "content": c}));
                    }
                }
            }
        }
        Ok((end, events, small))
    }
}

pub async fn on(chat: Arc<Chat>, h: Arc<Helper>) {
    let http = http();
    let mut news = chat.news.subscribe();
    let at = {
        let s = chat.st.lock().unwrap();
        let at: Option<i64> =
            s.db.query_row("SELECT seq FROM handed WHERE id=?", [&h.id], |r| r.get(0))
                .optional()
                .unwrap_or(None);
        // one that is new here hears of what comes from now on
        at.unwrap_or(s.seq).min(s.seq)
    };
    let keep = |at: i64| {
        let s = chat.st.lock().unwrap();
        let _ = s.db.execute(
            "INSERT INTO handed VALUES (?,?) ON CONFLICT DO UPDATE SET seq=excluded.seq",
            rusqlite::params![h.id, at],
        );
    };
    let (mut at, mut kept, mut typed) = (at, at, at);
    keep(at);
    loop {
        let upto = *news.borrow_and_update();
        while at < chat.st.lock().unwrap().seq {
            let got = chat.st.lock().unwrap().parcel(&h, at);
            let Ok((end, events, mut small)) = got else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            if h.ephemeral && end >= upto {
                small.extend(chat.who_types(&h, typed));
                typed = end;
            }
            if events.is_empty() && small.is_empty() {
                at = end;
                // not every number that is none of its business is worth a write
                if at - kept > 500 {
                    keep(at);
                    kept = at;
                }
                continue;
            }
            let mut body = json!({"events": events});
            if !small.is_empty() {
                body["ephemeral"] = json!(small);
                body["de.sorunome.msc2409.ephemeral"] = json!(small);
            }
            let path = format!("/_matrix/app/v1/transactions/{}-{end}", at + 1);
            let mut pause = 1;
            loop {
                match ask(&http, &h, "PUT", &path, &body).await {
                    Ok(200..=299) => break,
                    r => {
                        if pause == 32 {
                            println!("{} takes no events: {r:?}", h.id);
                        }
                        tokio::time::sleep(Duration::from_secs(pause.min(30))).await;
                        pause *= 2;
                        pause = pause.min(1 << 20);
                    }
                }
            }
            at = end;
            kept = at;
            keep(at);
        }
        if news.changed().await.is_err() {
            return;
        }
    }
}

impl Chat {
    fn who_types(&self, h: &Helper, from: i64) -> Vec<Value> {
        let s = self.st.lock().unwrap();
        let mut rooms = HashMap::new();
        let t = self.typing.lock().unwrap();
        t.iter()
            .filter(|(_, t)| t.0 > from)
            .filter(|(rid, _)| s.has_one_of(h, **rid, &mut rooms).unwrap_or(false))
            .filter_map(|(rid, (_, who))| {
                let l: Vec<&String> = who.keys().filter(|u| !h.owns(u)).collect();
                Some(json!({"type": "m.typing", "room_id": s.room_id(*rid).ok()?, "content": {"user_ids": l}}))
            })
            .collect()
    }
}
