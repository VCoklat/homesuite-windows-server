//! The assistant: a model on this PC that lives in the chat (@asisten). It is spoken to like anyone else; it reads the
//! chats it is allowed to and notes plans, places, chances and things to do; it reminds, and every morning says what
//! the day brings.
//!
//! It is a process of its own (HomeSuite-Server --asisten), so nothing that a model or a strange file does to it stops
//! anything else. What it reads stays on this PC: reading chats always uses the model here. A service on the internet
//! is used only in the talks for which the person chose one, with their own key.
mod aids;
mod browse;
mod browser;
mod connect;
mod dates;
mod docs;
mod engine;
mod eyes;
mod helper;
mod lists;
mod llm;
mod meaning;
pub mod news;
mod orders;
pub mod page;
mod papers;
mod read;
mod reply;
mod search;
mod send;
mod senses;
mod shown;
mod skills;
mod talk;
mod tools;
mod trial;
mod ways;

pub use trial::main as trial;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hyper::Method;
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::email::matrix::{enc, As, Matrix};
use dates::At;
use engine::Engine;
use lists::{Change, Data, Kind, Source};
use read::{Batch, Line};

pub const BOT: &str = "asisten";
/// what is the assistant's own in its messages
const OWN: &str = "com.homesuite.asisten";
/// a chat is read once nobody has written in it for so long, or after so long at the latest
fn quiet() -> Duration {
    // ASISTEN_QUIET: for the tests
    let s = std::env::var("ASISTEN_QUIET")
        .ok()
        .and_then(|s| s.parse().ok());
    Duration::from_secs(s.unwrap_or(75))
}
const LATEST: Duration = Duration::from_secs(480);
/// messages older than this are not news
const NEWS: i64 = 3 * 86_400_000;

#[derive(Default)]
struct Room {
    name: String,
    /// who is in it: names by address
    people: BTreeMap<String, String>,
    /// "WhatsApp", "Instagram", "Email", or nothing
    net: &'static str,
    /// the assistant is in it itself
    talk: bool,
    /// the newest message, ms
    last: i64,
    before: VecDeque<Line>,
    fresh: Vec<Line>,
    first: Option<Instant>,
    latest: Option<Instant>,
    tries: u8,
    /// its people were asked for
    asked: bool,
    /// since when somebody waits for an answer in it
    waits: Option<Instant>,
}

impl Room {
    /// More than the person and one other. The bridge's bot is in every WhatsApp and Instagram chat, and is nobody: with it
    /// counted, a chat with one friend was read as a group, and what they asked for as meant for others.
    fn group(&self, owner: &str) -> bool {
        let people = self.people.keys().filter(|u| {
            let l = u.trim_start_matches('@').split(':').next().unwrap_or("");
            *u != owner && !l.ends_with("bot") && l != BOT
        });
        people.count() > 1
    }

    /// what somebody shows to everybody: WhatsApp's status and broadcast lists
    fn broadcast(&self) -> bool {
        a_broadcast(&self.name)
    }
}

pub fn a_broadcast(name: &str) -> bool {
    let n = name.trim_end_matches(" (WA)").trim().to_lowercase();
    n.contains("status broadcast")
        || n.contains("broadcast list")
        || n == "broadcast"
        || n == "status@broadcast"
}

/// Does a message name the person? WhatsApp's "@" comes as a mention, or as "@Name" where the bridge did not know who it is.
fn names(c: &Value, owner: &str, called: &[String]) -> bool {
    let c = if c["m.new_content"].is_object() {
        &c["m.new_content"]
    } else {
        c
    };
    let l = c["m.mentions"]["user_ids"].as_array();
    if l.is_some_and(|l| l.iter().any(|u| *u == owner)) {
        return true;
    }
    let t = c["body"].as_str().unwrap_or("").to_lowercase();
    called.iter().any(|n| {
        let first = n.split_whitespace().next().unwrap_or("").to_lowercase();
        first.chars().count() > 2
            && t.match_indices(&format!("@{first}"))
                .any(|(i, w)| !t[i + w.len()..].starts_with(|c: char| c.is_alphanumeric()))
    })
}

pub struct Asisten {
    mx: Matrix,
    hs_token: String,
    file: PathBuf,
    d: Mutex<Data>,
    engine: Arc<Engine>,
    /// the small one that hears
    ears: Arc<Engine>,
    search: u16,
    ffmpeg: PathBuf,
    /// what runs on this PC
    laptop: Arc<crate::laptop::Laptop>,
    browser: Arc<browser::Browser>,
    /// makes pictures; apart from the other, where the person may be signed in
    painter: Arc<browser::Browser>,
    /// questions that wait for a yes, by chat
    asks: Mutex<HashMap<String, tokio::sync::oneshot::Sender<String>>>,
    /// what was to be done on a page and is not done yet, by chat: "ya" goes on with it
    unfinished: Mutex<HashMap<String, String>>,
    /// from which message on a long talk is still given to the model (talk.rs, keep_from)
    kept_from: Mutex<HashMap<String, String>>,
    /// a message or an email that was asked for and did not go out yet, by chat
    to_send: Mutex<HashMap<String, String>>,
    /// chats in which the next answer picks one out of a list
    picks: Mutex<std::collections::HashSet<String>>,
    /// chats in which a message is shown that may still be changed
    edits: Mutex<std::collections::HashSet<String>>,
    /// answers that were proposed
    offers: Mutex<Vec<reply::Offer>>,
    /// the one that the person just took, by the talk in which they did
    taken: Mutex<HashMap<String, ((String, String), String)>>,
    /// what an online model was asked last, and said, by chat: a question that goes on from there
    thread: Mutex<HashMap<String, (String, String, Instant)>>,
    /// talks with connected services; a sign-in that waits for the browser, and the port at which it comes back
    sessions: connect::Sessions,
    /// what the person said of themself, and was not looked at yet
    to_learn: Mutex<Vec<String>>,
    papers: Arc<papers::Papers>,
    /// why the online model could not search the web the last time, if it could not
    no_search: Mutex<String>,
    /// and until when it is not asked to again: a key without searches says no each time, after seconds
    search_rests: Mutex<Option<Instant>>,
    pending: Mutex<Option<connect::Pending>>,
    waiting: AtomicBool,
    back_port: u16,
    rooms: Mutex<HashMap<String, Room>>,
    /// answers that are being written: how to stop them; and whose turn it is in a chat
    answers: Mutex<HashMap<String, Arc<AtomicBool>>>,
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// pictures and documents that were opened lately
    opened: Mutex<HashMap<String, String>>,
    /// how many files of each chat were opened on this day
    today: Mutex<(i64, HashMap<String, u32>)>,
    /// events the chat server handed over already
    seen: Mutex<VecDeque<String>>,
    /// the model is being looked for: what is happening
    choosing: Mutex<Option<String>>,
    changed: Notify,
}

