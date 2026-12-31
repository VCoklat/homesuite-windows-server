//! What is new for one person since a number: the answer that chat pages and the bridges wait for.
use std::collections::{HashMap, HashSet};

use rusqlite::params;
use serde_json::{json, Map, Value};

use super::store::{Event, Part, Result, Store, EVENT};

pub struct Filter {
    room: Part,
    timeline: Part,
    state: Part,
    ephemeral: Part,
    room_data: Part,
    data: Part,
}

impl Filter {
    pub fn of(v: &Value) -> Filter {
        let r = &v["room"];
        Filter {
            room: Part::of(r),
            timeline: Part::of(&r["timeline"]),
            state: Part::of(&r["state"]),
            ephemeral: Part::of(&r["ephemeral"]),
            room_data: Part::of(&r["account_data"]),
            data: Part::of(&v["account_data"]),
        }
    }
}

/// who asks
pub struct Who<'a> {
    pub user: &'a str,
    pub device: &'a str,
}

/// what happens in a room and is written down nowhere: who types. With the number at which that changed
pub type Typing = HashMap<i64, (i64, HashMap<String, std::time::Instant>)>;

impl Store {
    /// up to `most` that fit, from `at` on back to (not with) `until`, or forwards; where that ended; and whether there is more
    pub fn page(
        &self,
        rid: i64,
        at: i64,
        until: i64,
        most: usize,
        part: &Part,
        back: bool,
    ) -> Result<(Vec<Event>, i64, bool)> {
        let sql = if back {
            format!("SELECT {EVENT} FROM event e WHERE e.rid=? AND e.seq<=? AND e.seq>? ORDER BY e.seq DESC")
        } else {
            format!(
                "SELECT {EVENT} FROM event e WHERE e.rid=? AND e.seq>? AND e.seq<=? ORDER BY e.seq"
            )
        };
        let mut q = self.db.prepare_cached(&sql)?;
        let mut rows = q.query(params![rid, at, until])?;
        let (mut l, mut end) = (vec![], at);
        while let Some(r) = rows.next()? {
            // (the kind is looked at first: most of a filtered page is passed over)
            if !part.takes(r.get_ref(4)?.as_str().unwrap_or("")) {
                end = if back {
                    r.get::<_, i64>(0)? - 1
                } else {
                    r.get(0)?
                };
                continue;
            }
            if l.len() == most {
                return Ok((l, end, true));
            }
            let e = Event::of(r)?;
            end = if back { e.seq - 1 } else { e.seq };
            if part.takes_from(&e) {
                l.push(e);
            }
        }
        Ok((l, end, false))
    }

