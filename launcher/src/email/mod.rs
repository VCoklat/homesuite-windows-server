//! Email in Chat: a mail that arrives in a Gmail, Yahoo or other IMAP inbox becomes a message, one
//! chat per sender, and what is written in that chat goes back as an answer.
//!
//! It is a process of its own (HomeSuite-Server --email), so a mail that trips it stops nothing else.
//! The mail server says when something arrives (IMAP IDLE). A mail counts as brought only once the
//! chat server has it, and its event is named after the mail's number: nothing is lost while the PC is
//! off, and nothing comes twice. Files and the original look stay on the mail server until opened.
mod imap;
mod mail;
pub mod matrix;
mod net;
mod pages;
mod smtp;
pub mod state;
pub mod text;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot, Notify};

use imap::{Error, Fetched, Imap};
use mail::{one_line, topic, Address, Content, Head, Part};
use matrix::{As, Matrix, MxError, TAG};
use state::{About, Account, Outgoing, Room, State, Unseen};
use text::{escape, Line, Text};

/// what the chat page turns into its own address (build/gomuks/patch_gomuks.py): a message cannot
/// know by which name the person opened HomeSuite
pub const HERE: &str = "https://homesuite.invalid";
/// the mail's data in its event
const ABOUT: &str = "com.homesuite.email";
/// a message can be taken back this long before it goes out as mail
const GRACE: i64 = 8_000;
/// how much of a text part is fetched for the chat
const PREVIEW: usize = 300_000;

pub enum Job {
    /// something was read in the chat: mark it on the mail server
    Seen,
    /// a mail's header and parts, for its page
    Open(At, oneshot::Sender<Result<(Head, Content), String>>),
    /// one part of a mail, up to so many bytes
    Part(At, String, usize, oneshot::Sender<Result<Vec<u8>, String>>),
    /// a mail that was sent: into the folder of sent mail, unless the server put it there itself
    Sent { mail: Vec<u8>, id: String },
}

impl Job {
    fn fail(self, why: &str) {
        match self {
            Job::Open(_, tx) => drop(tx.send(Err(why.into()))),
            Job::Part(.., tx) => drop(tx.send(Err(why.into()))),
            _ => {}
        }
    }

    fn waited_for(&self) -> bool {
        matches!(self, Job::Open(..) | Job::Part(..))
    }
}

/// where a mail is
#[derive(Clone, Debug)]
pub struct At {
    pub validity: u64,
    pub uid: u32,
    /// its Message-ID: finds it again after it was moved
    pub id: String,
}

/// the password can only be read where it was written down
const ELSEWHERE: &str = "the password is locked to another PC";

enum Fail {
    Login(String),
    Net(String),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::Net(e.to_string())
    }
}

