//! What the assistant's page (web/asisten) asks for and changes, and the chat server's side. The launcher lets only the
//! person who is signed in to the chat through to /_gomuks/asisten/ (sites.rs), and says so with a word that only it
//! and this process know.
use std::sync::Arc;

use http_body_util::{BodyExt, Limited};
use hyper::{header, Method, StatusCode};
use serde_json::{json, Value};

use super::dates::{self, At};
use super::lists::{Item, Kind, Online};
use super::llm;
use super::Asisten;
use crate::util::{date_of, random_token};
use crate::web::{json as answer_json, set, text, Ctx, Req, Resp};

/// the page, in a message (the chat page puts its own address there)
pub const HERE: &str = "https://homesuite.invalid/hs-asisten";
/// the word of the launcher
pub const DOOR: &str = "HS_ASISTEN_DOOR";

pub async fn answer(me: Arc<Asisten>, req: Req, _ctx: Ctx) -> Resp {
    let path = req.uri().path().to_string();
    if path == "/sehat" {
        return text(StatusCode::OK, "ok");
    }
    if path.starts_with("/_matrix/") {
        return matrix(me, req, &path).await;
    }
    let door = std::env::var(DOOR).unwrap_or_default();
    let given = req.headers().get("x-hs-door").and_then(|v| v.to_str().ok());
    let Some(what) = path.strip_prefix("/_gomuks/asisten/") else {
        return text(StatusCode::NOT_FOUND, "not found");
    };
    if door.is_empty() || given != Some(door.as_str()) {
        return text(StatusCode::FORBIDDEN, "only through HomeSuite");
    }
    let what = what.to_string();
    let mut r = if req.method() == Method::GET {
        match what.as_str() {
            "semua" => answer_json(me.all().to_string()),
            "model" => answer_json(me.model_state().to_string()),
            "browser" => {
                let (b, own) = (me.browser.clone(), me.with(|d| d.settings.browser.clone()));
                match tokio::task::spawn_blocking(move || {
                    let l: Vec<String> = super::browser::found(&own)
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect();
                    json!({"own": own, "found": l, "shown": b.shown()})
                })
                .await
                {
                    Ok(v) => answer_json(v.to_string()),
                    Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
                }
            }
            "laptop" => {
                let l = me.laptop.clone();
                let q = req.uri().query().unwrap_or("").to_string();
                match tokio::task::spawn_blocking(move || match q.as_str() {
                    "rinci" => l.closer(false),
                    "rinci-baru" => l.closer(true),
                    q => l.state(q == "baru"),
                })
                .await
                {
                    Ok(v) => answer_json(v.to_string()),
                    Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
                }
            }
            "kalender.ics" => {
                let id = req
                    .uri()
                    .query()
                    .and_then(|q| q.strip_prefix("id="))
                    .unwrap_or("")
                    .to_string();
                let mut r = text(StatusCode::OK, me.calendar_file(&id));
                set(&mut r, "content-type", "text/calendar; charset=utf-8");
                set(
                    &mut r,
                    "content-disposition",
                    "attachment; filename=\"jadwal.ics\"",
                );
                r
            }
            _ => text(StatusCode::NOT_FOUND, "not found"),
        }
    } else if req.method() == Method::POST {
        let Ok(b) = Limited::new(
            req.into_body(),
            if what == "skill" { 30 << 20 } else { 1 << 20 },
        )
        .collect()
        .await
        else {
            return text(StatusCode::BAD_REQUEST, "too much");
        };
        let v: Value = serde_json::from_slice(&b.to_bytes()).unwrap_or(Value::Null);
        match me.change_by_page(&what, v).await {
            Ok(v) => answer_json(v.to_string()),
            Err(e) => {
                let mut r = answer_json(json!({"salah": e}).to_string());
                *r.status_mut() = StatusCode::BAD_REQUEST;
                r
            }
        }
    } else {
        text(StatusCode::METHOD_NOT_ALLOWED, "")
    };
    set(&mut r, "x-content-type-options", "nosniff");
    r
}

/// so long may the person's own words to the model be, in letters
const PROMPT: usize = 4000;

