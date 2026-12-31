//! The chat server of the light version: what gomuks (the chat page), the WhatsApp and Instagram bridges, the email part
//! and the assistant need of a Matrix homeserver, for the people on this PC, and no more. No federation, no presence, no
//! room history to resolve: one list of events with numbers, in one SQLite file (store.rs).
//!
//! It is a process of its own (HomeSuite-Server --chat).
mod api;
mod hand;
mod import;
mod store;
mod sync;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use regex_lite::Regex;
use tokio::sync::watch;

use store::Store;

/// the folder in data\chat, and in backups
pub const DIR: &str = "simpan";

/// A program that speaks for users of its own: a bridge, the email part, the assistant (chat\appservices\*.yaml)
pub struct Helper {
    pub id: String,
    /// where it takes events; empty: nowhere
    pub url: String,
    as_token: String,
    pub hs_token: String,
    /// its own user
    pub bot: String,
    /// its users: (which, only its own)
    users: Vec<(Regex, bool)>,
    pub ephemeral: bool,
}

impl Helper {
    /// the few lines that such a file has, whoever wrote it
    fn read(file: &Path, server: &str) -> Option<Helper> {
        let t = std::fs::read_to_string(file).ok()?;
        let clean = |v: &str| {
            let v = v.trim();
            match (v.strip_prefix('\''), v.strip_prefix('"')) {
                (Some(x), _) => x.trim_end_matches('\'').replace("''", "'"),
                (_, Some(x)) => serde_json::from_str(v).unwrap_or(x.trim_end_matches('"').into()),
                _ => v.to_string(),
            }
        };
        let top = |k: &str| {
            t.lines()
                .find_map(|l| l.strip_prefix(k)?.strip_prefix(':'))
                .map(clean)
                .unwrap_or_default()
        };
        // the list of users stands under namespaces: users:, each with regex: and exclusive: in either order
        let mut users: Vec<(Option<Regex>, bool)> = vec![];
        let mut here = false;
        for l in t
            .lines()
            .skip_while(|l| !l.starts_with("namespaces:"))
            .skip(1)
        {
            if !l.starts_with([' ', '-']) && !l.is_empty() {
                break;
            }
            let s = l.trim();
            if matches!(s, "users:" | "aliases:" | "rooms:") {
                here = s == "users:";
                continue;
            }
            if !here {
                continue;
            }
            if s.starts_with('-') {
                users.push((None, false));
            }
            let (Some((k, v)), Some(u)) = (
                s.trim_start_matches(['-', ' ']).split_once(':'),
                users.last_mut(),
            ) else {
                continue;
            };
            match k {
                "regex" => u.0 = Regex::new(&clean(v)).ok(),
                "exclusive" => u.1 = v.trim() == "true",
                _ => {}
            }
        }
        let (as_token, hs_token) = (top("as_token"), top("hs_token"));
        if as_token.len() < 16 {
            return None;
        }
        Some(Helper {
            id: top("id"),
            url: top("url").trim_end_matches('/').into(),
            as_token,
            hs_token,
            bot: format!("@{}:{server}", top("sender_localpart")),
            users: users
                .into_iter()
                .filter_map(|(r, x)| Some((r?, x)))
                .collect(),
            ephemeral: top("receive_ephemeral") == "true",
        })
    }

    pub fn may_be(&self, user: &str) -> bool {
        user == self.bot || self.users.iter().any(|(r, _)| r.is_match(user))
    }

    /// one of its own users, nobody else's
    pub fn owns(&self, user: &str) -> bool {
        user == self.bot || self.users.iter().any(|(r, x)| *x && r.is_match(user))
    }
}

pub struct Chat {
    pub st: Mutex<Store>,
    pub server: String,
    helpers: Vec<Arc<Helper>>,
    /// the last number: whoever waits for news wakes up
    news: watch::Sender<i64>,
    typing: Mutex<sync::Typing>,
    /// who gave wrong passwords: how many, since when
    wrong: Mutex<HashMap<String, (u32, Instant)>>,
    /// the word with which someone may open an account here; None: nobody may
    invite: Option<String>,
    largest: u64,
}

impl Chat {
    /// tells everybody that something happened
    pub fn tell(&self, seq: i64) {
        self.news.send_if_modified(|n| {
            let more = seq > *n;
            *n = seq.max(*n);
            more
        });
    }
}

/// HomeSuite-Server --chat <data\chat> <port> <the largest file in MB> [the word for new accounts]
pub fn main(args: &[String]) -> i32 {
    let (Some(dir), Some(port), Some(mb)) = (
        args.first(),
        args.get(1).and_then(|p| p.parse::<u16>().ok()),
        args.get(2).and_then(|p| p.parse::<u64>().ok()),
    ) else {
        eprintln!("--chat <chat folder> <port> <MB>");
        return 2;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let word = std::env::var("HOMESUITE_CHAT_WORD")
        .ok()
        .filter(|w| !w.is_empty());
    match rt.block_on(serve(PathBuf::from(dir), port, mb, word)) {
        Ok(()) => 0,
        Err(e) => {
            println!("{e}");
            1
        }
    }
}

fn open(dir: &Path, mb: u64, word: Option<String>) -> Result<Arc<Chat>, String> {
    let server = std::fs::read_to_string(dir.join("server_name.txt"))
        .map_err(|e| format!("server_name.txt: {e}"))?
        .trim()
        .to_string();
    let mut st = Store::open(&dir.join(DIR), &server).map_err(|e| e.2)?;
    if st.meta("begun").map_err(|e| e.2)?.is_none() {
        if let Err(e) = import::from_before(&mut st, dir) {
            return Err(format!(
                "the chats of the other version could not be taken over: {}",
                e.2
            ));
        }
    }
    let mut helpers = vec![];
    for f in std::fs::read_dir(dir.join("appservices"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if f.path().extension().is_some_and(|e| e == "yaml") {
            match Helper::read(&f.path(), &server) {
                Some(h) => helpers.push(Arc::new(h)),
                None => println!("{} is no registration", f.path().display()),
            }
        }
    }
    let seq = st.seq;
    let chat = Arc::new(Chat {
        st: Mutex::new(st),
        server,
        helpers,
        news: watch::channel(seq).0,
        typing: Mutex::default(),
        wrong: Mutex::default(),
        invite: word,
        largest: mb << 20,
    });
    for h in &chat.helpers {
        let bot = h.bot.clone();
        chat.write(|s| s.new_user(&bot, None, false))
            .map_err(|e| e.2)?;
    }
    Ok(chat)
}

async fn serve(dir: PathBuf, port: u16, mb: u64, word: Option<String>) -> Result<(), String> {
    let chat = open(&dir, mb, word)?;
    for h in chat.helpers.iter().filter(|h| !h.url.is_empty()) {
        tokio::spawn(hand::on(chat.clone(), h.clone()));
    }
    let c = chat.clone();
    crate::web::listen(
        ([127, 0, 0, 1], port).into(),
        None,
        Arc::new(move |req, _| {
            let c = c.clone();
            Box::pin(async move { api::answer(c, req).await })
        }),
        None,
    )
    .await
    .map_err(|e| format!("port {port}: {e}"))?;
    println!("chats on port {port}");
    loop {
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        let _ = chat
            .st
            .lock()
            .unwrap()
            .db
            .execute_batch("PRAGMA optimize; PRAGMA wal_checkpoint(PASSIVE);");
    }
}

#[cfg(test)]
mod tests;