    /// None: nothing is new
    pub fn sync(
        &self,
        who: &Who,
        since: Option<i64>,
        f: &Filter,
        typing: &Typing,
    ) -> Result<Option<Value>> {
        let (from, to) = (since.unwrap_or(0), self.seq);
        let mut out = json!({"next_batch": format!("s{to}")});
        let mut any = since.is_none();
        // rooms
        if !f.room.nothing() {
            let mut fresh: HashSet<i64> = HashSet::new();
            if since.is_some() {
                for sql in [
                    "SELECT DISTINCT rid FROM event WHERE seq>?1",
                    "SELECT DISTINCT rid FROM receipt WHERE seq>?1",
                ] {
                    let mut q = self.db.prepare_cached(sql)?;
                    let l = q.query_map([from], |r| r.get::<_, i64>(0))?;
                    fresh.extend(l.flatten());
                }
                let mut q = self.db.prepare_cached(
                    "SELECT DISTINCT rid FROM data WHERE user=? AND seq>? AND rid>0",
                )?;
                fresh.extend(
                    q.query_map(params![who.user, from], |r| r.get::<_, i64>(0))?
                        .flatten(),
                );
                fresh.extend(typing.iter().filter(|(_, t)| t.0 > from).map(|(r, _)| *r));
            }
            let mut q = self
                .db
                .prepare_cached("SELECT rid, is_, seq, since FROM member WHERE user=?")?;
            let mine: Vec<(i64, String, i64, i64)> = q
                .query_map([who.user], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let (mut join, mut invite, mut leave) = (Map::new(), Map::new(), Map::new());
            for (rid, is, seq, began) in mine {
                match is.as_str() {
                    "join" => {
                        let whole = since.is_none() || began > from;
                        if !whole && !fresh.contains(&rid) {
                            continue;
                        }
                        let id = self.room_id(rid)?;
                        if !f.room.takes_room(&id) {
                            continue;
                        }
                        if let Some(v) = self.sync_room(
                            who,
                            rid,
                            if whole { 0 } else { from },
                            whole,
                            to,
                            f,
                            typing,
                        )? {
                            join.insert(id, v);
                        }
                    }
                    "invite" if seq > from => {
                        invite.insert(
                            self.room_id(rid)?,
                            json!({"invite_state": {"events": self.about(rid, who.user)?}}),
                        );
                    }
                    "leave" | "ban" if since.is_some() && seq > from => {
                        let (mut l, end, more) =
                            self.page(rid, seq, from, 20, &f.timeline, true)?;
                        l.reverse();
                        let l: Vec<Value> = l
                            .iter()
                            .map(|e| e.json(Some((who.user, who.device))))
                            .collect();
                        leave.insert(self.room_id(rid)?, json!({"state": {"events": []}, "timeline": {"events": l, "limited": more, "prev_batch": format!("s{end}")}}));
                    }
                    _ => {}
                }
            }
            let mut rooms = json!({});
            for (k, l) in [("join", join), ("invite", invite), ("leave", leave)] {
                if !l.is_empty() {
                    rooms[k] = Value::Object(l);
                    any = true;
                }
            }
            if rooms.as_object().is_some_and(|r| !r.is_empty()) {
                out["rooms"] = rooms;
            }
        }
        // the person's own settings
        if !f.data.nothing() {
            let l = self.data_after(who.user, 0, from, &f.data)?;
            if !l.is_empty() {
                out["account_data"] = json!({"events": l});
                any = true;
            }
        }
        // for this device only
        if !who.device.is_empty() {
            let mut q = self.db.prepare_cached(
                "SELECT json FROM note WHERE user=? AND device=? AND seq>? ORDER BY seq LIMIT 200",
            )?;
            let l: Vec<Value> = q
                .query_map(params![who.user, who.device, from], |r| {
                    r.get::<_, String>(0)
                })?
                .flatten()
                .filter_map(|j| serde_json::from_str(&j).ok())
                .collect();
            if !l.is_empty() {
                out["to_device"] = json!({"events": l});
                any = true;
            }
            let n: i64 = self
                .db
                .prepare_cached("SELECT count(*) FROM once WHERE user=? AND device=?")?
                .query_row([who.user, who.device], |r| r.get(0))?;
            out["device_one_time_keys_count"] = json!({"signed_curve25519": n});
            out["device_unused_fallback_key_types"] = json!(["signed_curve25519"]);
            if since.is_some() {
                let mut q = self
                    .db
                    .prepare_cached("SELECT id FROM user WHERE keys_seq>? AND own=1")?;
                let l: Vec<String> = q.query_map([from], |r| r.get(0))?.flatten().collect();
                if !l.is_empty() {
                    out["device_lists"] = json!({"changed": l, "left": []});
                    any = true;
                }
            }
        }
        Ok(any.then_some(out))
    }

    pub fn data_after(&self, user: &str, rid: i64, from: i64, part: &Part) -> Result<Vec<Value>> {
        let mut q = self.db.prepare_cached(
            "SELECT type, content FROM data WHERE user=? AND rid=? AND seq>? ORDER BY seq",
        )?;
        let mut l = vec![];
        let mut rows = q.query(params![user, rid, from])?;
        while let Some(r) = rows.next()? {
            let k: String = r.get(0)?;
            if part.takes(&k) {
                let c: Value = serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or(json!({}));
                l.push(json!({"type": k, "content": c}));
            }
        }
        Ok(l)
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_room(
        &self,
        who: &Who,
        rid: i64,
        from: i64,
        whole: bool,
        to: i64,
        f: &Filter,
        typing: &Typing,
    ) -> Result<Option<Value>> {
        let (mut l, end, more) = self.page(
            rid,
            to,
            from,
            f.timeline.limit.unwrap_or(20).min(1000),
            &f.timeline,
            true,
        )?;
        l.reverse();
        let told: HashSet<i64> = l.iter().map(|e| e.seq).collect();
        let mut state = vec![];
        if !f.state.nothing() {
            let mut lazy: HashSet<&str> = l.iter().map(|e| e.sender.as_str()).collect();
            lazy.insert(who.user);
            for e in self.states(rid, from)? {
                let key = e.key.as_deref().unwrap_or("");
                let late =
                    f.state.lazy && whole && e.kind == "m.room.member" && !lazy.contains(key);
                if !late && !told.contains(&e.seq) && f.state.takes(&e.kind) {
                    state.push(e);
                }
            }
            if f.state.lazy && !whole {
                // who wrote may not have been told of yet
                let known: HashSet<String> = state
                    .iter()
                    .chain(&l)
                    .filter(|e| e.kind == "m.room.member")
                    .filter_map(|e| e.key.clone())
                    .collect();
                for u in lazy.iter().filter(|u| !known.contains(**u)) {
                    if let Some(e) = self.state(rid, "m.room.member", u)? {
                        if f.state.takes(&e.kind) {
                            state.push(e);
                        }
                    }
                }
            }
        }
        let news = whole || !l.is_empty();
        if !news {
            state.retain(|e| e.seq > from);
        }
        let mut ephemeral = vec![];
        if !f.ephemeral.nothing() {
            if f.ephemeral.takes("m.receipt") {
                if let Some(c) = self.receipts(rid, from, to, who.user)? {
                    ephemeral.push(json!({"type": "m.receipt", "content": c}));
                }
            }
            if let Some((_, t)) = typing
                .get(&rid)
                .filter(|t| t.0 > from && f.ephemeral.takes("m.typing"))
            {
                let l: Vec<&String> = t.keys().collect();
                ephemeral.push(json!({"type": "m.typing", "content": {"user_ids": l}}));
            }
        }
        let data = if f.room_data.nothing() {
            vec![]
        } else {
            self.data_after(who.user, rid, from, &f.room_data)?
        };
        if !news && state.is_empty() && ephemeral.is_empty() && data.is_empty() {
            return Ok(None);
        }
        let mut v = json!({
            "timeline": {"events": l.iter().map(|e| e.json(Some((who.user, who.device)))).collect::<Vec<_>>(), "limited": more, "prev_batch": format!("s{end}")},
            "state": {"events": state.iter().map(|e| e.json(None)).collect::<Vec<_>>()},
            "ephemeral": {"events": ephemeral}, "account_data": {"events": data},
        });
        if whole || state.iter().chain(&l).any(|e| e.kind == "m.room.member") {
            v["summary"] = self.summary(rid, who.user)?;
        }
        Ok(Some(v))
    }

    fn summary(&self, rid: i64, user: &str) -> Result<Value> {
        let count = |is: &str| -> Result<i64> {
            Ok(self
                .db
                .prepare_cached("SELECT count(*) FROM member WHERE rid=? AND is_=?")?
                .query_row(params![rid, is], |r| r.get(0))?)
        };
        let some = |l: &str| -> Result<Vec<String>> {
            let mut q = self
                .db
                .prepare_cached(&format!("SELECT user FROM member WHERE rid=? AND is_ IN ({l}) AND user<>? ORDER BY since LIMIT 5"))?;
            let l = q
                .query_map(params![rid, user], |r| r.get(0))?
                .flatten()
                .collect();
            Ok(l)
        };
        let mut heroes = some("'join','invite'")?;
        if heroes.is_empty() {
            heroes = some("'leave','ban'")?;
        }
        Ok(
            json!({"m.heroes": heroes, "m.joined_member_count": count("join")?, "m.invited_member_count": count("invite")?}),
        )
    }

    /// what someone who is asked into a room gets to know of it
    pub fn about(&self, rid: i64, user: &str) -> Result<Vec<Value>> {
        let mut l = vec![];
        for k in [
            "m.room.create",
            "m.room.name",
            "m.room.avatar",
            "m.room.topic",
            "m.room.join_rules",
            "m.room.canonical_alias",
            "m.room.encryption",
        ] {
            l.extend(self.state(rid, k, "")?);
        }
        if let Some(me) = self.state(rid, "m.room.member", user)? {
            if me.sender != user {
                l.extend(self.state(rid, "m.room.member", &me.sender)?);
            }
            l.push(me);
        }
        Ok(l.iter()
            .map(|e| json!({"type": e.kind, "state_key": e.key, "sender": e.sender, "content": e.content(), "origin_server_ts": e.ts, "event_id": e.id}))
            .collect())
    }
}