pub struct Post {
    mx: Matrix,
    hs_token: String,
    file: PathBuf,
    key: Vec<u8>,
    st: Mutex<State>,
    jobs: Mutex<HashMap<String, mpsc::UnboundedSender<Job>>>,
    /// sign-in pages that were asked for: whose, until when
    logins: Mutex<HashMap<String, (String, Instant)>>,
    /// the mails opened last
    open: Mutex<VecDeque<(String, Arc<pages::Mail>)>>,
    out: Notify,
    making: tokio::sync::Mutex<()>,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// d•••@gmail.com, for the log
fn masked(email: &str) -> String {
    match email.split_once('@') {
        Some((l, d)) => format!("{}***@{d}", l.chars().take(1).collect::<String>()),
        None => "***".into(),
    }
}

/// one chat per address; "news+k3x9@toko.id" is news@toko.id
fn room_key(owner: &str, address: &str) -> String {
    let a = address.to_lowercase();
    let a = match a.split_once('@') {
        Some((l, d)) => {
            let l = l.split('+').next().filter(|l| !l.is_empty()).unwrap_or(l);
            format!("{l}@{d}")
        }
        None => a,
    };
    format!("{owner} {a}")
}

/// the words two names begin with
fn shared(a: &str, b: &str) -> String {
    a.split_whitespace()
        .zip(b.split_whitespace())
        .take_while(|(x, y)| x.to_lowercase() == y.to_lowercase())
        .map(|(x, _)| x)
        .collect::<Vec<_>>()
        .join(" ")
}

/// HomeSuite-Server --email <data\chat> <port> <the chat server's port>
pub fn main(args: &[String]) -> i32 {
    let (Some(dir), Some(port), Some(hs)) = (
        args.first(),
        args.get(1).and_then(|p| p.parse::<u16>().ok()),
        args.get(2).and_then(|p| p.parse::<u16>().ok()),
    ) else {
        eprintln!("--email <chat folder> <port> <chat server port>");
        return 2;
    };
    // the room of a large file goes back to the system as soon as it was sent on (Windows does so)
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    match rt.block_on(serve(Path::new(dir), port, hs)) {
        Ok(()) => 0,
        Err(e) => {
            println!("{e}");
            1
        }
    }
}

/// a page's words, line by line
pub fn plain_text(html: &str, most: usize) -> String {
    text::from_html(html, most, true)
        .lines
        .iter()
        .map(|l| l.plain.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// a value in one of the chat server's registration files
pub fn token(file: &Path, key: &str) -> Option<String> {
    std::fs::read_to_string(file)
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .map(|v| v.trim().trim_matches('"').to_string())
        .filter(|v| !v.is_empty())
}

async fn serve(dir: &Path, port: u16, hs: u16) -> Result<(), String> {
    let server = std::fs::read_to_string(dir.join("server_name.txt"))
        .map_err(|e| format!("server_name.txt: {e}"))?;
    let reg = dir.join("appservices/email.yaml");
    let own = token(&reg, "as_token").ok_or("email.yaml has no as_token")?;
    let hs_token = token(&reg, "hs_token").ok_or("email.yaml has no hs_token")?;
    let puppet = token(&dir.join("appservices/doublepuppet.yaml"), "as_token").unwrap_or_default();
    let dir = dir.join("email");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("email.json");
    let key = crate::util::secret_file(&dir.join("link-key.txt"), 32).into_bytes();
    let mut st = State::load(&file);
    if st.lock_again() {
        st.save(&file);
    }
    let post = Arc::new(Post {
        mx: Matrix::new(hs, server.trim().to_string(), own, puppet),
        hs_token,
        st: Mutex::new(st),
        file,
        key,
        jobs: Default::default(),
        logins: Default::default(),
        open: Default::default(),
        out: Notify::new(),
        making: Default::default(),
    });
    let p = post.clone();
    crate::web::listen(
        ([127, 0, 0, 1], port).into(),
        None,
        Arc::new(move |req, ctx| {
            let p = p.clone();
            Box::pin(async move { pages::answer(p, req, ctx).await })
        }),
        None,
    )
    .await
    .map_err(|e| format!("port {port}: {e}"))?;
    let bot = post.mx.bot();
    if let Err(e) = post.mx.register(&bot).await {
        return Err(format!("the chat server does not take the email bot: {e}"));
    }
    let _ = post.mx.set_name(&bot, "Bot Email").await;
    let ids: Vec<String> = post.with(|s| s.accounts.keys().cloned().collect());
    println!("ready: {} mail accounts", ids.len());
    for id in ids {
        post.start(&id);
    }
    post.send_mail().await;
    Ok(())
}

impl Post {
    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.st.lock().unwrap())
    }

    fn save(&self) {
        self.st.lock().unwrap().save(&self.file);
    }

    fn account(&self, id: &str) -> Option<Account> {
        self.with(|s| s.accounts.get(id).cloned())
    }

    fn job(&self, account: &str, job: Job) {
        let tx = self.jobs.lock().unwrap().get(account).cloned();
        match tx {
            Some(tx) => {
                if let Err(e) = tx.send(job) {
                    e.0.fail("Akun email ini sedang diputus.");
                }
            }
            None => job.fail("Akun email ini sudah tidak tersambung di HomeSuite."),
        }
    }

    /// (re)starts looking after an account; the one before it stops
    fn start(self: &Arc<Self>, id: &str) {
        let (tx, rx) = mpsc::unbounded_channel();
        self.jobs.lock().unwrap().insert(id.to_string(), tx);
        let me = self.clone();
        let id = id.to_string();
        tokio::spawn(async move { me.look_after(id, rx).await });
    }

    fn stop(&self, id: &str) {
        self.jobs.lock().unwrap().remove(id);
    }

    // --------------------------------------------------------------------------------- one inbox
    async fn look_after(self: Arc<Self>, id: String, mut jobs: mpsc::UnboundedReceiver<Job>) {
        let mut waiting: VecDeque<Job> = VecDeque::new();
        let mut pause = 5;
        let mut said = String::new();
        loop {
            let Some(a) = self.account(&id) else { return };
            let start = Instant::now();
            let mut shut = false;
            let why = match self.session(&a, &mut jobs, &mut waiting).await {
                Ok(()) => return,
                Err(Fail::Login(why)) => {
                    shut = true;
                    println!("{}: sign-in refused: {why}", masked(&a.email));
                    self.refused(&a, &why).await;
                    pause = 3600;
                    "Server email menolak sandinya. Kirim login ke @emailbot untuk menyambungkan ulang.".to_string()
                }
                Err(Fail::Net(why)) => {
                    // the same trouble is told once
                    if said != why {
                        println!("{}: {why}; trying again", masked(&a.email));
                        said = why;
                    }
                    pause = if start.elapsed() > Duration::from_secs(120) {
                        5
                    } else {
                        (pause * 2).min(120)
                    };
                    "Server email sedang tidak terjangkau. Coba lagi sebentar lagi.".to_string()
                }
            };
            for j in std::mem::take(&mut waiting) {
                if j.waited_for() {
                    j.fail(&why);
                } else {
                    waiting.push_back(j);
                }
            }
            let until = tokio::time::Instant::now() + Duration::from_secs(pause);
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(until) => break,
                    j = jobs.recv() => match j {
                        None => return,
                        // a password that was refused is not tried again and again
                        Some(j) if shut && j.waited_for() => j.fail(&why),
                        Some(j) => {
                            let now = j.waited_for();
                            waiting.push_back(j);
                            if now {
                                break;
                            }
                        }
                    },
                }
            }
        }
    }

    /// one connection to a mail server, until it breaks (Ok: the account is gone)
    async fn session(
        &self,
        a: &Account,
        jobs: &mut mpsc::UnboundedReceiver<Job>,
        waiting: &mut VecDeque<Job>,
    ) -> Result<(), Fail> {
        let pass = state::unlock(&a.secret).ok_or_else(|| Fail::Login(ELSEWHERE.into()))?;
        let mut imap = Imap::connect(&a.imap.0, a.imap.1, &a.email, &pass)
            .await
            .map_err(|e| match e {
                Error::No(w) => Fail::Login(w),
                Error::Net(w) => Fail::Net(w),
            })?;
        if a.refused.is_some() {
            self.with(|s| {
                if let Some(a) = s.accounts.get_mut(&a.id) {
                    a.refused = None;
                }
            });
            self.save();
        }
        println!("{}: connected", masked(&a.email));
        self.arrive(&mut imap, a).await?;
        self.mark_seen(&mut imap, &a.id).await?;
        loop {
            while let Ok(j) = jobs.try_recv() {
                waiting.push_back(j);
            }
            let mut look = false;
            while let Some(j) = waiting.pop_front() {
                look |= self.work(&mut imap, a, j).await?;
            }
            if look {
                self.arrive(&mut imap, a).await?;
            }
            imap.idle().await?;
            let until = tokio::time::Instant::now() + imap.patience();
            let mut end = false;
            while !imap.has_news() {
                tokio::select! {
                    r = imap.wait() => {
                        r?;
                        imap.heard().await?;
                    }
                    j = jobs.recv() => {
                        match j {
                            Some(j) => waiting.push_back(j),
                            None => end = true,
                        }
                        break;
                    }
                    _ = tokio::time::sleep_until(until) => break,
                }
            }
            let news = imap.done().await?;
            if end {
                imap.logout().await;
                return Ok(());
            }
            if news {
                self.arrive(&mut imap, a).await?;
            }
            self.read_elsewhere(&mut imap, &a.id).await?;
        }
    }

    /// brings what is new in the inbox
    async fn arrive(&self, imap: &mut Imap, a: &Account) -> Result<(), Fail> {
        let sel = imap.inbox().await?;
        let Some(a) = self.account(&a.id) else {
            return Ok(());
        };
        let fresh = a.uidvalidity != sel.uidvalidity;
        let mut quiet = false;
        let mut uids: Vec<u32> = vec![];
        if fresh || a.days.is_some() {
            // a new account, or a server that numbered its mails anew
            let since = match a.days {
                Some(0) => None,
                Some(d) => Some(now_ms() / 1000 - i64::from(d) * 86_400),
                None => Some(a.last_time),
            };
            quiet = a.days.is_some();
            if let Some(t) = since {
                let found = imap.search(&format!("SINCE {}", imap_date(t))).await?;
                uids = found[found.len().saturating_sub(300)..].to_vec();
            }
            if a.days.is_none() && !uids.is_empty() {
                let list = uid_list(&uids);
                uids = imap
                    .fetch(&list, "(UID INTERNALDATE)")
                    .await?
                    .iter()
                    .filter(|f| arrived(f).is_some_and(|t| t > a.last_time))
                    .filter_map(|f| f.uid())
                    .collect();
            }
        } else {
            let from = a.last_uid + 1;
            uids.extend(
                imap.fetch(&format!("{from}:*"), "(UID)")
                    .await?
                    .iter()
                    .filter_map(|f| f.uid())
                    .filter(|&u| u >= from),
            );
        }
        if !uids.is_empty() {
            println!("{}: {} new", masked(&a.email), uids.len());
        }
        for part in uids.chunks(10) {
            let what = "(UID FLAGS INTERNALDATE BODYSTRUCTURE BODY.PEEK[HEADER])";
            let got = imap.fetch(&uid_list(part), what).await?;
            let mut newest = 0;
            for f in &got {
                self.bring(imap, &a, sel.uidvalidity, f, quiet).await?;
                newest = newest.max(arrived(f).unwrap_or(0));
            }
            self.with(|s| {
                if let Some(a) = s.accounts.get_mut(&a.id) {
                    if !fresh && !quiet {
                        a.last_uid = a.last_uid.max(*part.last().unwrap());
                    }
                    a.last_time = a.last_time.max(newest);
                }
            });
            self.save();
        }
        if fresh || quiet {
            self.with(|s| {
                if let Some(a) = s.accounts.get_mut(&a.id) {
                    a.uidvalidity = sel.uidvalidity;
                    a.last_uid = (sel.uidnext.max(1) - 1) as u32;
                    a.last_uid = a.last_uid.max(uids.last().copied().unwrap_or(0));
                    a.last_time = a.last_time.max(now_ms() / 1000 - 60);
                    a.days = None;
                }
            });
            self.save();
        }
        Ok(())
    }

    /// one mail into its sender's chat
    async fn bring(
        &self,
        imap: &mut Imap,
        a: &Account,
        validity: u64,
        f: &Fetched,
        quiet: bool,
    ) -> Result<(), Fail> {
        let uid = f.uid().unwrap_or(0);
        let head = Head::read(f.bytes("BODY[HEADER]").unwrap_or(b""));
        let content = Content::read(f.get("BODYSTRUCTURE"));
        let parts = content.body();
        let mut text = Text::default();
        if !parts.is_empty() {
            let what: Vec<String> = parts
                .iter()
                .map(|p| format!("BODY.PEEK[{}]<0.{PREVIEW}>", p.section))
                .collect();
            let got = imap
                .fetch(&uid.to_string(), &format!("(UID {})", what.join(" ")))
                .await?;
            let max = if head.bulk { 450 } else { 1800 };
            let keep = topic(&head.subject).1;
            for p in parts {
                let raw = got
                    .first()
                    .and_then(|g| g.bytes(&format!("BODY[{}]", p.section)));
                let Some(raw) = raw else { continue };
                let s = mail::text_of(p, raw);
                let mut t = if p.mime == "text/html" {
                    text::from_html(&s, max, keep)
                } else {
                    text::from_plain(&s, max, keep)
                };
                text.cut |= t.cut;
                if !text.lines.is_empty() && !t.is_empty() {
                    text.lines.push(Line::default());
                }
                text.lines.append(&mut t.lines);
            }
        }
        let at = arrived(f)
            .or(Some(head.date).filter(|&d| d > 0))
            // mail servers tell the second only; the chat page needs times that differ
            .map(|t| (t * 1000 + i64::from(uid % 1000)).min(now_ms()))
            .unwrap_or_else(now_ms);
        let mail = At {
            validity,
            uid,
            id: head.id.clone(),
        };
        // a chat that was closed on the other side is opened anew, once
        for again in [true, false] {
            match self
                .tell(a, &mail, &head, &text, &content.files, at, f.seen(), quiet)
                .await
            {
                Ok(()) => break,
                Err(e) if e.status == 0 || e.status >= 500 => {
                    return Err(Fail::Net(format!("chat server: {e}")))
                }
                Err(e) => {
                    println!(
                        "{}: a mail did not get into the chat: {e}",
                        masked(&a.email)
                    );
                    if again {
                        let k = room_key(&a.owner, &head.from.1);
                        self.with(|s| s.rooms.remove(&k));
                    }
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn tell(
        &self,
        a: &Account,
        mail: &At,
        head: &Head,
        text: &Text,
        files: &[Part],
        at: i64,
        seen: bool,
        quiet: bool,
    ) -> Result<(), MxError> {
        let (name, address) = &head.from;
        let (k, room, user) = self.room_for(&a.owner, address, name).await?;
        let many = self.with(|s| s.accounts.values().filter(|x| x.owner == a.owner).count() > 1);
        let mine = |x: &Address| x.1.eq_ignore_ascii_case(&a.email);
        let others: Vec<Address> = head
            .to
            .iter()
            .chain(&head.cc)
            .filter(|x| !mine(x) && !x.1.eq_ignore_ascii_case(address))
            .cloned()
            .collect();
        let (subject, _) = topic(&head.subject);
        let same = head.answer
            && room
                .last
                .as_ref()
                .is_some_and(|l| l.subject.eq_ignore_ascii_case(subject));
        let link = |part: Option<&Part>, name: &str| {
            pages::link(
                &self.key,
                &pages::Ref {
                    account: a.id.clone(),
                    validity: mail.validity,
                    uid: mail.uid,
                    id: mail.id.clone(),
                    part: part.cloned(),
                },
                name,
            )
        };
        let (body, html) = compose(&Told {
            subject: (!same).then_some(if head.subject.is_empty() {
                "(tanpa subjek)"
            } else {
                &head.subject
            }),
            sender: (room.mixed && !name.is_empty()).then_some(name),
            others: if head.bulk { &[] } else { &others },
            account: many.then_some(&a.email),
            text,
            files: files
                .iter()
                .map(|p| (p.name.clone(), mail::human(p), link(Some(p), &p.name)))
                .collect(),
            original: link(None, ""),
        });
        let mut refs = head.refs.clone();
        if refs.len() > 12 {
            // the first and the newest: what mail programs go by
            refs.drain(1..refs.len() - 11);
        }
        let about = About {
            account: a.id.clone(),
            id: head.id.clone(),
            refs,
            subject: subject.to_string(),
            to: head.answer_to(),
            others: others.into_iter().take(30).collect(),
        };
        let kind = if head.bulk || quiet {
            "m.notice"
        } else {
            "m.text"
        };
        let content = json!({
            "msgtype": kind, "body": body, "format": "org.matrix.custom.html", "formatted_body": html,
            ABOUT: &about,
        });
        let txn = format!("mail-{}-{}-{}", a.id, mail.validity, mail.uid);
        let event = self
            .mx
            .send(&user, &room.id, "m.room.message", &txn, content, Some(at))
            .await?;
        self.with(|s| {
            if let Some(r) = s.rooms.get_mut(&k) {
                r.last = Some(about);
                r.event = event.clone();
                r.address = address.clone();
                if !seen {
                    r.unseen.push(Unseen {
                        account: a.id.clone(),
                        validity: mail.validity,
                        uid: mail.uid,
                        at: now_ms(),
                        read: false,
                    });
                }
            }
        });
        if seen {
            let _ = self.mx.read(&a.owner, &room.id, &event).await;
        }
        Ok(())
    }

    /// the chat with an address, made when there is none: its key, the chat, and its chat user
    async fn room_for(
        &self,
        owner: &str,
        address: &str,
        name: &str,
    ) -> Result<(String, Room, String), MxError> {
        let k = room_key(owner, address);
        // without "+k3x9"
        let short = k.rsplit(' ').next().unwrap_or(address).to_string();
        let user = self.mx.user_of(&short);
        let _one = self.making.lock().await;
        if let Some(mut r) = self.with(|s| s.rooms.get(&k).cloned()) {
            if !r.mixed && !name.is_empty() && !name.eq_ignore_ascii_case(&r.name) {
                // "Toko X" today, "Toko Y" tomorrow: the chat keeps what they share, or gets the
                // address as its name, and each message says who it is from. A chat that was named by
                // its address gets the first name that comes.
                r.mixed = r.name != short;
                r.name = match (r.mixed, shared(&r.name, name)) {
                    (false, _) => name.to_string(),
                    (true, s) if s.chars().count() > 2 => s,
                    _ => short,
                };
                let _ = self.mx.rename(&user, &r.id, &r.name).await;
                let _ = self.mx.set_name(&user, &r.name).await;
                self.with(|s| {
                    if let Some(x) = s.rooms.get_mut(&k) {
                        x.mixed = r.mixed;
                        x.name = r.name.clone();
                    }
                });
            }
            return Ok((k, r, user));
        }
        let shown = match (name.is_empty(), address.is_empty()) {
            (false, _) => name,
            (true, false) => &short,
            (true, true) => "(tanpa pengirim)",
        };
        self.mx.register(&user).await?;
        self.mx.set_name(&user, shown).await?;
        // there may be one that is not written down here (an older email.json was put back)
        let id = match self.mx.chat_with(&user, owner).await {
            Some(id) => {
                let _ = self.mx.tag(owner, &id, TAG).await;
                let _ = self.mx.rename(&user, &id, shown).await;
                id
            }
            None => {
                let about = format!("Email: {address}");
                self.mx
                    .open_chat(&user, owner, shown, &about, Some(TAG))
                    .await?
            }
        };
        let r = Room {
            id,
            owner: owner.into(),
            address: address.into(),
            name: shown.into(),
            ..Default::default()
        };
        self.with(|s| s.rooms.insert(k.clone(), r.clone()));
        self.save();
        Ok((k, r, user))
    }

    // --------------------------------------------------------------------------------- read marks
    /// marks on the mail server what was read in the chat
    async fn mark_seen(&self, imap: &mut Imap, id: &str) -> Result<(), Fail> {
        let validity = self.account(id).map(|a| a.uidvalidity).unwrap_or(0);
        let mut uids: Vec<u32> = self.with(|s| {
            s.rooms
                .values()
                .flat_map(|r| &r.unseen)
                .filter(|u| u.read && u.account == id && u.validity == validity)
                .map(|u| u.uid)
                .collect()
        });
        uids.sort_unstable();
        if !uids.is_empty() {
            imap.inbox().await?;
        }
        for part in uids.chunks(100) {
            imap.mark_seen(part).await?;
        }
        let n = self.with(|s| {
            let mut n = 0;
            for r in s.rooms.values_mut() {
                let was = r.unseen.len();
                r.unseen
                    .retain(|u| !(u.read && u.account == id && uids.binary_search(&u.uid).is_ok()));
                // numbered anew meanwhile: they cannot be found
                r.unseen
                    .retain(|u| u.account != id || u.validity == validity);
                n += was - r.unseen.len();
            }
            n
        });
        if n > 0 {
            self.save();
        }
        Ok(())
    }

    /// what was read in another mail program is read in the chat too
    async fn read_elsewhere(&self, imap: &mut Imap, id: &str) -> Result<(), Fail> {
        let mut uids: Vec<u32> = self.with(|s| {
            s.rooms
                .values()
                .flat_map(|r| &r.unseen)
                .filter(|u| u.account == id && !u.read)
                .map(|u| u.uid)
                .collect()
        });
        if uids.is_empty() {
            return Ok(());
        }
        uids.sort_unstable();
        imap.inbox().await?;
        let uids = &uids[uids.len().saturating_sub(200)..];
        let unread = imap
            .search(&format!("UID {} UNSEEN", uid_list(uids)))
            .await?;
        let done: Vec<(String, String, String)> = self.with(|s| {
            let mut done = vec![];
            for r in s.rooms.values_mut() {
                let was = r.unseen.len();
                r.unseen.retain(|u| {
                    u.account != id
                        || uids.binary_search(&u.uid).is_err()
                        || unread.binary_search(&u.uid).is_ok()
                });
                if r.unseen.len() < was && r.unseen.is_empty() {
                    done.push((r.owner.clone(), r.id.clone(), r.event.clone()));
                }
            }
            done
        });
        for (owner, room, event) in &done {
            let _ = self.mx.read(owner, room, event).await;
        }
        if !done.is_empty() {
            self.save();
        }
        Ok(())
    }

    /// the person read a chat up to a moment
    fn was_read(&self, room: &str, person: &str, at: i64) {
        let accounts = self.with(|s| {
            let Some((_, r)) = s.room_of(room).filter(|(_, r)| r.owner == person) else {
                return vec![];
            };
            let mut l = vec![];
            for u in r.unseen.iter_mut().filter(|u| u.at <= at && !u.read) {
                u.read = true;
                if !l.contains(&u.account) {
                    l.push(u.account.clone());
                }
            }
            l
        });
        if accounts.is_empty() {
            return;
        }
        self.save();
        for a in accounts {
            self.job(&a, Job::Seen);
        }
    }

    // --------------------------------------------------------------------------------- jobs
    /// true: the inbox was left for another folder
    async fn work(&self, imap: &mut Imap, a: &Account, job: Job) -> Result<bool, Fail> {
        match job {
            Job::Seen => {
                self.mark_seen(imap, &a.id).await?;
                Ok(false)
            }
            Job::Open(at, tx) => {
                let what = "(UID BODYSTRUCTURE BODY.PEEK[HEADER])";
                match self.find(imap, &at, what, "BODY[HEADER]").await {
                    Ok((f, moved)) => {
                        let head = Head::read(f.bytes("BODY[HEADER]").unwrap_or(b""));
                        let _ = tx.send(Ok((head, Content::read(f.get("BODYSTRUCTURE")))));
                        Ok(moved)
                    }
                    Err(e) => lost(tx, e),
                }
            }
            Job::Part(at, section, most, tx) => {
                let what = format!("(UID BODY.PEEK[{section}]<0.{most}>)");
                let key = format!("BODY[{section}]");
                match self.find(imap, &at, &what, &key).await {
                    Ok((f, moved)) => {
                        let _ = tx.send(Ok(f.bytes(&key).unwrap_or(b"").to_vec()));
                        Ok(moved)
                    }
                    Err(e) => lost(tx, e),
                }
            }
            Job::Sent { mail, id } => {
                // Gmail keeps what it sends
                if a.smtp.0.ends_with(".gmail.com") {
                    return Ok(false);
                }
                let Some(folder) = imap.folder("\\Sent").await? else {
                    return Ok(false);
                };
                imap.select(&folder).await?;
                let there = imap
                    .search(&format!("HEADER Message-ID {}", imap::quote(&id)))
                    .await
                    .is_ok_and(|l| !l.is_empty());
                if !there {
                    if let Err(Error::No(e)) = imap.append(&folder, &mail).await {
                        println!("{}: sent, but not kept in {folder}: {e}", masked(&a.email));
                    }
                }
                Ok(true)
            }
        }
    }

    /// fetches something of a mail, wherever it is now: in the inbox, or in the folder it was moved to
    /// (true: that folder is selected then)
    async fn find(
        &self,
        imap: &mut Imap,
        at: &At,
        what: &str,
        key: &str,
    ) -> Result<(Fetched, bool), Error> {
        // some servers answer for a mail that was moved a moment ago, with nothing in it
        async fn take(
            imap: &mut Imap,
            uid: u32,
            what: &str,
            key: &str,
            empty: bool,
        ) -> Result<Option<Fetched>, Error> {
            match imap.fetch(&uid.to_string(), what).await {
                Ok(l) => Ok(l.into_iter().find(|f| {
                    f.uid() == Some(uid) && f.bytes(key).is_some_and(|b| empty || !b.is_empty())
                })),
                // it was there a moment ago
                Err(Error::No(_)) => Ok(None),
                Err(e) => Err(e),
            }
        }
        if at.validity == imap.inbox().await?.uidvalidity {
            if let Some(f) = take(imap, at.uid, what, key, false).await? {
                return Ok((f, false));
            }
        }
        if !at.id.is_empty() {
            let id = format!("HEADER Message-ID {}", imap::quote(&at.id));
            for usage in ["", "\\All", "\\Archive", "\\Trash", "\\Junk"] {
                if !usage.is_empty() {
                    let Some(folder) = imap.folder(usage).await? else {
                        continue;
                    };
                    imap.select(&folder).await?;
                }
                if let Some(&uid) = imap.search(&id).await?.last() {
                    if let Some(f) = take(imap, uid, what, key, true).await? {
                        return Ok((f, !usage.is_empty()));
                    }
                }
            }
        }
        Err(Error::No(
            "Email ini sudah tidak ada di server email (mungkin sudah dihapus).".into(),
        ))
    }

    // --------------------------------------------------------------------------------- the bot
    /// says something in the person's chat with the bot
    async fn say(&self, person: &str, text: &str, html: Option<String>) {
        let bot = self.mx.bot();
        let room = match self.with(|s| s.bots.get(person).cloned()) {
            Some(r) => r,
            None => {
                let r = self
                    .mx
                    .open_chat(&bot, person, "Bot Email", "Sambungan email HomeSuite", None)
                    .await;
                match r {
                    Ok(r) => {
                        self.with(|s| s.bots.insert(person.into(), r.clone()));
                        self.save();
                        r
                    }
                    Err(e) => return println!("the bot could not open a chat: {e}"),
                }
            }
        };
        let html = html.unwrap_or_else(|| escape(text).replace('\n', "<br>"));
        let content = json!({"msgtype": "m.text", "body": text, "format": "org.matrix.custom.html", "formatted_body": html});
        let txn = format!("bot-{}", crate::util::random_token(12));
        if let Err(e) = self
            .mx
            .send(&bot, &room, "m.room.message", &txn, content, None)
            .await
        {
            println!("the bot could not write: {e}");
            if e.status == 403 || e.status == 404 {
                self.with(|s| s.bots.remove(person));
                self.save();
            }
        }
    }

    async fn refused(&self, a: &Account, why: &str) {
        let first = self.with(|s| {
            let Some(a) = s.accounts.get_mut(&a.id) else {
                return false;
            };
            a.refused.replace(why.to_string()).is_none()
        });
        if first {
            self.save();
            let text = if why == ELSEWHERE {
                format!("⚠️ Sandi aplikasi {} terkunci di PC yang lama. Kirim  login  di sini dan isi sandinya sekali lagi; chat dan emailnya tetap ada.", a.email)
            } else {
                format!(
                    "⚠️ {} tidak bisa dibuka: server email menolak sandi aplikasinya.\nServer berkata: {why}\nKirim  login  di sini untuk menyambungkannya lagi.",
                    a.email
                )
            };
            self.say(&a.owner, &text, None).await;
        }
    }

    /// a page where the person types the address and the password: only there, never in the chat
    async fn offer_login(&self, person: &str) {
        let t = crate::util::random_token(24);
        {
            let mut l = self.logins.lock().unwrap();
            let now = Instant::now();
            l.retain(|_, (_, until)| *until > now);
            l.insert(
                t.clone(),
                (person.to_string(), now + Duration::from_secs(1800)),
            );
        }
        let path = format!("/hs-email/masuk/{t}");
        let text = format!("Buka halaman ini untuk menyambungkan email (berlaku 30 menit): https://<alamat HomeSuite>:9401{path}");
        let html = format!(
            "👉 <a href=\"{HERE}{path}\"><b>Buka halaman sambungkan email</b></a><br>Berlaku 30 menit. Alamat dan <b>sandi aplikasi</b> diketik di halaman itu, jangan di chat."
        );
        self.say(person, &text, Some(html)).await;
    }

    async fn command(self: &Arc<Self>, person: &str, text: &str) {
        let mut w = text.trim().trim_start_matches(['!', '/']).splitn(2, ' ');
        let cmd = w.next().unwrap_or("").to_lowercase();
        let arg = w.next().unwrap_or("").trim().to_lowercase();
        match cmd.as_str() {
            "login" | "masuk" | "sambung" | "sambungkan" | "tambah" => {
                self.offer_login(person).await
            }
            "daftar" | "list" | "status" => {
                let l: Vec<String> = self.with(|s| {
                    s.accounts
                        .values()
                        .filter(|a| a.owner == person)
                        .map(|a| match a.refused {
                            None => format!("✅ {}", a.email),
                            Some(_) => format!("⚠️ {} (sandi ditolak; kirim login)", a.email),
                        })
                        .collect()
                });
                let text = if l.is_empty() {
                    "Belum ada email yang tersambung. Kirim  login".to_string()
                } else {
                    l.join("\n")
                };
                self.say(person, &text, None).await;
            }
            "logout" | "keluar" | "putus" | "putuskan" | "hapus" => {
                let gone: Vec<Account> = self.with(|s| {
                    let mine: Vec<String> = s
                        .accounts
                        .values()
                        .filter(|a| a.owner == person && a.email.to_lowercase() == arg)
                        .map(|a| a.id.clone())
                        .collect();
                    mine.iter().filter_map(|id| s.accounts.remove(id)).collect()
                });
                for a in &gone {
                    self.stop(&a.id);
                }
                self.save();
                let text = if gone.is_empty() {
                    "Tulis alamat yang mau diputus, misalnya:  logout nama@gmail.com\nYang tersambung bisa dilihat dengan:  daftar".to_string()
                } else {
                    format!("{arg} sudah diputus dan sandinya dihapus dari PC ini. Chat yang sudah ada tetap ada. Hapus juga sandi aplikasinya di akun Google/Yahoo Anda.")
                };
                self.say(person, &text, None).await;
            }
            "tulis" | "baru" | "kirim" | "new" => {
                let to = arg.trim_start_matches("mailto:").to_string();
                if !smtp::plain_address(&to) {
                    let t = "Tulis alamat tujuannya, misalnya:  tulis budi@contoh.com";
                    return self.say(person, t, None).await;
                }
                if !self.with(|s| s.accounts.values().any(|a| a.owner == person)) {
                    let t = "Sambungkan email Anda dulu: kirim  login";
                    return self.say(person, t, None).await;
                }
                match self.room_for(person, &to, "").await {
                    Ok((k, r, user)) => {
                        self.with(|s| {
                            if let Some(r) = s.rooms.get_mut(&k) {
                                r.address = to.clone();
                            }
                        });
                        self.save();
                        let t = "Tulis email Anda di sini. Baris pertama boleh berisi subjek:\nSubjek: Penawaran harga\nHalo Pak Budi, …";
                        self.note(&user, &r.id, t).await;
                        let t = format!(
                            "Chat dengan {to} sudah ada di daftar Email. Tulis emailnya di sana."
                        );
                        let html = format!(
                            "{}<br><a href=\"https://matrix.to/#/{}\">Buka chatnya</a>",
                            text::escape(&t),
                            r.id
                        );
                        self.say(person, &t, Some(html)).await;
                    }
                    Err(e) => {
                        self.say(person, &format!("Chatnya tidak bisa dibuat: {e}"), None)
                            .await
                    }
                }
            }
            _ => self.help(person).await,
        }
    }

    async fn help(&self, person: &str) {
        let n = GRACE / 1000;
        let text = format!(
            "Email di Chat. Yang bisa dikirim di sini:\n\
             • login: sambungkan Gmail, Yahoo, atau email lain\n\
             • daftar: email yang tersambung\n\
             • tulis budi@contoh.com: mulai email baru\n\
             • logout nama@gmail.com: putuskan\n\n\
             Setiap pengirim punya chat sendiri di daftar Email. Balas dengan menulis di chatnya: terkirim sebagai email setelah {n} detik; hapus pesannya sebelum itu untuk membatalkan.\n\
             Balas ke satu pesan untuk membalas email itu. Awali dengan !semua untuk membalas semua penerima, atau dengan baris \"Subjek: …\" untuk email baru."
        );
        self.say(person, &text, None).await;
    }

    /// a remark in a sender's chat
    async fn note(&self, user: &str, room: &str, text: &str) {
        let txn = format!("note-{}", crate::util::random_token(12));
        let content = json!({"msgtype": "m.notice", "body": text});
        if let Err(e) = self
            .mx
            .send(user, room, "m.room.message", &txn, content, None)
            .await
        {
            println!("a remark did not get into the chat: {e}");
        }
    }

    // --------------------------------------------------------------------------------- from the chat
    /// what the chat server tells: messages, invitations, who read what
    fn events(self: &Arc<Self>, v: &Value) {
        for e in v["events"].as_array().into_iter().flatten() {
            self.event(e);
        }
        for k in ["ephemeral", "de.sorunome.msc2409.ephemeral"] {
            for e in v[k].as_array().into_iter().flatten() {
                if e["type"] != "m.receipt" {
                    continue;
                }
                let room = e["room_id"].as_str().unwrap_or("");
                for r in e["content"]
                    .as_object()
                    .into_iter()
                    .flat_map(|o| o.values())
                {
                    for (person, d) in r["m.read"].as_object().into_iter().flatten() {
                        let at = d["ts"].as_i64().unwrap_or_else(now_ms);
                        self.was_read(room, person, at);
                    }
                }
            }
        }
    }

    fn event(self: &Arc<Self>, e: &Value) {
        let word = |v: &Value| v.as_str().unwrap_or("").to_string();
        let (room, sender, id) = (
            word(&e["room_id"]),
            word(&e["sender"]),
            word(&e["event_id"]),
        );
        let bot = self.mx.bot();
        let ours = |u: &str| u == bot || u.starts_with("@email_");
        let content = &e["content"];
        match e["type"].as_str().unwrap_or("") {
            "m.room.member" => {
                let who = word(&e["state_key"]);
                match content["membership"].as_str().unwrap_or("") {
                    "invite" if ours(&who) && !ours(&sender) => {
                        let me = self.clone();
                        tokio::spawn(async move { me.invited(who, sender, room).await });
                    }
                    "leave" | "ban" if !ours(&who) => {
                        // the person closed the chat: the next mail opens a new one
                        let gone = self.with(|s| {
                            if s.bots.get(&who) == Some(&room) {
                                s.bots.remove(&who);
                                return Some(bot.clone());
                            }
                            let k = s.room_of(&room).filter(|(_, r)| r.owner == who)?.0;
                            s.rooms.remove(&k);
                            Some(self.mx.user_of(k.rsplit(' ').next()?))
                        });
                        if let Some(user) = gone {
                            self.save();
                            let me = self.clone();
                            tokio::spawn(async move { me.mx.leave(&user, &room).await });
                        }
                    }
                    _ => {}
                }
            }
            "m.room.message" if !ours(&sender) => {
                let known =
                    self.with(|s| s.bots.get(&sender) == Some(&room) || s.room_of(&room).is_some());
                if known {
                    return self.written(&room, &sender, &id, content);
                }
                let (me, content) = (self.clone(), content.clone());
                tokio::spawn(async move {
                    if me.adopt(&room, &sender).await {
                        me.written(&room, &sender, &id, &content);
                    } else {
                        println!("a message in a chat that is no mail chat");
                    }
                });
            }
            "m.room.redaction" => {
                let what = match word(&e["redacts"]) {
                    r if r.is_empty() => word(&content["redacts"]),
                    r => r,
                };
                let taken = self.with(|s| {
                    let n = s.outbox.len();
                    s.outbox.retain(|o| o.event != what);
                    n != s.outbox.len()
                });
                if taken {
                    self.save();
                    self.out.notify_one();
                }
            }
            _ => {}
        }
    }

    /// takes up a chat that is not written down here, from what the chat server knows of it
    async fn adopt(&self, room: &str, person: &str) -> bool {
        let members = self.mx.members(As::Person(person), room).await;
        if members.contains(&self.mx.bot()) {
            self.with(|s| s.bots.insert(person.into(), room.into()));
            return true;
        }
        let found = members
            .iter()
            .find_map(|m| Some((m.clone(), self.mx.address_of(m)?)));
        let Some((user, address)) = found else {
            return false;
        };
        let newest = self.mx.newest(&user, room).await;
        let mail = newest.iter().find_map(|e| {
            let a: About = serde_json::from_value(e["content"].get(ABOUT)?.clone()).ok()?;
            Some((a, e["event_id"].as_str().unwrap_or("").to_string()))
        });
        let (last, event) = match mail {
            Some((a, e)) => (Some(a), e),
            None => (None, String::new()),
        };
        self.with(|s| {
            s.rooms.insert(
                room_key(person, &address),
                Room {
                    id: room.into(),
                    owner: person.into(),
                    name: address.clone(),
                    address,
                    last,
                    event,
                    ..Default::default()
                },
            )
        });
        self.save();
        true
    }

    async fn invited(self: Arc<Self>, who: String, by: String, room: String) {
        if who != self.mx.bot() {
            // a sender's chats are made here only
            return self.mx.leave(&who, &room).await;
        }
        if let Err(e) = self.mx.join(&who, &room).await {
            return println!("the bot could not join a chat: {e}");
        }
        self.with(|s| s.bots.insert(by.clone(), room));
        self.save();
        self.help(&by).await;
        if !self.with(|s| s.accounts.values().any(|a| a.owner == by)) {
            self.offer_login(&by).await;
        }
    }

    /// a message of a person: a command for the bot, or a mail to send
    fn written(self: &Arc<Self>, room: &str, sender: &str, event: &str, content: &Value) {
        let kind = content["msgtype"].as_str().unwrap_or("");
        if self.with(|s| s.bots.get(sender).is_some_and(|r| r == room)) {
            if kind == "m.text" && content["m.relates_to"]["rel_type"] != "m.replace" {
                let me = self.clone();
                let (who, text) = (
                    sender.to_string(),
                    content["body"].as_str().unwrap_or("").to_string(),
                );
                tokio::spawn(async move { me.command(&who, &text).await });
            }
            return;
        }
        if kind == "m.notice" {
            return;
        }
        let relates = &content["m.relates_to"];
        let edits = (relates["rel_type"] == "m.replace")
            .then(|| relates["event_id"].as_str().unwrap_or("").to_string());
        let late = self.with(|s| {
            let (k, r) = s.room_of(room)?;
            if r.owner != sender {
                return None;
            }
            if let Some(old) = &edits {
                if let Some(o) = s.outbox.iter_mut().find(|o| &o.event == old) {
                    let answers = o.content["m.relates_to"].clone();
                    o.content = content["m.new_content"].clone();
                    if !answers.is_null() {
                        o.content["m.relates_to"] = answers;
                    }
                    o.due = now_ms() + GRACE;
                    return None;
                }
                return Some(k);
            }
            if s.sent.iter().any(|x| x == event) || s.outbox.iter().any(|o| o.event == event) {
                return None;
            }
            s.outbox.push(Outgoing {
                event: event.into(),
                to: k,
                content: content.clone(),
                due: now_ms() + GRACE,
                tries: 0,
            });
            None
        });
        self.save();
        self.out.notify_one();
        if let Some(k) = late {
            let me = self.clone();
            let (user, room) = (
                self.mx.user_of(k.rsplit(' ').next().unwrap_or("")),
                room.to_string(),
            );
            tokio::spawn(async move {
                let t = "Email ini sudah terkirim, jadi perubahannya tidak ikut terkirim.";
                me.note(&user, &room, t).await;
            });
        }
    }

    // --------------------------------------------------------------------------------- outgoing mail
    async fn send_mail(self: Arc<Self>) {
        loop {
            let next = self.with(|s| s.outbox.iter().min_by_key(|o| o.due).cloned());
            let Some(o) = next else {
                self.out.notified().await;
                continue;
            };
            let wait = o.due - now_ms();
            if wait > 0 {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(wait as u64)) => {}
                    _ = self.out.notified() => {}
                }
                continue;
            }
            self.send_one(o).await;
        }
    }

    async fn send_one(&self, o: Outgoing) {
        let Some(room) = self.with(|s| s.rooms.get(&o.to).cloned()) else {
            // the chat was closed meanwhile
            self.with(|s| s.outbox.retain(|x| x.event != o.event));
            return self.save();
        };
        let user = self.mx.user_of(o.to.rsplit(' ').next().unwrap_or(""));
        let r = self.mail_out(&o, &room, &user).await;
        let (done, say) = match &r {
            Ok(()) => (true, None),
            Err(Error::No(why)) => (true, Some(format!("⚠️ Tidak terkirim: {why}"))),
            Err(Error::Net(why)) if o.tries >= 40 => (
                true,
                Some(format!("⚠️ Tidak terkirim setelah dicoba berkali-kali: {why}")),
            ),
            Err(Error::Net(why)) => (
                false,
                (o.tries == 1).then(|| {
                    format!("⏳ Belum terkirim ({why}). Dicoba lagi terus; hapus pesannya untuk membatalkan.")
                }),
            ),
        };
        self.with(|s| {
            if done {
                s.outbox.retain(|x| x.event != o.event);
                if r.is_ok() {
                    s.sent.push_back(o.event.clone());
                    while s.sent.len() > 500 {
                        s.sent.pop_front();
                    }
                }
            } else if let Some(x) = s.outbox.iter_mut().find(|x| x.event == o.event) {
                x.tries += 1;
                // 15 s, 30 s, 1 min ... 30 min
                x.due = now_ms() + (15_000i64 << x.tries.min(8)).min(3_600_000) / 2;
            }
        });
        self.save();
        if r.is_ok() {
            let content = json!({"m.relates_to": {"rel_type": "m.annotation", "event_id": o.event, "key": "✉️ terkirim"}});
            let txn = format!("sent-{}", o.event);
            let _ = self
                .mx
                .send(&user, &room.id, "m.reaction", &txn, content, None)
                .await;
        }
        if let Some(t) = say {
            self.note(&user, &room.id, &t).await;
        }
    }

    async fn mail_out(&self, o: &Outgoing, room: &Room, user: &str) -> Result<(), Error> {
        let no = |s: &str| Error::No(s.to_string());
        // which mail this answers: the one it points at, or the chat's newest
        let mut about = room.last.clone();
        if let Some(e) = o.content["m.relates_to"]["m.in_reply_to"]["event_id"].as_str() {
            if let Ok(v) = self.mx.event(user, &room.id, e).await {
                if let Ok(a) = serde_json::from_value::<About>(v["content"][ABOUT].clone()) {
                    about = Some(a);
                }
            }
        }
        let written = Written::read(&o.content);
        let account = about
            .as_ref()
            .filter(|_| written.subject.is_none())
            .or(room.last.as_ref())
            .and_then(|a| self.account(&a.account))
            .filter(|a| a.owner == room.owner)
            .or_else(|| self.with(|s| s.accounts.values().find(|a| a.owner == room.owner).cloned()))
            .ok_or_else(|| no("belum ada email yang tersambung. Kirim login ke @emailbot."))?;
        let pass = state::unlock(&account.secret).ok_or_else(|| {
            no("sandi aplikasinya harus dimasukkan lagi: kirim login ke @emailbot.")
        })?;
        let answer = about.filter(|a| written.subject.is_none() && !a.to.is_empty());
        let (to, cc) = match &answer {
            Some(a) => (
                a.to.clone(),
                if written.all {
                    a.others.clone()
                } else {
                    vec![]
                },
            ),
            None => (vec![(String::new(), room.address.clone())], vec![]),
        };
        let all: Vec<String> = to.iter().chain(&cc).map(|a| a.1.clone()).collect();
        if let Some(bad) = all.iter().find(|a| !smtp::plain_address(a)) {
            return Err(Error::No(format!(
                "{bad:?} bukan alamat email yang bisa dikirimi."
            )));
        }
        if to.iter().all(|a| no_reply(&a.1)) {
            return Err(no(
                "pengirim ini memakai alamat noreply, jadi tidak menerima balasan.",
            ));
        }
        let file = match &written.file {
            None => None,
            Some((name, mime, mxc)) => {
                let b = self
                    .mx
                    .file(user, mxc)
                    .await
                    .map_err(|e| Error::Net(format!("berkasnya tidak bisa dibaca: {e}")))?;
                if b.len() > 18_500_000 {
                    return Err(no("berkasnya lebih dari 18 MB, terlalu besar untuk email."));
                }
                Some((name.clone(), mime.clone(), b))
            }
        };
        let id = format!(
            "{}.homesuite@{}",
            crate::util::random_token(18),
            account.email.rsplit('@').next().unwrap_or("homesuite")
        );
        let subject = match (&written.subject, &answer) {
            (Some(s), _) => s.clone(),
            (None, Some(a)) => format!("Re: {}", a.subject),
            // nothing to go by: the first words
            (None, None) => {
                let first = written.text.lines().next().unwrap_or("");
                let first = if first.is_empty() {
                    file.as_ref().map(|f| f.0.as_str()).unwrap_or("")
                } else {
                    first
                };
                let mut s: String = first.chars().take(60).collect();
                if first.chars().count() > 60 {
                    s.push('…');
                }
                s
            }
        };
        let mut m = mail_builder::MessageBuilder::new()
            .message_id(id.clone())
            .from((account.name.clone(), account.email.clone()))
            .to(to.clone())
            .subject(subject.clone())
            .text_body(written.text.clone());
        if !cc.is_empty() {
            m = m.cc(cc.clone());
        }
        if let Some(a) = answer.as_ref().filter(|a| !a.id.is_empty()) {
            let mut refs: Vec<String> = a.refs.iter().filter(|r| **r != a.id).cloned().collect();
            refs.push(a.id.clone());
            m = m.in_reply_to(a.id.clone()).references(refs);
        }
        if let Some(h) = &written.html {
            m = m.html_body(h.clone());
        }
        if let Some((name, mime, b)) = file {
            m = m.attachment(mime, name, b);
        }
        let raw = m
            .write_to_vec()
            .map_err(|e| Error::No(format!("emailnya tidak bisa disusun: {e}")))?;
        smtp::send(
            &account.smtp.0,
            account.smtp.1,
            &account.email,
            &pass,
            &all,
            &raw,
        )
        .await?;
        println!("{}: a mail was sent", masked(&account.email));
        if answer.is_none() {
            // what is written next goes on with this one
            self.with(|s| {
                if let Some(r) = s.rooms.get_mut(&o.to) {
                    r.last = Some(About {
                        account: account.id.clone(),
                        id: id.clone(),
                        subject: topic(&subject).0.to_string(),
                        to,
                        ..Default::default()
                    });
                }
            });
        }
        self.job(&account.id, Job::Sent { mail: raw, id });
        Ok(())
    }
}

/// what a person wrote, as a mail's text
#[derive(Default, Debug)]
struct Written {
    text: String,
    html: Option<String>,
    subject: Option<String>,
    all: bool,
    /// name, kind, where
    file: Option<(String, String, String)>,
}

impl Written {
    fn read(c: &Value) -> Written {
        let word = |k: &str| c[k].as_str().unwrap_or("").to_string();
        let mut w = Written::default();
        let mut text = word("body");
        if let Some(url) = c["url"].as_str() {
            let name = match word("filename") {
                n if n.is_empty() => std::mem::take(&mut text),
                n => n,
            };
            if name == text {
                text.clear();
            }
            let mime = c["info"]["mimetype"]
                .as_str()
                .filter(|m| m.contains('/'))
                .unwrap_or("application/octet-stream");
            let name = if name.is_empty() {
                "berkas".into()
            } else {
                name
            };
            w.file = Some((name, mime.into(), url.into()));
        }
        // older chat programs quote the message they answer
        if text.starts_with("> <@") {
            text = match text.split_once("\n\n") {
                Some((_, t)) => t.to_string(),
                None => text,
            };
        }
        let mut html = (c["format"] == "org.matrix.custom.html" && !text.is_empty())
            .then(|| word("formatted_body"))
            .filter(|h| !h.is_empty())
            .map(|h| match h.split_once("</mx-reply>") {
                Some((_, rest)) => rest.to_string(),
                None => h,
            });
        let t = text.trim_start();
        if let Some(rest) = strip_word(t, "!semua").or_else(|| strip_word(t, "!all")) {
            w.all = true;
            text = rest.to_string();
            html = html.map(|h| h.replacen("!semua", "", 1).replacen("!all", "", 1));
        }
        let first = text.trim_start().lines().next().unwrap_or("").to_string();
        for k in ["subjek:", "subject:", "judul:"] {
            if first
                .get(..k.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(k))
            {
                w.subject = Some(one_line(&first[k.len()..]));
                let t = text.trim_start();
                text = t[first.len()..]
                    .trim_start_matches(['\r', '\n'])
                    .to_string();
                html = None;
                break;
            }
        }
        w.text = text.trim_end().to_string();
        w.html = html.map(|h| format!("<div>{h}</div>"));
        w
    }
}

fn strip_word<'a>(s: &'a str, w: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(w)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim_start())
}