/// events of the chat server
async fn matrix(me: Arc<Asisten>, req: Req, path: &str) -> Resp {
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if given != Some(me.hs_token.as_str()) {
        return text(StatusCode::FORBIDDEN, "{\"errcode\":\"M_FORBIDDEN\"}");
    }
    if path.starts_with("/_matrix/app/v1/transactions/") && req.method() == Method::PUT {
        let Ok(b) = Limited::new(req.into_body(), 64 << 20).collect().await else {
            return text(StatusCode::BAD_REQUEST, "{}");
        };
        if let Ok(v) = serde_json::from_slice(&b.to_bytes()) {
            me.events(&v);
        }
        return answer_json("{}");
    }
    if path == "/_matrix/app/v1/ping" {
        return answer_json("{}");
    }
    let mut r = answer_json("{\"errcode\":\"M_NOT_FOUND\"}");
    *r.status_mut() = StatusCode::NOT_FOUND;
    r
}

impl Asisten {
    fn all(&self) -> Value {
        let now = At::now();
        let bot = self.bot();
        let rooms: Vec<(String, &'static str, usize, i64)> = self
            .rooms
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, r)| {
                // the chats with bots (connecting WhatsApp, email) are no chats with people
                !r.talk
                    && !r.people.keys().any(|u| {
                        u.split(':').next().is_some_and(|l| l.ends_with("bot"))
                            && r.people.len() <= 2
                    })
                    && !r.people.contains_key(&bot)
            })
            .map(|(id, r)| (id.clone(), r.net, r.people.len(), r.last))
            .collect();
        let mut chats: Vec<Value> = rooms
            .into_iter()
            .map(|(id, net, n, last)| {
                let c = self.with(|d| d.chat(&id));
                json!({"id": id, "name": self.name_of(&id), "net": net, "group": n > 3 || net.is_empty() && n > 2, "last": last,
                       "read": c.read, "kind": c.kind, "client": c.client})
            })
            .collect();
        chats.sort_by_key(|c| std::cmp::Reverse(c["last"].as_i64().unwrap_or(0)));
        let since = crate::email::now_ms() - 30 * 86_400_000;
        self.with(|d| {
            let s = &d.settings;
            let items: Vec<&Item> = d
                .items
                .iter()
                .filter(|i| i.open() || i.changed > since)
                .collect();
            let work: Vec<_> = d.work.iter().rev().take(200).collect();
            json!({
                "owner": s.owner, "person": s.name, "today": date_of(now.day), "now": now.clock(),
                "settings": {"name": s.name, "reads": s.reads, "morning": s.morning, "before": s.before, "tells": s.tells, "opens": s.opens, "prompt": s.prompt, "checks": s.checks, "waits": s.waits, "suggests": s.suggests, "signs": s.signs, "thinks": s.thinks, "styles": s.styles, "papers": s.papers, "meanings": s.meanings},
                "items": items, "memory": d.memory, "ways": d.ways.iter().filter(|w| !w.off && !(w.style.is_empty() && w.topics.is_empty())).collect::<Vec<_>>(), "work": work, "chats": chats,
                "online": s.online.iter().map(|o| json!({"id": o.id, "name": o.name, "url": o.url, "model": o.model, "knows": o.knows, "key": !o.key.is_empty(), "searches": super::helper::can_search(&o.url)})).collect::<Vec<_>>(),
                "helper": s.helper, "web_online": s.web_online, "learns": s.learns, "direct": s.direct, "lessons": d.lessons,
                "links": s.links.iter().map(|l| json!({"id": l.id, "name": l.name, "url": l.url, "off": l.off, "client": !l.client.is_empty(), "tools": l.tools.len()})).collect::<Vec<_>>(),
            })
        })
        .as_object_mut()
        .map(|o| {
            o.insert("model".into(), self.model_state());
            o.insert("skills".into(), super::skills::told(&self.skills()));
            o.insert("back".into(), json!(self.back()));
            o.insert("papers".into(), self.papers.state());
            o.insert("no_search".into(), json!(*self.no_search.lock().unwrap()));
            Value::Object(o.clone())
        })
        .unwrap_or(Value::Null)
    }

    fn model_state(&self) -> Value {
        json!({
            "there": self.engine.there(), "use": self.with(|d| d.settings.model.clone()), "choices": self.engine.choices(),
            "state": self.engine.state(), "down": self.engine.down(), "doing": self.choosing.lock().unwrap().clone(),
            "cuda": self.engine.cuda_offer(),
            "folder": self.engine.folder(), "models": self.with(|d| d.settings.models.clone()), "battery": crate::util::on_battery(),
            "ears": {"there": self.ears.first_here().is_some(), "own": self.can_hear(), "name": super::engine::ears_here().name, "size": super::engine::ears_here().size(), "state": self.ears.state()},
        })
    }

    async fn change_by_page(self: &Arc<Self>, what: &str, v: Value) -> Result<Value, String> {
        let s = |k: &str| -> String {
            v[k].as_str()
                .unwrap_or("")
                .trim()
                .chars()
                .take(2000)
                .collect()
        };
        let now = crate::email::now_ms();
        match what {
            "browser" => {
                let (b, act) = (self.browser.clone(), s("do"));
                if act == "pakai" {
                    let own = s("path");
                    if !own.is_empty()
                        && super::browser::found(&own)
                            .first()
                            .map_or(true, |p| !p.starts_with(own.trim_matches('"')))
                    {
                        return Err("tidak ada browser di alamat itu".into());
                    }
                    self.with(|d| d.settings.browser = own);
                    self.save();
                }
                let own = self.with(|d| d.settings.browser.clone());
                tokio::task::spawn_blocking(move || {
                    if act == "tampil" {
                        b.show(&own)
                    } else {
                        // another one, or no window any more
                        b.close();
                        Ok(())
                    }
                })
                .await
                .map_err(|e| e.to_string())??;
                Ok(json!({}))
            }
            // what the online model does for the one here
            "bantuan" => {
                // what it said of another key or service no longer holds
                self.may_search_again();
                self.with(|d| {
                    let o = &mut d.settings;
                    if let Some(h) = v["helper"].as_str() {
                        o.helper = o
                            .online
                            .iter()
                            .find(|x| x.id == h)
                            .map_or(String::new(), |x| x.id.clone());
                    }
                    if let Some(b) = v["web"].as_bool() {
                        o.web_online = b;
                    }
                    if let Some(b) = v["direct"].as_bool() {
                        o.direct = b;
                    }
                    if let Some(b) = v["learns"].as_bool() {
                        o.learns = b;
                    }
                });
                self.save();
                Ok(json!({}))
            }
            "dokumen" => {
                let path = s("path")
                    .trim_matches('"')
                    .trim_end_matches(['/', '\\'])
                    .to_string();
                match s("do").as_str() {
                    "tambah" => {
                        let p = std::path::PathBuf::from(if path.ends_with(':') {
                            format!("{path}\\")
                        } else {
                            path.clone()
                        });
                        if !p.is_absolute() {
                            return Err("tulis alamat lengkapnya, misalnya D:\\Kuliah".into());
                        }
                        // a whole drive has the system's and other programs' files
                        if p.parent().is_none() {
                            return Err("pilih satu folder, jangan seluruh drive".into());
                        }
                        if !p.is_dir() {
                            return Err("folder itu tidak ada di PC ini".into());
                        }
                        self.with(|d| {
                            let l = &mut d.settings.papers;
                            if !l.contains(&path) && l.len() < 20 {
                                l.push(path);
                            }
                        });
                    }
                    "hapus" => self.with(|d| d.settings.papers.retain(|p| *p != s("path"))),
                    "lihat" => {}
                    "makna" => {
                        let on = v["on"] == true;
                        self.with(|d| d.settings.meanings = on);
                        if !on {
                            self.papers.forget_meanings();
                        }
                    }
                    _ => return Err("tidak dikenal".into()),
                }
                self.save();
                let me = self.clone();
                tokio::spawn(async move {
                    if me.with(|d| d.settings.meanings) {
                        me.clone().mean_too().await;
                    }
                    me.look_at_papers().await;
                });
                Ok(json!({}))
            }
            "pelajaran" => {
                if v["semua"] == true {
                    self.with(|d| d.lessons.clear());
                } else if s("topik").is_empty() {
                    self.with(|d| d.lessons.retain(|l| l.id != s("id")));
                } else {
                    let l = self.study(&s("topik")).await?;
                    return Ok(json!({"kept": l}));
                }
                self.save();
                Ok(json!({}))
            }
            "skill" if s("do") == "nyala" => {
                let id = s("id");
                self.with(|d| {
                    d.settings.skills_off.retain(|x| *x != id);
                    if v["on"] != true {
                        d.settings.skills_off.push(id);
                    }
                });
                self.save();
                Ok(json!({}))
            }
            "skill" => {
                let (dir, act, id, path) = (self.skill_dir(), s("do"), s("id"), s("path"));
                let data = v["data"].as_str().unwrap_or("").to_string();
                tokio::task::spawn_blocking(move || {
                    use base64::Engine;
                    match act.as_str() {
                        "hapus" => super::skills::remove(&dir, &id).map(|()| json!({})),
                        "folder" => super::skills::install_from(
                            &dir,
                            std::path::Path::new(path.trim_matches('"')),
                        )
                        .map(|l| json!({"names": l})),
                        "file" => {
                            let b = base64::engine::general_purpose::STANDARD
                                .decode(data)
                                .map_err(|e| e.to_string())?;
                            super::skills::install(&dir, &b).map(|l| json!({"names": l}))
                        }
                        _ => Err("tidak dikenal".into()),
                    }
                })
                .await
                .map_err(|e| e.to_string())?
            }
            "koneksi" => {
                let id = s("id");
                match s("do").as_str() {
                    "hapus" => {
                        self.with(|d| d.settings.links.retain(|l| l.id != id));
                        self.sessions.forget(&id);
                        self.save();
                        Ok(json!({}))
                    }
                    "nyala" => {
                        self.with(|d| {
                            if let Some(l) = d.settings.links.iter_mut().find(|l| l.id == id) {
                                l.off = v["on"] != true;
                            }
                        });
                        self.save();
                        Ok(json!({}))
                    }
                    // the address that the browser of another device could not open
                    "kode" => {
                        let url = s("path");
                        let q = url.split_once('?').map_or(url.as_str(), |x| x.1);
                        self.came_back(q).await.map(|t| json!({"said": t}))
                    }
                    "tambah" => {
                        let old =
                            self.with(|d| d.settings.links.iter().find(|l| l.id == id).cloned());
                        let name = s("name");
                        let same =
                            |a: &str| a.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "");
                        if same(&name).is_empty() {
                            return Err("namanya kosong".into());
                        }
                        if self.with(|d| {
                            d.settings
                                .links
                                .iter()
                                .any(|l| l.id != id && same(&l.name) == same(&name))
                        }) {
                            return Err("sudah ada layanan bernama itu".into());
                        }
                        let locked = |t: String| {
                            if t.is_empty() {
                                Ok(String::new())
                            } else {
                                crate::email::state::lock(&t).ok_or("kuncinya tidak bisa disimpan")
                            }
                        };
                        let url = s("url");
                        // what was given for another address is not used for this one
                        let old = old.filter(|o| o.url == url);
                        let mut l = super::connect::Link {
                            id: old
                                .as_ref()
                                .map_or_else(|| random_token(6), |o| o.id.clone()),
                            name,
                            url,
                            client: s("client"),
                            secret: locked(s("secret"))?,
                            access: locked(s("key"))?,
                            ..Default::default()
                        };
                        if let Some(o) = old.filter(|_| l.client.is_empty()) {
                            (l.client, l.secret, l.issuer) = (o.client, o.secret, o.issuer);
                        }
                        self.connect(l).await
                    }
                    _ => Err("tidak dikenal".into()),
                }
            }
            // one thing at a time, and only what the person pressed
            "laptop" => {
                let (l, act, id, to) = (self.laptop.clone(), s("do"), s("id"), s("to"));
                let at = v["at"].as_u64().unwrap_or(0);
                tokio::task::spawn_blocking(move || {
                    match act.as_str() {
                        "ubah" => l.change(&id, &to)?,
                        "kembalikan" => l.undo(at, &id)?,
                        "biarkan" => l.leave(&id),
                        "bersihkan" => l.clean()?,
                        _ => return Err("tidak dikenal".to_string()),
                    }
                    Ok(l.state(false))
                })
                .await
                .map_err(|e| e.to_string())?
            }
            "kerja" => {
                let text = s("text");
                self.with(|d| d.mark_work(&s("client"), &s("day"), &text, &s("state")))?;
                self.save();
                Ok(json!({}))
            }
            "catatan" => {
                let id = s("id");
                if ["selesai", "batal", "hapus", "buka"].contains(&s("state").as_str())
                    && v.get("title").is_none()
                {
                    self.with(|d| {
                        let i = d.item(&id).ok_or("catatannya sudah tidak ada")?;
                        i.state = if s("state") == "buka" {
                            String::new()
                        } else {
                            s("state")
                        };
                        i.hand = true;
                        i.changed = now;
                        Ok::<_, String>(())
                    })?;
                    self.save();
                    return Ok(json!({"id": id}));
                }
                let kind = Kind::read(&s("kind")).ok_or("pilih jenisnya")?;
                if s("title").is_empty() {
                    return Err("judulnya kosong".into());
                }
                for k in ["date", "until_date", "due"] {
                    if !s(k).is_empty() && dates::day_of(&s(k)).is_none() {
                        return Err(format!("tanggal {} tidak benar", s(k)));
                    }
                }
                for k in ["time", "until_time"] {
                    if !s(k).is_empty() && dates::minutes(&s(k)).is_none() {
                        return Err(format!("jam {} tidak benar", s(k)));
                    }
                }
                let id = self.with(|d| {
                    let new = d.item(&id).is_none();
                    let id = if new { d.new_id() } else { id.clone() };
                    if new {
                        d.items.push(Item {
                            id: id.clone(),
                            made: now,
                            ..Item::default()
                        });
                    }
                    let i = d.item(&id).unwrap();
                    let was = (i.date.clone(), i.time.clone(), i.due.clone());
                    i.kind = kind;
                    i.title = s("title");
                    i.date = s("date");
                    i.time = s("time");
                    i.until_date = s("until_date");
                    i.until_time = s("until_time");
                    i.due = s("due");
                    i.place = s("place");
                    i.who = s("who");
                    i.link = s("link");
                    i.note = s("note");
                    i.client = s("client");
                    i.exact = v["exact"] == true;
                    i.every = s("every");
                    i.hand = true;
                    i.changed = now;
                    if was != (i.date.clone(), i.time.clone(), i.due.clone()) {
                        i.reminded.clear();
                    }
                    id
                });
                self.save();
                Ok(json!({"id": id}))
            }
            "ingatan" => {
                let (id, t) = (s("id"), s("text"));
                if id.is_empty() {
                    let id = self
                        .remember(&t, "kamu")
                        .ok_or("kosong, atau sudah diingat")?;
                    return Ok(json!({"id": id}));
                }
                self.with(|d| {
                    if t.is_empty() {
                        d.memory.retain(|m| m.id != id);
                    } else if let Some(m) = d.memory.iter_mut().find(|m| m.id == id) {
                        m.text = t;
                        m.at = now;
                    }
                });
                self.save();
                Ok(json!({"id": id}))
            }
            // how the person writes to somebody: put right, or not wanted
            "gaya" => {
                let id = s("id");
                self.with(|d| {
                    let w = d.ways.iter_mut().find(|w| w.room == id);
                    let w = w.ok_or("sudah tidak ada")?;
                    if v["off"] == true {
                        (w.topics, w.style, w.off) = (String::new(), String::new(), true);
                    } else {
                        w.topics = s("topics").chars().take(300).collect();
                        w.style = s("style").chars().take(400).collect();
                        w.at = now;
                    }
                    Ok::<_, String>(())
                })?;
                self.save();
                Ok(json!({}))
            }
            "chat" => {
                let id = s("id");
                if !id.starts_with('!') {
                    return Err("chat tidak dikenal".into());
                }
                let name = self.name_of(&id);
                self.with(|d| {
                    let c = d.settings.chats.entry(id).or_default();
                    c.name = name;
                    if v.get("read").is_some() {
                        c.read = v["read"].as_bool();
                    }
                    if v.get("kind").is_some() {
                        c.kind = s("kind");
                    }
                    if v.get("client").is_some() {
                        c.client = s("client");
                    }
                    // the first one that is chosen means: these are read
                    if c.read == Some(true) && d.settings.reads.is_empty() {
                        d.settings.reads = "pilihan".into();
                    }
                });
                self.save();
                Ok(json!({}))
            }
            "atur" => {
                if v["morning"].as_str().is_some_and(|m| !m.is_empty())
                    && dates::minutes(&s("morning")).is_none()
                {
                    return Err("jamnya tidak benar".into());
                }
                self.with(|d| {
                    let o = &mut d.settings;
                    if v["name"].is_string() {
                        o.name = s("name");
                    }
                    if let Some(p) = v["prompt"].as_str() {
                        o.prompt = p.trim().chars().take(PROMPT).collect();
                    }
                    if ["", "pilihan", "semua"].contains(&v["reads"].as_str().unwrap_or("-")) {
                        o.reads = s("reads");
                    }
                    if v["morning"].is_string() {
                        o.morning = s("morning");
                    }
                    if let Some(n) = v["before"].as_i64() {
                        o.before = n.clamp(0, 1440);
                    }
                    if let Some(b) = v["tells"].as_bool() {
                        o.tells = b;
                    }
                    if let Some(b) = v["opens"].as_bool() {
                        o.opens = b;
                    }
                    if let Some(b) = v["checks"].as_bool() {
                        o.checks = b;
                    }
                    if let Some(b) = v["waits"].as_bool() {
                        o.waits = b;
                    }
                    if let Some(b) = v["suggests"].as_bool() {
                        o.suggests = b;
                    }
                    if let Some(b) = v["styles"].as_bool() {
                        o.styles = b;
                    }
                    if let Some(b) = v["signs"].as_bool() {
                        o.signs = b;
                    }
                    if let Some(b) = v["thinks"].as_bool() {
                        o.thinks = b;
                        self.engine.think(b);
                    }
                });
                self.save();
                Ok(json!({}))
            }
            "model" => {
                let id = s("id");
                match s("do").as_str() {
                    "cari" => {
                        let me = self.clone();
                        tokio::spawn(async move { me.find_model().await });
                    }
                    "berhenti" => {
                        self.engine.stop_fetching();
                        self.ears.stop_fetching();
                    }
                    "ulang" => return self.start_again().await.map(|t| json!({ "said": t })),
                    "dengar" => {
                        let me = self.clone();
                        tokio::spawn(async move { me.find_ears().await });
                    }
                    "tuli" => {
                        let e = self.ears.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            super::engine::EARS.iter().for_each(|p| e.forget(p.id))
                        })
                        .await;
                    }
                    // a folder that holds models, or one model; nothing: none any more
                    "folder" => {
                        let path = s("path").trim_matches('"').trim().to_string();
                        let p = std::path::PathBuf::from(&path);
                        if path.is_empty() {
                            self.with(|d| d.settings.models.clear());
                            self.engine.look_in("");
                            self.save();
                            return Ok(json!({"found": 0}));
                        }
                        if !p.is_absolute() {
                            return Err("tulis alamat lengkapnya, misalnya D:\\Model".into());
                        }
                        let (q, one) = (p.clone(), p.is_file());
                        let l = tokio::task::spawn_blocking(move || {
                            let folder = if one { q.parent().unwrap_or(&q) } else { &q };
                            super::engine::models_in(folder, if one { 0 } else { 3 })
                        })
                        .await
                        .map_err(|e| e.to_string())?;
                        if l.is_empty() || one && !l.contains(&p) {
                            return Err(if p.exists() {
                                "tidak ada model .gguf di situ".into()
                            } else {
                                "folder itu tidak ada di PC ini".into()
                            });
                        }
                        let folder = if one { p.parent().unwrap_or(&p) } else { &p };
                        let folder = folder.to_string_lossy().into_owned();
                        self.engine.look_in(&folder);
                        self.with(|d| d.settings.models = folder);
                        self.save();
                        // there is nothing to choose between
                        if one || l.len() == 1 {
                            let own = self.engine.own();
                            let is = |f: &&String| {
                                l.iter().any(|m| {
                                    *m == std::path::Path::new(f.as_str()) && (!one || *m == p)
                                })
                            };
                            if let Some(f) = own.iter().find(is) {
                                let (me, id) = (self.clone(), format!("file:{f}"));
                                tokio::spawn(async move { me.use_model(id, false).await });
                            }
                        }
                        return Ok(json!({"found": l.len()}));
                    }
                    "pakai" => {
                        let me = self.clone();
                        tokio::spawn(async move { me.use_model(id, false).await });
                    }
                    // the one in use, measured anew in every way there is for this PC
                    "percepat" => {
                        let id = self.with(|d| d.settings.model.clone());
                        if id.is_empty() {
                            return Err("belum ada model yang dipakai".into());
                        }
                        let (me, cuda) = (self.clone(), v["cuda"] == true);
                        tokio::spawn(async move { me.use_model(id, cuda).await });
                    }
                    "hapus" => {
                        self.with(|d| {
                            if d.settings.model == id {
                                d.settings.model.clear();
                            }
                        });
                        self.save();
                        let e = self.engine.clone();
                        let _ = tokio::task::spawn_blocking(move || e.forget(&id)).await;
                    }
                    _ => return Err("tidak dikenal".into()),
                }
                Ok(json!({}))
            }
            "online" => {
                let id = s("id");
                self.may_search_again();
                if v["hapus"] == true {
                    self.with(|d| {
                        d.settings.online.retain(|o| o.id != id);
                        if d.settings.helper == id {
                            d.settings.helper.clear();
                        }
                        for c in d.settings.chats.values_mut() {
                            if c.mind == id {
                                c.mind.clear();
                            }
                        }
                    });
                    self.save();
                    return Ok(json!({}));
                }
                let url = s("url").trim_end_matches('/').to_string();
                let url = url.trim_end_matches("/chat/completions").to_string();
                if !url.starts_with("https://") && !url.starts_with("http://") {
                    return Err("alamat layanannya harus diawali https://".into());
                }
                if super::aids::models_of(&s("model")).is_empty() {
                    return Err("nama modelnya kosong".into());
                }
                // the key is typed on the page, kept locked, and never shown again
                let old = self.with(|d| d.settings.online.iter().find(|o| o.id == id).cloned());
                let key = if s("key").is_empty() {
                    // not sent on to another address than the one it was typed for
                    old.as_ref()
                        .filter(|o| o.url == url)
                        .map(|o| o.key.clone())
                        .unwrap_or_default()
                } else {
                    crate::email::state::lock(&s("key")).ok_or("kuncinya tidak bisa disimpan")?
                };
                let o = Online {
                    id: if old.is_some() { id } else { random_token(6) },
                    name: Some(s("name"))
                        .filter(|n| !n.is_empty())
                        .unwrap_or(s("model")),
                    url,
                    model: s("model"),
                    key,
                    knows: v["knows"] == true,
                };
                let minds = o.minds()?;
                // is it right? Each is asked once, with nothing of the person in it
                let r = tokio::task::spawn_blocking(move || {
                    for m in &minds {
                        let r = llm::ask(
                            m,
                            json!({"messages": [{"role": "user", "content": "Balas dengan satu kata: siap"}]}),
                            &std::sync::atomic::AtomicBool::new(false),
                            &mut |_| {},
                        );
                        match r {
                            // it is there, and has had enough for now
                            Err(e) if minds.len() > 1 && e.starts_with("429") => {}
                            Err(e) => return Err(format!("{} ({})", e, m.model)),
                            Ok(_) => {}
                        }
                    }
                    Ok(())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                if let Err(e) = r {
                    return Err(format!("layanannya menjawab: {e}"));
                }
                let id = o.id.clone();
                self.with(
                    |d| match d.settings.online.iter_mut().find(|x| x.id == o.id) {
                        Some(x) => *x = o,
                        None => d.settings.online.push(o),
                    },
                );
                self.with(|d| {
                    if v["helps"] == true {
                        d.settings.helper = id.clone();
                    } else if d.settings.helper == id {
                        d.settings.helper.clear();
                    }
                });
                self.save();
                Ok(json!({"id": id}))
            }
            _ => Err("tidak dikenal".into()),
        }
    }

    /// one that was picked on the page: fetched if need be, tried, and used however fast it is
    /// `cuda`: the engine for older NVIDIA cards is fetched first, to try that as well
    async fn use_model(self: Arc<Self>, id: String, cuda: bool) {
        if self
            .choosing
            .lock()
            .unwrap()
            .replace(format!("Menyiapkan {}…", self.engine.name_of(&id)))
            .is_some()
        {
            return;
        }
        let (me, m) = (self.clone(), id.clone());
        let r = tokio::task::spawn_blocking(move || {
            if !me.engine.has(&m) {
                *me.choosing.lock().unwrap() =
                    Some(format!("Mengunduh {}…", me.engine.name_of(&m)));
                me.engine.fetch(&m)?;
            }
            if cuda && me.engine.cuda_offer().is_some() {
                *me.choosing.lock().unwrap() =
                    Some("Mengunduh mesin CUDA untuk kartu NVIDIA lama…".into());
                me.engine.fetch_cuda()?;
            }
            *me.choosing.lock().unwrap() = Some(format!(
                "Mencoba {}… (bisa belasan menit)",
                me.engine.name_of(&m)
            ));
            me.engine.try_out(&m)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        *self.choosing.lock().unwrap() = None;
        match r {
            Ok(_) => {
                self.with(|d| d.settings.model = id);
                self.save();
            }
            Err(e) => {
                println!("{id}: {e}");
                self.engine.failed(&e);
            }
        }
    }

    /// plans as other calendars read them: one, or all that come
    fn calendar_file(&self, id: &str) -> String {
        let today = At::now().day;
        let esc = |s: &str| {
            s.replace('\\', "\\\\")
                .replace(';', "\\;")
                .replace(',', "\\,")
                .replace('\n', "\\n")
        };
        let mut out =
            String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//HomeSuite//Asisten//ID\r\n");
        self.with(|d| {
            for i in d.items.iter().filter(|i| {
                if id.is_empty() {
                    i.open() && i.kind == Kind::Plan && i.day().is_some_and(|d| d >= today)
                } else {
                    i.id == id
                }
            }) {
                let Some(day) = i.day() else { continue };
                let stamp = |day: i64, min: i64| {
                    // the time everywhere is the same moment: in UTC
                    let t = day * 1440 + min - crate::util::local_offset();
                    format!(
                        "{}T{:02}{:02}00Z",
                        date_of(t.div_euclid(1440)).replace('-', ""),
                        t.rem_euclid(1440) / 60,
                        t.rem_euclid(1440) % 60
                    )
                };
                let (from, to) = match dates::minutes(&i.time) {
                    Some(m) if i.kind == Kind::Plan => {
                        let end = dates::minutes(&i.until_time).filter(|e| *e > m).unwrap_or(m + 60);
                        (format!("DTSTART:{}", stamp(day, m)), format!("DTEND:{}", stamp(day, end)))
                    }
                    _ => {
                        let end = dates::day_of(&i.until_date).unwrap_or(day) + 1;
                        (
                            format!("DTSTART;VALUE=DATE:{}", date_of(day).replace('-', "")),
                            format!("DTEND;VALUE=DATE:{}", date_of(end).replace('-', "")),
                        )
                    }
                };
                out.push_str(&format!(
                    "BEGIN:VEVENT\r\nUID:{}@homesuite\r\nDTSTAMP:{}\r\n{from}\r\n{to}\r\nSUMMARY:{}\r\n",
                    i.id,
                    stamp(today, 0),
                    esc(&i.title)
                ));
                for (k, v) in [("LOCATION", &i.place), ("DESCRIPTION", &i.note), ("URL", &i.link)] {
                    if !v.is_empty() {
                        out.push_str(&format!("{k}:{}\r\n", esc(v)));
                    }
                }
                let rule = match i.every.as_str() {
                    "hari" => "DAILY",
                    "minggu" => "WEEKLY",
                    "bulan" => "MONTHLY",
                    _ => "",
                };
                if !rule.is_empty() {
                    out.push_str(&format!("RRULE:FREQ={rule}\r\n"));
                }
                out.push_str("END:VEVENT\r\n");
            }
        });
        out + "END:VCALENDAR\r\n"
    }
}