/// HomeSuite-Server --asisten <HomeSuite folder> <data> <port> <the chat server's> <the search engine's> <the model's>
pub fn main(args: &[String]) -> i32 {
    let port = |i: usize| args.get(i).and_then(|p| p.parse::<u16>().ok());
    let (Some(root), Some(data), Some(own), Some(hs), Some(search), Some(model)) = (
        args.first(),
        args.get(1),
        port(2),
        port(3),
        port(4),
        port(5),
    ) else {
        eprintln!("--asisten <HomeSuite folder> <data folder> <port> <chat server port> <search port> <model port>");
        return 2;
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    match rt.block_on(serve(
        Path::new(root),
        Path::new(data),
        own,
        hs,
        search,
        model,
    )) {
        Ok(()) => 0,
        Err(e) => {
            println!("{e}");
            1
        }
    }
}

async fn serve(
    root: &Path,
    data: &Path,
    port: u16,
    hs: u16,
    search: u16,
    model: u16,
) -> Result<(), String> {
    let chat = data.join("chat");
    let server = std::fs::read_to_string(chat.join("server_name.txt"))
        .map_err(|e| format!("server_name.txt: {e}"))?;
    let reg = chat.join("appservices/asisten.yaml");
    let own = crate::email::token(&reg, "as_token").ok_or("asisten.yaml has no as_token")?;
    let hs_token = crate::email::token(&reg, "hs_token").ok_or("asisten.yaml has no hs_token")?;
    let puppet = crate::email::token(&chat.join("appservices/doublepuppet.yaml"), "as_token")
        .unwrap_or_default();
    let dir = data.join("asisten");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let file = dir.join("asisten.json");
    let me = Arc::new(Asisten {
        mx: Matrix::new(hs, server.trim().to_string(), own, puppet),
        hs_token,
        d: Mutex::new(Data::load(&file)),
        file,
        ears: Engine::new(
            engine::EARS,
            root.join(format!("bin/llama/llama-server{exe}")),
            dir.join("model"),
            data.join("logs/asisten-telinga.log"),
            model + 1,
        ),
        engine: Engine::new(
            engine::PACKS,
            root.join(format!("bin/llama/llama-server{exe}")),
            dir.join("model"),
            data.join("logs/asisten-mesin.log"),
            model,
        ),
        search,
        ffmpeg: root.join(format!("bin/ffmpeg{exe}")),
        laptop: Arc::new(crate::laptop::Laptop::new(
            root.to_path_buf(),
            dir.join("laptop.json"),
        )),
        browser: Arc::new(browser::Browser::new(dir.join("browser"))),
        painter: Arc::new(browser::Browser::new(dir.join("tmp-gambar"))),
        asks: Default::default(),
        unfinished: Default::default(),
        kept_from: Default::default(),
        to_send: Default::default(),
        picks: Default::default(),
        edits: Default::default(),
        offers: Default::default(),
        taken: Default::default(),
        thread: Default::default(),
        sessions: Default::default(),
        to_learn: Default::default(),
        papers: Arc::new(papers::Papers::new(dir.join("dokumen"))),
        no_search: Default::default(),
        search_rests: Default::default(),
        pending: Default::default(),
        waiting: Default::default(),
        back_port: model + 3,
        rooms: Default::default(),
        answers: Default::default(),
        turns: Default::default(),
        opened: Default::default(),
        today: Default::default(),
        seen: Default::default(),
        choosing: Default::default(),
        changed: Notify::new(),
    });
    me.engine.look_in(&me.with(|d| d.settings.models.clone()));
    me.engine.think(me.with(|d| d.settings.thinks));
    // what stands there twice, and what came from a status, from before they were told apart
    if me.with(|d| d.tidy(crate::email::now_ms())) {
        me.save();
    }
    // keys that came along from another PC are locked to this one again
    let locked = me.with(|d| {
        let mut n = 0;
        for o in &mut d.settings.online {
            if let Some(k) = crate::email::state::lock_here(&o.key) {
                o.key = k;
                n += 1;
            }
        }
        for l in &mut d.settings.links {
            for k in [&mut l.secret, &mut l.access, &mut l.refresh] {
                if let Some(new) = crate::email::state::lock_here(k) {
                    *k = new;
                    n += 1;
                }
            }
        }
        n
    });
    if locked > 0 {
        me.save();
    }
    let m = me.clone();
    crate::web::listen(
        ([127, 0, 0, 1], port).into(),
        None,
        Arc::new(move |req, ctx| {
            let m = m.clone();
            Box::pin(async move { page::answer(m, req, ctx).await })
        }),
        None,
    )
    .await
    .map_err(|e| format!("port {port}: {e}"))?;
    let bot = me.bot();
    if let Err(e) = me.mx.register(&bot).await {
        return Err(format!("the chat server does not take the assistant: {e}"));
    }
    let _ = me.mx.set_name(&bot, "Asisten").await;
    me.set_picture(&root.join("apps/asisten/hs/asisten-192.png"))
        .await;
    // a chat from before it could: once
    let old = me.with(|d| (d.offered != d.home).then(|| d.home.clone()));
    if let Some(home) = old {
        me.offer_commands(&home).await;
    }
    println!(
        "ready{}",
        if me.engine.there() {
            ""
        } else {
            "; bin\\llama is missing, so only online models work"
        }
    );
    tokio::spawn(me.clone().reader());
    tokio::spawn(me.clone().clock());
    tokio::spawn(me.clone().papers_too());
    tokio::spawn(me.clone().broken_off());
    let (laptop, browser) = (me.laptop.clone(), me.browser.clone());
    tokio::spawn(async move {
        // the second look comes soon, so that there is something to see
        let mut wait = Duration::from_secs(15);
        loop {
            let (l, b) = (laptop.clone(), browser.clone());
            let _ = tokio::task::spawn_blocking(move || {
                l.look();
                b.tidy();
            })
            .await;
            tokio::time::sleep(wait).await;
            wait = crate::laptop::EVERY;
        }
    });
    me.follow().await;
    Ok(())
}

impl Asisten {
    /// its picture in the chats, once
    async fn set_picture(&self, file: &Path) {
        if self.with(|d| !d.picture.is_empty()) {
            return;
        }
        let Ok(b) = std::fs::read(file) else { return };
        let bot = self.bot();
        let Ok(mxc) = self.mx.upload(&bot, "asisten.png", "image/png", b).await else {
            return;
        };
        let path = format!("/_matrix/client/v3/profile/{}/avatar_url", enc(&bot));
        let b = json!({"avatar_url": mxc});
        if self
            .mx
            .call(As::Ours(&bot), Method::PUT, &path, Some(b))
            .await
            .is_ok()
        {
            self.with(|d| d.picture = mxc);
            self.save();
        }
    }

    /// what can be ordered with a / shows in the composer of this chat (MSC4391)
    async fn offer_commands(&self, room: &str) {
        for (name, about, more) in [
            ("bantuan", "Apa saja yang bisa dilakukan asisten", ""),
            (
                "laptop",
                "Periksa laptop: apa yang jalan, apa yang bisa dimatikan",
                "",
            ),
            (
                "rahasia",
                "Mode rahasia: tidak ke internet, tidak diingat",
                "",
            ),
            ("online", "Jawab lewat AI online", "nama"),
            ("lokal", "Jawab dengan AI di laptop ini", ""),
            ("belajar", "Pelajari sebuah topik dari AI online", "topik"),
            ("ulang", "Jalankan ulang AI di laptop ini", ""),
            ("baru", "Mulai obrolan baru", ""),
            ("stop", "Hentikan jawaban yang sedang ditulis", ""),
        ] {
            let mut c = json!({"command": name, "description": {"m.text": [{"body": about}]}});
            if !more.is_empty() {
                c["parameters"] = json!([{"key": more, "optional": true, "schema": {"schema_type": "primitive", "type": "string"}}]);
                c["fi.mau.tail_parameter"] = json!(more);
            }
            let path = format!(
                "/_matrix/client/v3/rooms/{}/state/org.matrix.msc4391.command_description/{name}",
                enc(room)
            );
            // in a group it may not: then they are written without help
            if self
                .mx
                .call(As::Ours(&self.bot()), Method::PUT, &path, Some(c))
                .await
                .is_err()
            {
                return;
            }
        }
        self.with(|d| {
            if d.home.is_empty() || d.home == room {
                d.offered = room.into();
            }
        });
        self.save();
    }

    fn bot(&self) -> String {
        format!("@{BOT}:{}", self.mx.server)
    }

    fn with<T>(&self, f: impl FnOnce(&mut Data) -> T) -> T {
        f(&mut self.d.lock().unwrap())
    }

    fn save(&self) {
        if let Err(e) = self.d.lock().unwrap().save(&self.file) {
            println!("{} could not be written: {e}", self.file.display());
        }
    }

    fn owner(&self) -> String {
        self.with(|d| d.settings.owner.clone())
    }

    /// what the person is called
    fn person(&self) -> String {
        self.with(|d| {
            if d.settings.name.is_empty() {
                let o = d.settings.owner.trim_start_matches('@');
                let n = o.split(':').next().unwrap_or("").to_string();
                let mut c = n.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => "Anda".into(),
                }
            } else {
                d.settings.name.clone()
            }
        })
    }

    /// people of this server, and not a bridge's bots and strangers
    fn human(&self, user: &str) -> bool {
        let Some(l) = user
            .strip_prefix('@')
            .and_then(|u| u.strip_suffix(&format!(":{}", self.mx.server)))
        else {
            return false;
        };
        !["whatsapp", "instagram", "email", "facebook"]
            .iter()
            .any(|p| l == format!("{p}bot") || l.starts_with(&format!("{p}_")))
            && l != BOT
    }

    // ---------------------------------------------------------------------------------- its own chats
    /// events of the chats that the assistant is in, handed over by the chat server
    pub(self) fn events(self: &Arc<Self>, v: &Value) {
        for e in v["events"].as_array().into_iter().flatten() {
            let id = e["event_id"].as_str().unwrap_or("").to_string();
            {
                let mut s = self.seen.lock().unwrap();
                if s.contains(&id) {
                    continue;
                }
                s.push_back(id);
                if s.len() > 500 {
                    s.pop_front();
                }
            }
            let (kind, room, who) = (
                e["type"].as_str().unwrap_or(""),
                e["room_id"].as_str().unwrap_or("").to_string(),
                e["sender"].as_str().unwrap_or("").to_string(),
            );
            if kind == "m.room.member"
                && e["state_key"] == self.bot().as_str()
                && e["content"]["membership"] == "invite"
            {
                let me = self.clone();
                tokio::spawn(async move { me.invited(room, who).await });
            } else if kind == "m.room.message" && self.human(&who) {
                if self.owner().is_empty() {
                    // its notes were lost or put away, but its chat is still there
                    self.with(|d| {
                        d.settings.owner = who.clone();
                        d.home = room.clone();
                    });
                    self.save();
                    self.changed.notify_waiters();
                }
                if who == self.owner() {
                    let (me, e) = (self.clone(), e.clone());
                    tokio::spawn(async move { me.hear(room, e).await });
                }
            }
        }
    }

    async fn invited(self: Arc<Self>, room: String, who: String) {
        if !self.human(&who) {
            self.mx.leave(&self.bot(), &room).await;
            return;
        }
        let owner = self.owner();
        if !owner.is_empty() && owner != who {
            // one assistant is one person's
            if self.mx.join(&self.bot(), &room).await.is_ok() {
                self.say(
                    &room,
                    "Asisten ini milik orang lain di server ini, dan hanya melayani pemiliknya.",
                    json!({}),
                )
                .await;
            }
            self.mx.leave(&self.bot(), &room).await;
            return;
        }
        if self.mx.join(&self.bot(), &room).await.is_err() {
            return;
        }
        self.offer_commands(&room).await;
        let first = owner.is_empty();
        let members = self.mx.members(As::Ours(&self.bot()), &room).await;
        let alone = members.iter().filter(|m| **m != self.bot()).count() <= 1;
        self.with(|d| {
            d.settings.owner = who.clone();
            if alone && d.home.is_empty() {
                d.home = room.clone();
            }
        });
        self.save();
        self.changed.notify_waiters();
        if first {
            println!("it belongs to {who} now");
            let hello = format!(
                "Halo {}! Saya asisten Anda, dan saya berjalan di PC ini sendiri.\n\n\
                 Yang bisa saya kerjakan:\n\
                 - membaca chat yang Anda izinkan, lalu mencatat **jadwal, tempat, lomba dan peluang, serta tugas**, dan mengingatkan sebelum waktunya\n\
                 - menjawab pertanyaan, mencari di internet, mencari di chat lama, membaca foto dan dokumen\n\
                 - membuat file Word, Excel, PowerPoint, dan PDF\n\
                 - mengingat hal yang Anda minta (*ingat ya, ...*)\n\n\
                 Dua hal untuk mulai:\n\
                 1. {}\n\
                 2. [Pilih chat mana yang boleh saya baca]({}/#chat).\n\n\
                 Pengingat sudah bisa dipakai sekarang. Coba tulis: *ingatkan besok jam 7 bayar listrik*.",
                self.person(),
                if self.engine.there() {
                    format!("Balas *siapkan*, lalu saya unduh model AI yang cocok untuk laptop ini ({}, sekali saja).", self.engine.how_much())
                } else {
                    format!("Mesin AI-nya belum ada di folder HomeSuite. Jalankan Update.cmd, atau pakai AI online di [halaman Asisten]({}/#model)", page::HERE)
                },
                page::HERE
            );
            self.say(&room, &hello, json!({"text": false})).await;
        } else if !alone {
            self.say(
                &room,
                "Saya ikut membaca. Sebut *asisten* kalau perlu sesuatu.",
                json!({"text": false}),
            )
            .await;
        }
    }

    /// writes in a chat as the assistant; `own` says what it is (the ids of things it speaks of)
    async fn say(&self, room: &str, md: &str, own: Value) -> Option<String> {
        self.put(room, "m.text", md, own).await
    }

    async fn put(&self, room: &str, kind: &str, md: &str, own: Value) -> Option<String> {
        let c = json!({"msgtype": kind, "body": md, "format": "org.matrix.custom.html", "formatted_body": docs::html(md), OWN: own});
        self.mx
            .send(
                &self.bot(),
                room,
                "m.room.message",
                &crate::util::random_token(12),
                c,
                None,
            )
            .await
            .map_err(|e| println!("a message could not be written: {e}"))
            .ok()
    }

    /// the talk in which it tells things by itself
    async fn home(&self) -> Option<String> {
        let (home, owner) = self.with(|d| (d.home.clone(), d.settings.owner.clone()));
        if owner.is_empty() {
            return None;
        }
        if !home.is_empty() {
            let m = self.mx.members(As::Ours(&self.bot()), &home).await;
            if m.contains(&owner) {
                return Some(home);
            }
        }
        let room = match self.mx.chat_with(&self.bot(), &owner).await {
            Some(r) => r,
            None => self
                .mx
                .open_chat(&self.bot(), &owner, "", "", None)
                .await
                .ok()?,
        };
        self.with(|d| d.home = room.clone());
        self.save();
        Some(room)
    }

    /// looks for the model that suits this PC, and says how it goes
    pub(self) async fn find_model(self: Arc<Self>) {
        if !self.engine.there()
            || self
                .choosing
                .lock()
                .unwrap()
                .replace("Memeriksa laptop ini…".into())
                .is_some()
        {
            return;
        }
        let me = self.clone();
        let r = tokio::task::spawn_blocking(move || {
            me.engine.choose(&|s| {
                println!("{s}");
                *me.choosing.lock().unwrap() = Some(s);
            })
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        *self.choosing.lock().unwrap() = None;
        let Some(home) = self.home().await else {
            return;
        };
        match r {
            Ok(id) => {
                let st = self.engine.state();
                let first =
                    self.with(|d| std::mem::replace(&mut d.settings.model, id.clone()).is_empty());
                self.save();
                let speed = st.speeds.get(&id).copied().unwrap_or(0.0);
                // it was measured before, and does not run now
                let on = match st.device.as_str() {
                    "" => String::new(),
                    d => format!(" di {d}"),
                };
                let mut t = format!(
                    "Saya siap. Model: **{}**, {speed:.0} token per detik{on}. Coba tanya: *besok ada apa?*",
                    self.engine.name_of(&id)
                );
                if let Some(p) = self.engine.larger().filter(|_| first) {
                    t.push_str(&format!(
                        "\n\nLaptop ini juga cukup untuk **{}**, yang paling pandai menjawab (unduhan {}). Kecepatannya baru ketahuan setelah dicoba, dan bisa kembali ke yang ini kapan saja: [pilih di sini]({}/#model).",
                        p.name,
                        engine::gb(p.size()),
                        page::HERE
                    ));
                }
                self.say(&home, &t, json!({"text": false})).await;
            }
            Err(e) => {
                println!("no model: {e}");
                self.say(&home, &format!("Model AI-nya belum siap: {e}. Anda bisa mencobanya lagi, atau memakai AI online, di [halaman Asisten]({}/#model).", page::HERE), json!({"text": false})).await;
            }
        }
    }

    /// brings what hears voice messages onto this PC
    pub(self) async fn find_ears(self: Arc<Self>) {
        let pack = engine::ears_here();
        // the small one hears no better than a model that hears by itself
        let own = std::ptr::eq(pack, &engine::EARS[1]) && self.can_hear();
        if !self.ears.there() || self.ears.first_here().is_some() || own {
            return;
        }
        if self
            .choosing
            .lock()
            .unwrap()
            .replace("Mengunduh pendengaran untuk pesan suara…".into())
            .is_some()
        {
            return;
        }
        let e = self.ears.clone();
        let r = tokio::task::spawn_blocking(move || e.fetch(pack.id))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        *self.choosing.lock().unwrap() = None;
        let Some(home) = self.home().await else {
            return;
        };
        let t = match r {
            Ok(()) => {
                "🎤 Pesan suara sekarang bisa saya dengar. Tekan tombol mikrofon, lalu bicara."
                    .into()
            }
            Err(e) => {
                println!("no ears: {e}");
                format!("Pendengaran untuk pesan suara belum terpasang: {e}. Coba lagi dengan membalas *siapkan*.")
            }
        };
        self.say(&home, &t, json!({"text": false})).await;
    }

    /// the model on this PC that is in use
    fn model(&self) -> Option<String> {
        self.with(|d| Some(d.settings.model.clone()).filter(|m| !m.is_empty()))
            .filter(|m| self.engine.has(m))
    }

    // ------------------------------------------------------------------------------- reading the chats
    /// follows all chats of the person, as the bridges do (the chat server is on this PC)
    async fn follow(self: Arc<Self>) {
        let filter = json!({
            "presence": {"types": []}, "account_data": {"types": []},
            "room": {"timeline": {"limit": 60, "types": ["m.room.message", "m.room.name", "m.room.member"]}, "ephemeral": {"types": []}, "account_data": {"types": []},
                     "state": {"types": ["m.room.name", "m.room.member"], "lazy_load_members": true}},
        })
        .to_string();
        loop {
            let owner = self.owner();
            if owner.is_empty() {
                self.changed.notified().await;
                continue;
            }
            // names first: what the chats are called, without their messages
            let since = self.with(|d| d.since.clone());
            let ask = |since: &str, wait: u32| {
                let mut p = format!(
                    "/_matrix/client/v3/sync?filter={}&timeout={wait}",
                    enc(&filter)
                );
                if !since.is_empty() {
                    p.push_str(&format!("&since={}", enc(since)));
                }
                p
            };
            let all = match self
                .mx
                .call(As::Person(&owner), Method::GET, &ask("", 0), None)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    println!("the chats cannot be read: {e}");
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };
            self.take(&owner, &all, false);
            self.learn_names(&owner).await;
            let mut at = if since.is_empty() {
                all["next_batch"].as_str().unwrap_or("").to_string()
            } else {
                since
            };
            while self.owner() == owner {
                match self
                    .mx
                    .call(As::Person(&owner), Method::GET, &ask(&at, 50_000), None)
                    .await
                {
                    Ok(v) => {
                        self.take(&owner, &v, true);
                        self.learn_names(&owner).await;
                        let next = v["next_batch"].as_str().unwrap_or("").to_string();
                        if !next.is_empty() && next != at {
                            at = next;
                            self.with(|d| d.since = at.clone());
                        }
                    }
                    Err(e) if e.status == 400 || e.status == 404 => {
                        // a place it does not know (an older backup): from now on again
                        println!("starting to read anew: {e}");
                        self.with(|d| d.since.clear());
                        break;
                    }
                    Err(_) => tokio::time::sleep(Duration::from_secs(10)).await,
                }
            }
        }
    }

    /// what a sync brought: names, and new messages of the chats that may be read
    fn take(&self, owner: &str, v: &Value, news: bool) {
        let bot = self.bot();
        let now = crate::email::now_ms();
        let person = self.person();
        let mut rooms = self.rooms.lock().unwrap();
        for (id, r) in v["rooms"]["join"].as_object().into_iter().flatten() {
            let room = rooms.entry(id.clone()).or_default();
            // what a chat is called may change later, too: then it is among its messages
            let state = r["state"]["events"].as_array();
            let later = r["timeline"]["events"].as_array();
            for e in state.into_iter().chain(later).flatten() {
                match e["type"].as_str().unwrap_or("") {
                    "m.room.name" => room.name = e["content"]["name"].as_str().unwrap_or("").into(),
                    "m.room.member" if e["content"]["membership"] == "join" => {
                        let who = e["state_key"].as_str().unwrap_or("").to_string();
                        let name = e["content"]["displayname"].as_str().unwrap_or("");
                        room.people.insert(who, name.into());
                    }
                    _ => {}
                }
            }
            for h in r["summary"]["m.heroes"].as_array().into_iter().flatten() {
                if let Some(h) = h.as_str() {
                    room.people.entry(h.into()).or_default();
                }
            }
            for u in room.people.keys() {
                let l = u.trim_start_matches('@');
                if l.starts_with("whatsapp_") {
                    room.net = "WhatsApp";
                } else if l.starts_with("instagram_") {
                    room.net = "Instagram";
                } else if l.starts_with("email_") {
                    room.net = "Email";
                }
                room.talk |= *u == bot;
            }
            for e in r["timeline"]["events"].as_array().into_iter().flatten() {
                let at = e["origin_server_ts"].as_i64().unwrap_or(0);
                if e["type"] == "m.room.message" {
                    room.last = room.last.max(at);
                }
                if !news || room.talk || room.broadcast() || now - at > NEWS {
                    continue;
                }
                let who = e["sender"].as_str().unwrap_or("");
                let called = [
                    person.clone(),
                    room.people.get(owner).cloned().unwrap_or_default(),
                ];
                if let Some(l) = self
                    .line(e, who, owner, &room.people)
                    .map(|l| Line {
                        me: who != owner && names(&e["content"], owner, &called),
                        ..l
                    })
                    .filter(|l| !read::a_code(&l.text))
                {
                    // an edit takes the place of what it changes
                    let of = &e["content"]["m.relates_to"];
                    if of["rel_type"] == "m.replace" {
                        let id = of["event_id"].as_str().unwrap_or("");
                        if let Some(old) = room.fresh.iter_mut().find(|f| f.event == id) {
                            old.text = l.text;
                            old.me |= l.me;
                        }
                        continue;
                    }
                    // the last one who wrote is waited for, or waits
                    room.waits = (who != owner && now - at < 600_000).then(Instant::now);
                    room.fresh.push(l);
                    room.first.get_or_insert_with(Instant::now);
                    room.latest = Some(Instant::now());
                }
            }
        }
        for id in v["rooms"]["leave"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|r| r.0)
        {
            rooms.remove(id);
        }
    }

    /// the people of chats that were not named yet (new ones are told of by address only)
    async fn learn_names(&self, owner: &str) {
        let ids: Vec<String> = self
            .rooms
            .lock()
            .unwrap()
            .iter_mut()
            .filter(|(_, r)| !r.asked && r.people.iter().any(|(u, n)| u != owner && n.is_empty()))
            .map(|(id, r)| {
                r.asked = true;
                id.clone()
            })
            .collect();
        // some at a time: one after the other, a person with hundreds of chats waits long after every start
        use futures_util::StreamExt;
        let ask = |id: String| async move {
            let path = format!("/_matrix/client/v3/rooms/{}/joined_members", enc(&id));
            let r = self
                .mx
                .call(As::Person(owner), Method::GET, &path, None)
                .await;
            (id, r)
        };
        let mut l = futures_util::stream::iter(ids.into_iter().map(ask)).buffer_unordered(6);
        while let Some((id, r)) = l.next().await {
            let Ok(v) = r else { continue };
            if let Some(r) = self.rooms.lock().unwrap().get_mut(&id) {
                for (u, p) in v["joined"].as_object().into_iter().flatten() {
                    let n = p["display_name"].as_str().unwrap_or("");
                    r.people.insert(u.clone(), n.into());
                }
            }
        }
    }

    /// a message as a line of text; nothing for what a bot says
    fn line(
        &self,
        e: &Value,
        who: &str,
        owner: &str,
        people: &BTreeMap<String, String>,
    ) -> Option<Line> {
        let local = who.trim_start_matches('@').split(':').next().unwrap_or("");
        if local.ends_with("bot") || local == BOT || e["type"] != "m.room.message" {
            return None;
        }
        let c = &e["content"];
        let c = if c["m.new_content"].is_object() {
            &c["m.new_content"]
        } else {
            c
        };
        let mut text = text_of(c)?;
        if who == owner {
            text = send::unsigned(&text).to_string();
        }
        // what the sender's app showed of a link
        for p in c["com.beeper.linkpreviews"]
            .as_array()
            .into_iter()
            .flatten()
            .take(2)
        {
            let s = |k: &str| p[k].as_str().unwrap_or("").trim().to_string();
            let about = [s("og:title"), s("og:description")]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(". ");
            if !about.is_empty() {
                text.push_str(&format!("\n(pratinjau: {})", docs::cut(&about, 600)));
            }
        }
        Some(Line {
            at: e["origin_server_ts"].as_i64().unwrap_or(0),
            who: if who == owner {
                "Saya".into()
            } else {
                let n = people.get(who).map_or("", |s| s.as_str());
                let n = n
                    .trim_end_matches(" (WA)")
                    .trim_end_matches(" (IG)")
                    .trim_end_matches(" (Instagram)");
                if n.is_empty() {
                    "Seseorang".into()
                } else {
                    n.into()
                }
            },
            text,
            event: e["event_id"].as_str().unwrap_or("").into(),
            file: talk::file_in(c),
            me: false,
        })
    }

    /// what a chat is called
    fn name_of(&self, room: &str) -> String {
        let rooms = self.rooms.lock().unwrap();
        let Some(r) = rooms.get(room) else {
            return self.with(|d| d.chat(room).name);
        };
        let clean = |n: &str| {
            n.trim_end_matches(" (WA)")
                .trim_end_matches(" (IG)")
                .trim()
                .to_string()
        };
        if !r.name.is_empty() {
            return clean(&r.name);
        }
        let owner = self.with(|d| d.settings.owner.clone());
        let l: Vec<String> = r
            .people
            .iter()
            .filter(|(u, _)| **u != owner && !u.contains("bot:"))
            .map(|(u, n)| {
                if n.is_empty() {
                    u.trim_start_matches('@')
                        .split(':')
                        .next()
                        .unwrap_or("")
                        .to_string()
                } else {
                    clean(n)
                }
            })
            .take(3)
            .collect();
        if l.is_empty() {
            "Chat".into()
        } else {
            l.join(", ")
        }
    }

    /// one chat after the other, whenever nobody waits for an answer
    async fn reader(self: Arc<Self>) {
        let mut looked = Instant::now();
        // (asked before and after work only: looking at the card every few seconds would keep it awake)
        let mut cool = Instant::now()
            .checked_sub(Duration::from_secs(90))
            .unwrap_or(looked);
        let hot = |cool: &mut Instant| {
            let y = crate::laptop::too_hot();
            if y {
                *cool = Instant::now();
            }
            y
        };
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            self.engine.rest();
            // (its model has given its memory back long before: asleep after five minutes, `--sleep-idle-seconds`)
            self.ears.rest();
            if self.engine.busy_talking() || self.choosing.lock().unwrap().is_some() {
                continue;
            }
            let Some(model) = self.model() else { continue };
            // what can wait waits until the laptop is plugged in again, and until its graphics card has cooled down
            if crate::util::on_battery() {
                continue;
            }
            if cool.elapsed() < Duration::from_secs(90) {
                continue;
            }
            if let Some(id) = self.who_wants_one() {
                if hot(&mut cool) {
                    continue;
                }
                self.propose(&model, &id).await;
                continue;
            }
            let Some((id, b)) = self.next() else {
                if looked.elapsed() > ways::PAUSE {
                    looked = Instant::now();
                    if !hot(&mut cool) {
                        self.look_at_ways(&model).await;
                    }
                }
                continue;
            };
            self.note(&model, &id, b).await;
            hot(&mut cool);
        }
    }

    /// the chat whose turn it is, with what is new in it
    fn next(&self) -> Option<(String, Batch)> {
        let mut rooms = self.rooms.lock().unwrap();
        let ids: Vec<String> = rooms
            .iter()
            .filter(|(_, r)| {
                !r.fresh.is_empty()
                    && (r.latest.is_some_and(|t| t.elapsed() > quiet())
                        || r.first.is_some_and(|t| t.elapsed() > LATEST))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            let (may, c, known, owner) = self.with(|d| {
                let mut known: Vec<_> = d
                    .items
                    .iter()
                    .filter(|i| i.open() && i.source.as_ref().is_some_and(|s| s.room == id))
                    .cloned()
                    .collect();
                let n = known.len().saturating_sub(12);
                known.drain(..n);
                (
                    d.may_read(&id),
                    d.chat(&id),
                    known,
                    d.settings.owner.clone(),
                )
            });
            let r = rooms.get_mut(&id)?;
            let n = r.fresh.len().min(25);
            let new: Vec<Line> = r.fresh.drain(..n).collect();
            if r.fresh.is_empty() {
                r.first = None;
            }
            let keep = |r: &mut Room, new: &[Line]| {
                for l in new {
                    r.before.push_back(l.clone());
                    if r.before.len() > 14 {
                        r.before.pop_front();
                    }
                }
            };
            // what is in a picture or behind a link is known only when it was opened
            let opens = self.with(|d| d.settings.opens);
            let closed = opens
                && new
                    .iter()
                    .any(|l| l.file.is_some() || read::link_in(&l.text).is_some());
            // a group in which nobody named the person: nothing of it is noted, so the model is not woken for it either
            let group = r.group(&owner);
            let called = new.iter().any(|l| l.me)
                || new.iter().any(|l| l.who == "Saya") && r.before.iter().any(|l| l.me);
            let theirs = group && !called && known.is_empty() && c.kind != "kerja";
            if !may || theirs || !closed && !read::worth(&new, &c.kind) {
                if may {
                    keep(r, &new);
                }
                continue;
            }
            let b = Batch {
                kind: c.kind,
                client: c.client,
                group,
                now: crate::email::now_ms(),
                known,
                before: r.before.iter().cloned().collect(),
                new: new.clone(),
                ..Batch::default()
            };
            keep(r, &new);
            drop(rooms);
            let b = Batch {
                owner: self.person(),
                chat: self.name_of(&id),
                ..b
            };
            return Some((id, b));
        }
        None
    }

    /// reads some messages of a chat with the model, and notes what is in them
    async fn note(self: &Arc<Self>, model: &str, id: &str, mut b: Batch) {
        self.engine.reading.store(false, Ordering::SeqCst);
        if self.with(|d| d.settings.opens) {
            if !self.open_files(model, id, &mut b).await {
                return self.later(id, b, "stopped");
            }
            // what was found in them is known from now on
            if let Some(r) = self.rooms.lock().unwrap().get_mut(id) {
                for l in &b.new {
                    if let Some(o) = r.before.iter_mut().find(|o| o.event == l.event) {
                        *o = l.clone();
                    }
                }
            }
            if !read::worth(&b.new, &b.kind) {
                return;
            }
        }
        let (e, words, m) = (self.engine.clone(), read::ask(&b), model.to_string());
        let r = tokio::task::spawn_blocking(move || {
            let mind = e.ready(&m)?;
            llm::fill(&mind, words, "catatan", read::FORM, 1500, &e.reading)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let v = match r {
            Ok((v, _)) => v,
            Err(why) => {
                return self.later(id, b, &why);
            }
        };
        if let Some(r) = self.rooms.lock().unwrap().get_mut(id) {
            r.tries = 0;
        }
        let (found, work) = read::answer(&b, &v);
        let now = crate::email::now_ms();
        let mut done = vec![];
        self.with(|d| {
            for f in found {
                let l = &b.new[f.lines[0]];
                let src = Source {
                    room: id.into(),
                    event: l.event.clone(),
                    chat: b.chat.clone(),
                    who: l.who.clone(),
                    text: f
                        .lines
                        .iter()
                        .map(|i| b.new[*i].text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                        .chars()
                        .take(300)
                        .collect(),
                    at: l.at,
                };
                let client = if b.kind == "kerja" && b.client.is_empty() {
                    &b.chat
                } else {
                    &b.client
                };
                done.extend(d.put(f, src, client, now));
            }
            if b.kind == "kerja" && !work.is_empty() {
                let client = if b.client.is_empty() {
                    b.chat.clone()
                } else {
                    b.client.clone()
                };
                let day = crate::util::date_of(At::ms(b.new[0].at).day);
                d.add_work(client, day, work, id.into());
            }
        });
        self.save();
        if !done.is_empty() {
            self.tell(done).await;
        }
    }

    /// messages that could not be read: once more after a while, or given up after some tries
    fn later(&self, id: &str, b: Batch, why: &str) {
        let mut rooms = self.rooms.lock().unwrap();
        if let Some(r) = rooms.get_mut(id) {
            r.tries += u8::from(why != "stopped");
            if r.tries < 4 {
                for l in &b.new {
                    r.before.retain(|o| o.event != l.event);
                }
                r.fresh.splice(0..0, b.new);
                r.first.get_or_insert_with(Instant::now);
                return;
            }
            r.tries = 0;
        }
        println!("a chat could not be read: {why}");
    }

    /// says what was noted, without a sound
    async fn tell(&self, done: Vec<Change>) {
        let today = At::now().day;
        let (tells, lines, ids) = self.with(|d| {
            let mut lines = vec![];
            let mut ids = vec![];
            for c in &done {
                let (mark, id) = match c {
                    Change::Added(id) => ("Dicatat", id),
                    Change::Changed(id) => ("Diperbarui", id),
                    Change::Cancelled(id) => ("Dibatalkan", id),
                };
                let Some(i) = d.items.iter().find(|i| i.id == *id) else {
                    continue;
                };
                let kind = match i.kind {
                    Kind::Plan => "Jadwal",
                    Kind::Place => "Tempat",
                    Kind::Chance => "Peluang",
                    Kind::Task => "Tugas",
                };
                let from = i.source.as_ref().map_or(String::new(), |s| {
                    format!(" — dari [{}]({})", s.chat, link(&s.room, &s.event))
                });
                lines.push(format!(
                    "{mark} · {kind}: **{}**{from}",
                    i.human(today).replace('*', "")
                ));
                ids.push(id.clone());
            }
            (d.settings.tells, lines, ids)
        });
        if !tells || lines.is_empty() {
            return;
        }
        let Some(home) = self.home().await else {
            return;
        };
        let md = if lines.len() == 1 {
            lines[0].clone()
        } else {
            lines
                .iter()
                .map(|l| format!("- {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        self.put(&home, "m.notice", &md, json!({"items": ids, "text": false}))
            .await;
    }

    // --------------------------------------------------------------------------- reminders and mornings
    async fn clock(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            if self.owner().is_empty() {
                continue;
            }
            let now = At::now();
            let due = self.with(|d| d.reminders(now));
            if !due.is_empty() {
                self.save();
                if let Some(home) = self.home().await {
                    for (i, say) in due {
                        let from = i.source.as_ref().map_or(String::new(), |s| {
                            format!("\n\nDari [{}]({})", s.chat, link(&s.room, &s.event))
                        });
                        let note = if i.note.is_empty() {
                            String::new()
                        } else {
                            format!("\n\n{}", i.note)
                        };
                        self.say(
                            &home,
                            &(if i.exact {
                                format!("⏰ **{}**{note}{from}", i.title.replace('*', ""))
                            } else {
                                format!(
                                    "⏰ {say}: **{}**{note}{from}",
                                    i.human(now.day).replace('*', "")
                                )
                            }),
                            json!({"items": [i.id], "text": false}),
                        )
                        .await;
                    }
                }
            }
            let today = crate::util::date_of(now.day);
            let morning = self.with(|d| {
                let at = dates::minutes(&d.settings.morning)?;
                (d.morning != today && (at..at + 240).contains(&now.min)).then(|| {
                    d.morning = today.clone();
                    morning(d, now.day)
                })
            });
            if let Some(text) = morning {
                self.save();
                let l = self.laptop.clone();
                let more = tokio::task::spawn_blocking(move || l.news())
                    .await
                    .ok()
                    .flatten()
                    .map(|n| format!("**Laptop**\n- {n}. [Lihat]({}/#laptop)", page::HERE));
                let wait = self.who_waits().await;
                let text = match (text, wait) {
                    (Some(t), Some(w)) => Some(format!("{}\n\n{w}", t.trim_end())),
                    (t, w) => t.or(w),
                };
                let text = match (text, more) {
                    (Some(t), Some(m)) => Some(format!("{}\n\n{m}", t.trim_end())),
                    (t, m) => t.or(m),
                };
                if let (Some(text), Some(home)) = (text, self.home().await) {
                    let hello = format!(
                        "Selamat pagi, {}. {}.\n\n{text}",
                        self.person(),
                        dates::long(now.day)
                    );
                    self.say(&home, &hello, json!({})).await;
                }
            }
        }
    }
}

/// a message in the chat page's own way (matrix.to links open inside)
pub fn link(room: &str, event: &str) -> String {
    if event.is_empty() {
        format!("https://matrix.to/#/{room}")
    } else {
        format!("https://matrix.to/#/{room}/{event}")
    }
}

/// what the day brings; nothing if it brings nothing
fn morning(d: &Data, today: i64) -> Option<String> {
    let list = |l: Vec<&lists::Item>| {
        l.iter()
            .map(|i| format!("- {}\n", i.human(today).replace('*', "")))
            .collect::<String>()
    };
    let mut out = String::new();
    let of = |from: i64, to: i64, kinds: &[Kind]| -> Vec<&lists::Item> {
        d.between(from, to)
            .into_iter()
            .filter(|i| kinds.contains(&i.kind))
            .collect()
    };
    for (head, l) in [
        ("Hari ini", of(today, today, &[Kind::Plan])),
        ("Besok", of(today + 1, today + 1, &[Kind::Plan])),
    ] {
        // the day is in the heading
        let l: String = l
            .iter()
            .map(|i| {
                let time = if i.time.is_empty() {
                    String::new()
                } else {
                    format!("{} ", i.time.replace(':', "."))
                };
                let place = if i.place.is_empty()
                    || i.title.to_lowercase().contains(&i.place.to_lowercase())
                {
                    String::new()
                } else {
                    format!(" · {}", i.place)
                };
                format!("- {time}{}{place}\n", i.title)
            })
            .collect();
        if !l.is_empty() {
            out.push_str(&format!("**{head}**\n{l}\n"));
        }
    }
    let near = of(today, today + 3, &[Kind::Task, Kind::Chance]);
    if !near.is_empty() {
        out.push_str(&format!("**Batas waktu dekat**\n{}\n", list(near)));
    }
    let late: Vec<&lists::Item> = d
        .items
        .iter()
        .filter(|i| {
            i.open()
                && i.kind == Kind::Task
                && i.day().is_some_and(|d| (today - 14..today).contains(&d))
        })
        .collect();
    if !late.is_empty() {
        out.push_str(&format!(
            "**Lewat batas, belum ditandai selesai**\n{}\n",
            list(late)
        ));
    }
    let y = crate::util::date_of(today - 1);
    let work: String = d
        .work
        .iter()
        .filter(|w| w.day == y && w.state.is_empty())
        .map(|w| format!("- **{}**: {}\n", w.client, w.text))
        .collect();
    if !work.is_empty() {
        out.push_str(&format!("**Kemarin di pekerjaan**\n{work}"));
    }
    (!out.trim().is_empty()).then(|| out.trim_end().to_string())
}

/// a message's words: what was written, and a word for what is not text
fn text_of(c: &Value) -> Option<String> {
    let body = c["body"].as_str().unwrap_or("");
    // the quoted message in front of an answer
    let body = if body.starts_with("> <") {
        body.split_once("\n\n").map_or(body, |x| x.1)
    } else {
        body
    };
    let named = c["filename"].as_str().is_some_and(|f| f != body);
    let words = |kind: &str| {
        if named && !body.is_empty() {
            format!("[{kind}] {body}")
        } else {
            format!("[{kind}]")
        }
    };
    let t = match c["msgtype"].as_str().unwrap_or("") {
        "m.text" | "m.emote" => body.to_string(),
        "m.image" => words("foto"),
        "m.video" => words("video"),
        "m.audio" => "[pesan suara]".into(),
        "m.file" => format!(
            "[file {}]{}",
            c["filename"].as_str().unwrap_or(body),
            if named {
                format!(" {body}")
            } else {
                String::new()
            }
        ),
        "m.location" => format!("[lokasi] {body}"),
        _ => return None,
    };
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::lists::Work;
    use super::*;

    #[test]
    fn groups_mentions_and_broadcasts() {
        let room = |l: &[&str]| Room {
            people: l.iter().map(|u| (u.to_string(), String::new())).collect(),
            ..Room::default()
        };
        let me = "@dedy:home.lan";
        assert!(!room(&[me, "@whatsapp_62811:home.lan", "@whatsappbot:home.lan"]).group(me));
        assert!(!room(&[me, "@rina:home.lan"]).group(me));
        assert!(room(&[
            me,
            "@whatsapp_62811:home.lan",
            "@whatsapp_62812:home.lan",
            "@whatsappbot:home.lan"
        ])
        .group(me));
        assert!(
            a_broadcast("WhatsApp Status Broadcast") && a_broadcast("Keluarga Broadcast List (WA)")
        );
        assert!(!a_broadcast("Tim Broadcasting UI"));
        let called = ["Dedy".to_string(), "Dedy Van Hauten".to_string()];
        let says = |c: Value| names(&c, me, &called);
        assert!(says(
            json!({"body": "tolong ya", "m.mentions": {"user_ids": [me]}})
        ));
        assert!(says(json!({"body": "@Dedy Van Hauten besok bisa?"})));
        assert!(
            !says(json!({"body": "besok Dedy bisa?"}))
                && !says(json!({"body": "@dedyan besok bisa?"}))
        );
        assert!(!says(
            json!({"body": "@all rapat", "m.mentions": {"room": true}})
        ));
    }

    #[test]
    fn a_morning() {
        let mut d = Data::default();
        let today = dates::day_of("2026-12-28").unwrap();
        assert_eq!(morning(&d, today), None);
        for (k, t, date, time, due) in [
            (
                Kind::Plan,
                "Rapat dengan Pak Andi",
                "2026-12-28",
                "10:00",
                "",
            ),
            (Kind::Plan, "Makan malam", "2026-12-29", "19:00", ""),
            (Kind::Task, "Mockup booking", "", "", "2026-12-30"),
            (Kind::Task, "Kirim invoice", "", "", "2026-12-26"),
            (Kind::Place, "Kafe di Lembang", "", "", ""),
        ] {
            d.items.push(lists::Item {
                kind: k,
                title: t.into(),
                date: date.into(),
                time: time.into(),
                due: due.into(),
                ..Default::default()
            });
        }
        d.work.push(Work {
            client: "JnJ".into(),
            day: "2026-12-27".into(),
            text: "Harga disetujui.".into(),
            ..Default::default()
        });
        let m = morning(&d, today).unwrap();
        assert_eq!(m, "**Hari ini**\n- 10.00 Rapat dengan Pak Andi\n\n**Besok**\n- 19.00 Makan malam\n\n**Batas waktu dekat**\n- Mockup booking · batas Rab 30 Des (lusa)\n\n**Lewat batas, belum ditandai selesai**\n- Kirim invoice · batas Sab 26 Des (2 hari yang lalu)\n\n**Kemarin di pekerjaan**\n- **JnJ**: Harga disetujui.");
    }

    #[test]
    fn words_of_a_message() {
        let t = |v: Value| text_of(&v);
        assert_eq!(
            t(json!({"msgtype": "m.text", "body": "> <@a:b> lama\n\nbaru"})).as_deref(),
            Some("baru")
        );
        assert_eq!(
            t(json!({"msgtype": "m.image", "body": "kafe ini", "filename": "a.jpg"})).as_deref(),
            Some("[foto] kafe ini")
        );
        assert_eq!(
            t(json!({"msgtype": "m.image", "body": "a.jpg"})).as_deref(),
            Some("[foto]")
        );
        assert_eq!(
            t(json!({"msgtype": "m.file", "body": "x.pdf"})).as_deref(),
            Some("[file x.pdf]")
        );
        assert_eq!(t(json!({"msgtype": "m.notice", "body": "x"})), None);
    }
}