pub fn no_reply(address: &str) -> bool {
    let l: String = address
        .split('@')
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    [
        "noreply",
        "donotreply",
        "dontreply",
        "noresponse",
        "notreply",
    ]
    .iter()
    .any(|x| l.starts_with(x) || l.ends_with(x))
}

fn lost<T>(tx: oneshot::Sender<Result<T, String>>, e: Error) -> Result<bool, Fail> {
    let why = e.to_string();
    match e {
        Error::No(_) => {
            let _ = tx.send(Err(why));
            Ok(true)
        }
        Error::Net(_) => {
            let _ = tx.send(Err("Sambungan ke server email terputus. Coba lagi.".into()));
            Err(Fail::Net(why))
        }
    }
}

fn arrived(f: &Fetched) -> Option<i64> {
    mail::internal_date(&f.get("INTERNALDATE")?.text()?)
}

/// 3,4,5,9 as "3:5,9"
fn uid_list(uids: &[u32]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < uids.len() {
        let from = i;
        while i + 1 < uids.len() && uids[i + 1] == uids[i] + 1 {
            i += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(&uids[from].to_string());
        if i > from {
            out.push_str(&format!(":{}", uids[i]));
        }
        i += 1;
    }
    out
}

/// 24-Dec-2026
fn imap_date(secs: i64) -> String {
    let d = crate::util::date_of(secs.div_euclid(86_400));
    let month = d[5..7].parse::<usize>().unwrap_or(1);
    const NAMES: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{}-{}-{}", &d[8..], NAMES[month - 1], &d[..4])
}

/// what a mail's message says
struct Told<'a> {
    subject: Option<&'a str>,
    sender: Option<&'a String>,
    others: &'a [Address],
    account: Option<&'a String>,
    text: &'a Text,
    /// name, size, link
    files: Vec<(String, String, String)>,
    original: String,
}

fn compose(t: &Told) -> (String, String) {
    let mut plain: Vec<String> = vec![];
    let mut html: Vec<String> = vec![];
    if let Some(s) = t.sender {
        plain.push(format!("{s}:"));
        html.push(format!("<i>{}</i>", escape(s)));
    }
    if let Some(s) = t.subject {
        let s: String = s.chars().take(300).collect();
        html.push(format!("<b>{}</b>", escape(&s)));
        plain.push(s);
    }
    let mut small: Vec<String> = vec![];
    if let Some(a) = t.account {
        small.push(format!("untuk {a}"));
    }
    if !t.others.is_empty() {
        let mut l: Vec<&str> = t
            .others
            .iter()
            .take(4)
            .map(|(n, a)| if n.is_empty() { a.as_str() } else { n.as_str() })
            .collect();
        let more = format!("{} lainnya", t.others.len().saturating_sub(4));
        if t.others.len() > 4 {
            l.push(&more);
        }
        small.push(format!("juga ke {}", l.join(", ")));
    }
    if !small.is_empty() {
        let s = small.join(" · ");
        html.push(format!("<small>{}</small>", escape(&s)));
        plain.push(s);
    }
    if !t.text.is_empty() {
        if !plain.is_empty() {
            plain.push(String::new());
            html.push(String::new());
        }
        for l in &t.text.lines {
            plain.push(l.plain.clone());
            html.push(l.html.clone());
        }
    }
    plain.push(String::new());
    html.push(String::new());
    for (name, size, link) in t.files.iter().take(20) {
        plain.push(format!("📎 {name} ({size})"));
        html.push(format!(
            "<a href=\"{}\">📎 {} · {size}</a>",
            escape(link),
            escape(name)
        ));
    }
    html.push(format!(
        "<a href=\"{}\">Buka email {}</a>",
        escape(&t.original),
        if t.text.cut { "lengkapnya" } else { "aslinya" }
    ));
    (plain.join("\n").trim_end().to_string(), html.join("<br>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_things() {
        assert_eq!(uid_list(&[3, 4, 5, 9, 11, 12]), "3:5,9,11:12");
        assert_eq!(uid_list(&[]), "");
        assert_eq!(imap_date(1_798_081_200), "24-Dec-2026");
        assert_eq!(room_key("@d:h", "News+x1@Toko.ID"), "@d:h news@toko.id");
        assert_eq!(room_key("@d:h", "+x@t.id"), "@d:h +x@t.id");
        assert_eq!(masked("dedy@gmail.com"), "d***@gmail.com");
        assert_eq!(shared("Shopee Indonesia", "shopee 12.12"), "Shopee");
        assert_eq!(shared("octocat", "hubot"), "");
        assert!(
            no_reply("no-reply@x.id")
                && no_reply("do_not_reply@x.id")
                && no_reply("akun-noreply@x.id")
        );
        assert!(!no_reply("reply@x.id") && !no_reply("nora.eply@x.id"));
    }

    #[test]
    fn what_people_write() {
        let w = |v: Value| Written::read(&v);
        let a = w(
            json!({"msgtype": "m.text", "body": "Siap, *besok*", "format": "org.matrix.custom.html", "formatted_body": "Siap, <em>besok</em>"}),
        );
        assert_eq!(a.text, "Siap, *besok*");
        assert_eq!(a.html.as_deref(), Some("<div>Siap, <em>besok</em></div>"));
        assert!(!a.all && a.subject.is_none() && a.file.is_none());
        let a = w(
            json!({"body": "!semua Setuju", "format": "org.matrix.custom.html", "formatted_body": "!semua Setuju"}),
        );
        assert!(a.all && a.text == "Setuju" && a.html.as_deref() == Some("<div> Setuju</div>"));
        assert!(!w(json!({"body": "!semuanya beres"})).all);
        let a = w(json!({"body": "Subjek:  Penawaran   harga\nHalo Pak,\nini dia"}));
        assert_eq!(a.subject.as_deref(), Some("Penawaran harga"));
        assert_eq!(a.text, "Halo Pak,\nini dia");
        let a = w(json!({"body": "Subjek: x"}));
        assert_eq!((a.subject.as_deref(), a.text.as_str()), (Some("x"), ""));
        let a = w(
            json!({"msgtype": "m.image", "body": "foto.jpg", "url": "mxc://h/1", "info": {"mimetype": "image/jpeg"}}),
        );
        assert_eq!(
            a.file.unwrap(),
            ("foto.jpg".into(), "image/jpeg".into(), "mxc://h/1".into())
        );
        assert_eq!(a.text, "");
        let a = w(json!({"body": "Ini fotonya", "filename": "foto.jpg", "url": "mxc://h/1"}));
        assert_eq!(
            (a.text.as_str(), a.file.unwrap().0.as_str()),
            ("Ini fotonya", "foto.jpg")
        );
        let a = w(
            json!({"body": "> <@email_x:h> lama\n\nBaru", "format": "org.matrix.custom.html", "formatted_body": "<mx-reply>lama</mx-reply>Baru"}),
        );
        assert_eq!(
            (a.text.as_str(), a.html.as_deref()),
            ("Baru", Some("<div>Baru</div>"))
        );
        // letters of more than one byte where a keyword could stand
        assert_eq!(w(json!({"body": "Subjé€ x"})).text, "Subjé€ x");
    }

    #[test]
    fn a_message() {
        let text = text::from_plain("Halo <b>", 100, false);
        let to = "dedy@gmail.com".to_string();
        let (p, h) = compose(&Told {
            subject: Some("Rapat & makan"),
            sender: None,
            others: &[("Ani".into(), "ani@x.id".into())],
            account: Some(&to),
            text: &text,
            files: vec![("a.pdf".into(), "1 KB".into(), "https://h/f".into())],
            original: "https://h/o".into(),
        });
        assert_eq!(
            p,
            "Rapat & makan\nuntuk dedy@gmail.com · juga ke Ani\n\nHalo <b>\n\n📎 a.pdf (1 KB)"
        );
        assert_eq!(h, "<b>Rapat &amp; makan</b><br><small>untuk dedy@gmail.com · juga ke Ani</small><br><br>Halo &lt;b&gt;<br><br><a href=\"https://h/f\">📎 a.pdf · 1 KB</a><br><a href=\"https://h/o\">Buka email aslinya</a>");
    }
}
