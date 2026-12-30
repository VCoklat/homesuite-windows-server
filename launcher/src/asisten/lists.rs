//! What the assistant keeps: plans, places to go, chances, things to do; what it knows about the person; its settings.
//! All in data\asisten\asisten.json, readable and part of every backup.
use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::dates::{self, At};
use super::read::{alike, Found, What};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    #[serde(rename = "jadwal")]
    Plan,
    #[serde(rename = "tempat")]
    Place,
    #[serde(rename = "peluang")]
    Chance,
    #[serde(rename = "tugas")]
    Task,
}

impl Kind {
    pub fn read(s: &str) -> Option<Kind> {
        Some(match s {
            "jadwal" => Kind::Plan,
            "tempat" => Kind::Place,
            "peluang" => Kind::Chance,
            "tugas" => Kind::Task,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Kind::Plan => "jadwal",
            Kind::Place => "tempat",
            Kind::Chance => "peluang",
            Kind::Task => "tugas",
        }
    }
}

/// the message it was found in
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub room: String,
    pub event: String,
    pub chat: String,
    pub who: String,
    pub text: String,
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// "2026-12-25", "19:00"; empty: not said
    #[serde(skip_serializing_if = "String::is_empty")]
    pub date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub time: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub until_date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub until_time: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub due: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub place: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub who: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub client: String,
    /// "", "selesai", "batal"
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    pub made: i64,
    pub changed: i64,
    /// the person wrote or changed it: a chat does not change it any more
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hand: bool,
    /// to be reminded at that very time ("ingatkan jam 7 ..."), and not before it
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
    /// "", "hari", "minggu", "bulan": it comes again
    #[serde(skip_serializing_if = "String::is_empty")]
    pub every: String,
    /// which reminders went out
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reminded: Vec<String>,
}

impl Item {
    pub fn open(&self) -> bool {
        self.state.is_empty()
    }

    /// for the model
    pub fn line(&self) -> String {
        let mut s = format!("{} \"{}\"", self.kind.word(), self.title);
        let mut add = |before: &str, x: &str| {
            if !x.is_empty() {
                s.push_str(&format!("{before}{x}"));
            }
        };
        add(" ", &self.date);
        add(" ", &self.time);
        add(" sampai ", &self.until_date);
        add(" sampai ", &self.until_time);
        add(", batas ", &self.due);
        add(", di ", &self.place);
        add(", dengan ", &self.who);
        add(", klien ", &self.client);
        add(", berulang tiap ", &self.every);
        s
    }

    /// for the person: "Makan malam di Braga · Sab 26 Des, 19.00 (besok)"
    pub fn human(&self, today: i64) -> String {
        let mut s = self.title.clone();
        if let Some(d) = dates::day_of(&self.date) {
            s.push_str(&format!(" · {}", dates::short(d)));
            if let Some(u) = dates::day_of(&self.until_date) {
                s.push_str(&format!(" sampai {}", dates::short(u)));
            }
            if !self.time.is_empty() {
                s.push_str(&format!(", {}", self.time.replace(':', ".")));
                if !self.until_time.is_empty() {
                    s.push_str(&format!("–{}", self.until_time.replace(':', ".")));
                }
            }
            s.push_str(&format!(" ({})", dates::away(d, today)));
            if !self.every.is_empty() {
                s.push_str(&format!(" · tiap {}", self.every));
            }
        }
        if let Some(d) = dates::day_of(&self.due) {
            s.push_str(&format!(
                " · batas {} ({})",
                dates::short(d),
                dates::away(d, today)
            ));
        }
        if !self.place.is_empty()
            && !self
                .title
                .to_lowercase()
                .contains(&self.place.to_lowercase())
        {
            s.push_str(&format!(" · {}", self.place));
        }
        s
    }

    pub fn start(&self) -> Option<At> {
        Some(At {
            day: dates::day_of(&self.date)?,
            min: dates::minutes(&self.time).unwrap_or(0),
        })
    }

    /// what comes again moves to its next time once it is over, or once it was `told` about
    fn again(&mut self, now: At, told: bool) {
        if self.every.is_empty() {
            return;
        }
        while let Some(s) = self.start() {
            let done = told
                && self.reminded.iter().any(|r| r == "tepat" || r == "jam")
                && s.total() <= now.total();
            if s.total() + 240 > now.total() && !done {
                return;
            }
            let next = match self.every.as_str() {
                "hari" => s.day + 1,
                "minggu" => s.day + 7,
                _ => dates::month_later(s.day),
            };
            self.date = crate::util::date_of(next);
            self.reminded.clear();
        }
    }

    /// the day that matters for it
    pub fn day(&self) -> Option<i64> {
        let of = |s: &str| dates::day_of(s);
        match self.kind {
            Kind::Chance | Kind::Task => of(&self.due).or(of(&self.date)),
            _ => of(&self.date),
        }
    }

    /// what is said about it now fills and changes what was known
    fn take(&mut self, n: &Item, all: bool) -> bool {
        let was = self.clone();
        for (mine, new) in [
            (&mut self.date, &n.date),
            (&mut self.time, &n.time),
            (&mut self.until_date, &n.until_date),
            (&mut self.until_time, &n.until_time),
            (&mut self.due, &n.due),
            (&mut self.place, &n.place),
            (&mut self.who, &n.who),
            (&mut self.link, &n.link),
            (&mut self.note, &n.note),
        ] {
            if !new.is_empty() && (all || mine.is_empty()) {
                *mine = new.clone();
            }
        }
        if all && !n.title.is_empty() && alike(&was.title, &n.title) < 0.5 {
            self.title = n.title.clone();
        }
        if (&was.date, &was.time, &was.due) != (&self.date, &self.time, &self.due) {
            self.reminded.clear();
        }
        *self != was
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub id: String,
    pub text: String,
    pub at: i64,
    /// "kamu": said to be remembered; "obrolan": noticed in a talk with the assistant
    pub from: String,
}

/// how one chat is treated
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chat {
    pub name: String,
    /// read by itself; nothing: as the setting for all says
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read: Option<bool>,
    /// "", "pasangan", "kerja"
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub client: String,
    /// a talk with the assistant that stays here: no web, no online model, nothing remembered
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// a talk with the assistant that goes to this online model; empty: the one on this PC
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mind: String,
}

/// a service on the internet that the person has a key for
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Online {
    pub id: String,
    pub name: String,
    pub url: String,
    /// one, or several with commas between them: where one cannot, the next one is asked
    pub model: String,
    /// locked (email::state::lock)
    pub key: String,
    /// may what is known about the person go there?
    pub knows: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// whose assistant it is (@dedy:home.lan), and what it calls them
    pub owner: String,
    pub name: String,
    /// which chats it reads by itself: "", "pilihan", "semua"
    pub reads: String,
    pub chats: BTreeMap<String, Chat>,
    /// "06:30", or nothing
    pub morning: String,
    /// this many minutes before a plan
    pub before: i64,
    /// tells about what it noted
    pub tells: bool,
    /// opens pictures, voice messages, videos and documents in the chats it reads
    pub opens: bool,
    /// the model on this PC, and a file of one's own
    pub model: String,
    /// a folder with models that the person fetched, besides the one of this program
    pub models: String,
    /// how it is to be and to answer, in the person's own words
    pub prompt: String,
    pub online: Vec<Online>,
    /// the online model (its id) that helps the one here; whether it searches the web, and whether what it says is kept
    pub helper: String,
    pub web_online: bool,
    pub learns: bool,
    /// general questions go to it as they are, and its answer is given as it is
    pub direct: bool,
    /// skills that come with HomeSuite and are not wanted
    pub skills_off: Vec<String>,
    /// services that the person connected
    pub links: Vec<super::connect::Link>,
    /// which browser it uses: a program or its folder; nothing: whichever is found
    pub browser: String,
    /// folders with documents that it may look things up in
    pub papers: Vec<String>,
    /// also by what they are about, across languages; the model for that is fetched when it is switched on
    pub meanings: bool,
    /// looks at the facts of an answer again before it is given
    pub checks: bool,
    /// in the morning, too: who waits for an answer
    pub waits: bool,
    /// proposes answers to messages that came in, unasked. Off until it is switched on (the owner, 2026-12-30); under a
    /// name of its own in the file, where the one before stood as "on" for everybody
    #[serde(rename = "suggests_unasked")]
    pub suggests: bool,
    /// learns how the person writes to each of the people they chat with
    pub styles: bool,
    /// says under a WhatsApp message that the assistant sent it
    pub signs: bool,
    /// a model that can (Gemma 4 E2B) thinks for a moment before it answers or notes something
    pub thinks: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            owner: String::new(),
            name: String::new(),
            reads: String::new(),
            chats: BTreeMap::new(),
            morning: "06:30".into(),
            before: 60,
            tells: true,
            opens: true,
            model: String::new(),
            models: String::new(),
            prompt: String::new(),
            online: vec![],
            helper: String::new(),
            web_online: true,
            learns: true,
            direct: true,
            skills_off: vec![],
            links: vec![],
            browser: String::new(),
            papers: vec![],
            meanings: false,
            checks: true,
            waits: true,
            suggests: false,
            styles: true,
            signs: true,
            thinks: true,
        }
    }
}

/// one day's work with one client, in a sentence or two
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    pub client: String,
    pub day: String,
    pub text: String,
    pub room: String,
    /// "", "selesai"
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub settings: Settings,
    pub items: Vec<Item>,
    pub memory: Vec<Memory>,
    /// how the person writes to whom
    pub ways: Vec<super::ways::Way>,
    /// what online models explained
    pub lessons: Vec<super::helper::Lesson>,
    pub work: Vec<Work>,
    /// where the reading of the chats is, and the talk with the person
    pub since: String,
    pub home: String,
    /// the last morning that was told about
    pub morning: String,
    /// the assistant's own picture on the chat server
    pub picture: String,
    /// the chat to which its commands were offered
    pub offered: String,
}

/// what became of something that was found
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Added(String),
    Changed(String),
    Cancelled(String),
}

impl Data {
    pub fn load(file: &Path) -> Data {
        let Ok(b) = std::fs::read(file) else {
            return Data::default();
        };
        match serde_json::from_slice(&b) {
            Ok(d) => d,
            Err(e) => {
                // never written over: a person can still look into it
                println!("{}: {e}", file.display());
                let _ = std::fs::rename(file, file.with_extension("rusak.json"));
                Data::default()
            }
        }
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, file)
    }

    /// The person is done with a day's work, or wants it back, or gone. `text`: as the page showed it; more may stand
    /// there by now.
    pub fn mark_work(
        &mut self,
        client: &str,
        day: &str,
        text: &str,
        to: &str,
    ) -> Result<(), String> {
        let at = self
            .work
            .iter()
            .position(|w| w.client == client && w.day == day && w.text.trim().starts_with(text))
            .ok_or("ringkasannya sudah tidak ada")?;
        match to {
            "selesai" => self.work[at].state = to.into(),
            "buka" => self.work[at].state.clear(),
            "hapus" => {
                self.work.remove(at);
            }
            _ => return Err("tidak dikenal".into()),
        }
        Ok(())
    }

    /// what was talked about with a client: added to that day, or anew where the person was done with it already
    pub fn add_work(&mut self, client: String, day: String, text: String, room: String) {
        let same = |w: &&mut Work| w.client == client && w.day == day && w.state.is_empty();
        match self.work.iter_mut().find(same) {
            Some(w) if w.text.len() < 1500 => {
                w.text.push(' ');
                w.text.push_str(&text);
            }
            Some(_) => {}
            None => self.work.push(Work {
                client,
                day,
                text,
                room,
                state: String::new(),
            }),
        }
        let n = self.work.len().saturating_sub(2000);
        self.work.drain(..n);
    }

    pub fn new_id(&self) -> String {
        use rand::Rng;
        let mut r = rand::thread_rng();
        loop {
            // no letters that look like numbers
            let id: String = (0..4)
                .map(|_| b"abcdefghjkmnpqrstuvwxyz23456789"[r.gen_range(0..31)] as char)
                .collect();
            if !self.items.iter().any(|i| i.id == id) && !self.memory.iter().any(|m| m.id == id) {
                return id;
            }
        }
    }

    pub fn item(&mut self, id: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    pub fn chat(&self, room: &str) -> Chat {
        self.settings.chats.get(room).cloned().unwrap_or_default()
    }

    pub fn may_read(&self, room: &str) -> bool {
        let c = self.settings.chats.get(room);
        match c.and_then(|c| c.read) {
            Some(r) => r && !self.settings.reads.is_empty(),
            None => self.settings.reads == "semua",
        }
    }

    /// what was found in a chat goes into the lists
    pub fn put(&mut self, f: Found, src: Source, client: &str, now: i64) -> Option<Change> {
        if f.what != What::New {
            let i = self.item(&f.id)?;
            if f.what == What::Cancel {
                if !i.open() {
                    return None;
                }
                i.state = "batal".into();
                i.changed = now;
                return Some(Change::Cancelled(f.id));
            }
            if i.hand && i.changed > src.at || !i.take(&f.item, true) {
                return None;
            }
            i.changed = now;
            return Some(Change::Changed(f.id));
        }
        // the same thing again, perhaps from another chat
        let n = &f.item;
        let same = |i: &Item| {
            let free = |a: &str, b: &str| a.is_empty() || b.is_empty() || a == b;
            i.kind == n.kind
                && free(&i.date, &n.date)
                && free(&i.due, &n.due)
                && (alike(&i.title, &n.title) > 0.6
                    && (!n.date.is_empty() || !n.due.is_empty() || n.kind != Kind::Plan)
                    || !n.link.is_empty() && i.link == n.link
                    || n.kind == Kind::Plan
                        && !n.date.is_empty()
                        && (&i.date, &i.time) == (&n.date, &n.time)
                        && !n.time.is_empty()
                        && i.source.as_ref().is_some_and(|s| s.room == src.room))
        };
        if let Some(i) = self.items.iter_mut().rev().find(|i| same(i)) {
            // crossed off by the person: it does not come back
            if !i.open() || !i.take(n, false) {
                return None;
            }
            i.changed = now;
            return Some(Change::Changed(i.id.clone()));
        }
        // the same one says it anew, a day or two later or earlier: it moved. Not what was said in the same breath.
        let told = Item {
            source: Some(src.clone()),
            ..n.clone()
        };
        let today = At::ms(now).day;
        if let Some(i) = self
            .items
            .iter_mut()
            .rev()
            .find(|i| i.changed != now && moved(i, &told, today))
        {
            if !i.take(n, true) {
                return None;
            }
            i.source = Some(src);
            i.changed = now;
            return Some(Change::Changed(i.id.clone()));
        }
        let id = self.new_id();
        self.items.push(Item {
            id: id.clone(),
            source: Some(src),
            client: client.into(),
            made: now,
            changed: now,
            ..f.item
        });
        Some(Change::Added(id))
    }

    /// Puts together what was noted twice, and takes out what came from a WhatsApp status. True: something changed.
    pub fn tidy(&mut self, now: i64) -> bool {
        let n = self.items.len();
        self.items.retain(|i| {
            i.hand
                || !i
                    .source
                    .as_ref()
                    .is_some_and(|s| super::a_broadcast(&s.chat))
        });
        let today = At::ms(now).day;
        let mut at = 0;
        while at < self.items.len() {
            let new = self.items[at].clone();
            let old = self.items[..at].iter().position(|o| {
                new.open()
                    && !new.hand
                    && o.made != new.made
                    && (moved(o, &new, today) || once_more(o, &new))
            });
            match old {
                Some(o) => {
                    self.items[o].take(&new, true);
                    self.items[o].source = new.source;
                    self.items[o].changed = now;
                    self.items.remove(at);
                }
                None => at += 1,
            }
        }
        n != self.items.len()
    }

    /// what is to be said now about what comes, each once
    pub fn reminders(&mut self, now: At) -> Vec<(Item, String)> {
        let before = self.settings.before;
        let mut out = vec![];
        for i in self.items.iter_mut().filter(|i| i.open()) {
            i.again(now, false);
            let mut due: Vec<(&str, i64, i64, String)> = vec![];
            if i.exact {
                if let Some(s) = i.start() {
                    // without a time: in the morning
                    let at = if i.time.is_empty() {
                        s.day * 1440 + 480
                    } else {
                        s.total()
                    };
                    due.push(("tepat", at, at + 240, String::new()));
                }
            } else if i.kind == Kind::Plan {
                if let Some(s) = i.start() {
                    let evening = (s.day - 1) * 1440 + 19 * 60;
                    due.push(("malam", evening, evening + 240, "Besok".into()));
                    if !i.time.is_empty() && before > 0 {
                        let left = s.total() - now.total();
                        let say = if left >= 90 {
                            format!("{} jam lagi", (left as f64 / 60.0).round())
                        } else {
                            format!("{left} menit lagi")
                        };
                        due.push(("jam", s.total() - before, s.total(), say));
                    }
                }
            } else if let Some(d) = dates::day_of(&i.due) {
                for (k, n, say) in [
                    ("h3", 3, "Batasnya 3 hari lagi"),
                    ("h1", 1, "Batasnya besok"),
                ] {
                    let at = (d - n) * 1440 + 9 * 60;
                    due.push((k, at, at + 720, say.into()));
                }
            }
            for (key, from, until, say) in due {
                if !(from..until).contains(&now.total()) || i.reminded.iter().any(|r| r == key) {
                    continue;
                }
                i.reminded.push(key.into());
                // written down only just now: it is not news (but a reminder in ten minutes is)
                if i.exact || At::ms(i.made).total() < from - 30 {
                    out.push((i.clone(), say));
                }
            }
            i.again(now, true);
        }
        out
    }

    /// open items whose day is in [from, to], in order
    pub fn between(&self, from: i64, to: i64) -> Vec<&Item> {
        let mut l: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| i.open())
            .filter(|i| {
                i.day().is_some_and(|d| {
                    let end = dates::day_of(&i.until_date).unwrap_or(d);
                    d <= to && end >= from
                })
            })
            .collect();
        l.sort_by_key(|i| (i.day(), i.time.clone()));
        l
    }
}

/// from the same person: the same chat, and in a group the same one in it; or the same name in another chat
fn same_person(a: &Item, b: &Item) -> bool {
    let (Some(a), Some(b)) = (&a.source, &b.source) else {
        return false;
    };
    let mine = |s: &str| s.is_empty() || s == "Saya";
    if a.room == b.room {
        return a.who == b.who || mine(&a.who) || mine(&b.who);
    }
    a.who == b.who && !mine(&a.who) && a.who != "Seseorang"
}

/// the same thing on the same day
fn once_more(o: &Item, n: &Item) -> bool {
    o.open()
        && !o.hand
        && o.kind == n.kind
        && same_person(o, n)
        && (&o.date, &o.due) == (&n.date, &n.due)
        && alike(&o.title, &n.title) > 0.6
}

/// Is `n` what the same person said of `o` before, now on another day less than a week away? A week or more apart it is
/// another one (a meeting that comes every Monday), and so it is where they say "juga" or "lagi".
fn moved(o: &Item, n: &Item, today: i64) -> bool {
    let day = |i: &Item| i.day();
    let (Some(was), Some(is)) = (day(o), day(n)) else {
        return false;
    };
    let also = n.source.as_ref().is_some_and(|s| {
        let t = s.text.to_lowercase();
        [
            "juga",
            "lagi",
            "selain",
            "satu lagi",
            "kedua",
            "dua kali",
            "tambahan",
        ]
        .iter()
        .any(|w| {
            t.split(|c: char| !c.is_alphanumeric()).any(|x| x == *w)
                || w.contains(' ') && t.contains(w)
        })
    });
    let place = o.place.is_empty() || n.place.is_empty() || alike(&o.place, &n.place) > 0.4;
    o.open()
        && !o.hand
        && o.every.is_empty()
        && matches!(o.kind, Kind::Plan | Kind::Task)
        && o.kind == n.kind
        && was != is
        && (was - is).abs() < 7
        && was >= today
        && !also
        && place
        && same_person(o, n)
        && alike(&o.title, &n.title) > 0.6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_that_is_done() {
        let mut d = Data::default();
        let add = |d: &mut Data, t: &str| {
            d.add_work("PZ".into(), "2026-12-28".into(), t.into(), "!a".into())
        };
        add(&mut d, "HDD dicek.");
        add(&mut d, "Bertemu di KFC.");
        assert_eq!(d.work.len(), 1);
        assert!(d.mark_work("PZ", "2026-12-28", "lain", "selesai").is_err());
        // the page shows an older one: it is the same day's all the same
        d.mark_work("PZ", "2026-12-28", "HDD dicek.", "selesai")
            .unwrap();
        // what comes after that is new
        add(&mut d, "Proposal dikirim.");
        assert_eq!(
            (d.work.len(), d.work[1].text.as_str()),
            (2, "Proposal dikirim.")
        );
        d.mark_work("PZ", "2026-12-28", "HDD dicek.", "buka")
            .unwrap();
        assert!(d.work[0].state.is_empty());
        d.mark_work("PZ", "2026-12-28", "HDD dicek.", "hapus")
            .unwrap();
        assert_eq!(d.work.len(), 1);
    }

    fn found(kind: Kind, title: &str, date: &str, time: &str) -> Found {
        Found {
            what: What::New,
            id: String::new(),
            item: Item {
                kind,
                title: title.into(),
                date: date.into(),
                time: time.into(),
                ..Item::default()
            },
            lines: vec![0],
        }
    }

    #[test]
    fn what_one_person_moves_is_one_note() {
        let day = |d: &str| dates::day_of(d).unwrap() * 1440 * 60_000;
        let now = day("2026-12-27");
        let src = |who: &str, text: &str| Source {
            room: "!pz".into(),
            chat: "PZ".into(),
            who: who.into(),
            text: text.into(),
            ..Source::default()
        };
        let mut d = Data::default();
        let mut a = found(Kind::Plan, "Meetup", "2026-12-28", "14:00");
        a.item.place = "KFC Cikini".into();
        let Some(Change::Added(id)) = d.put(a, src("PZ", "senin jam 2 di KFC Cikini"), "", now)
        else {
            panic!()
        };
        let mut b = found(Kind::Plan, "Meetup PZ", "2026-12-29", "14:00");
        b.item.place = "KFC Cikini, Jakarta Pusat".into();
        assert_eq!(
            d.put(b.clone(), src("PZ", "jadinya selasa ya"), "", now + 1),
            Some(Change::Changed(id.clone()))
        );
        assert_eq!((d.items.len(), d.items[0].date.as_str()), (1, "2026-12-29"));
        // another one, somebody else's, and one a week later stay apart
        let at = |t: &str| found(Kind::Plan, "Meetup", t, "14:00");
        assert!(matches!(
            d.put(at("2026-12-31"), src("PZ", "kamis juga ya"), "", now + 2),
            Some(Change::Added(_))
        ));
        assert!(matches!(
            d.put(at("2027-01-07"), src("PZ", "kamis depannya"), "", now + 3),
            Some(Change::Added(_))
        ));
        let mut other = src("Rina", "rabu meetup");
        other.room = "!rina".into();
        assert!(matches!(
            d.put(at("2026-12-30"), other, "", now + 4),
            Some(Change::Added(_))
        ));
        assert_eq!(d.items.len(), 4);
        // two in one message are two
        let mut e = Data::default();
        for t in ["2026-12-28", "2026-12-30"] {
            assert!(matches!(
                e.put(at(t), src("PZ", "senin dan rabu"), "", now),
                Some(Change::Added(_))
            ));
        }
        // what was written down twice before
        let mut o = Data::default();
        for (n, (t, dt, chat)) in [
            ("Meetup", "2026-12-28", "PZ"),
            ("Meetup PZ", "2026-12-29", "PZ"),
            (
                "Perjalanan ke Bandung",
                "2026-12-30",
                "WhatsApp Status Broadcast",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            o.items.push(Item {
                id: n.to_string(),
                source: Some(Source {
                    chat: chat.into(),
                    ..src("PZ", "")
                }),
                made: n as i64,
                ..found(Kind::Plan, t, dt, "14:00").item
            });
        }
        assert!(o.tidy(now) && !o.tidy(now));
        assert_eq!((o.items.len(), o.items[0].date.as_str()), (1, "2026-12-29"));
    }

    #[test]
    fn found_things_are_kept_once() {
        let mut d = Data::default();
        let src = Source {
            room: "!a".into(),
            ..Source::default()
        };
        let Some(Change::Added(id)) = d.put(
            found(
                Kind::Plan,
                "Rapat proposal dengan Pak Andi",
                "2026-12-28",
                "",
            ),
            src.clone(),
            "",
            1,
        ) else {
            panic!()
        };
        // told again, with the time
        assert_eq!(
            d.put(
                found(Kind::Plan, "Rapat proposal", "2026-12-28", "10:00"),
                src.clone(),
                "",
                2
            ),
            Some(Change::Changed(id.clone()))
        );
        assert_eq!(d.item(&id).unwrap().time, "10:00");
        assert_eq!(
            d.put(
                found(Kind::Plan, "Rapat proposal", "2026-12-28", "10:00"),
                src.clone(),
                "",
                3
            ),
            None
        );
        // another day is another plan
        assert!(matches!(
            d.put(
                found(Kind::Plan, "Rapat proposal", "2027-01-04", "10:00"),
                src.clone(),
                "",
                4
            ),
            Some(Change::Added(_))
        ));
        // moved, then cancelled
        let mut f = found(Kind::Plan, "", "2026-12-29", "");
        f.what = What::Change;
        f.id = id.clone();
        assert_eq!(
            d.put(f.clone(), src.clone(), "", 5),
            Some(Change::Changed(id.clone()))
        );
        assert_eq!(
            d.item(&id).unwrap().line(),
            "jadwal \"Rapat proposal dengan Pak Andi\" 2026-12-29 10:00"
        );
        f.what = What::Cancel;
        assert_eq!(
            d.put(f, src.clone(), "", 6),
            Some(Change::Cancelled(id.clone()))
        );
        // it does not come back by itself
        assert_eq!(
            d.put(
                found(Kind::Plan, "Rapat proposal", "2026-12-29", "10:00"),
                src,
                "",
                7
            ),
            None
        );
        assert_eq!(d.items.len(), 2);
    }

    #[test]
    fn reminders_come_once_and_in_time() {
        let mut d = Data::default();
        let at = |s: &str| At::read(s).unwrap();
        let day = |s: &str| (at(s).total() - crate::util::local_offset()) * 60_000;
        d.put(
            found(Kind::Plan, "Demo", "2026-12-28", "10:00"),
            Source::default(),
            "",
            day("2026-12-25 09:00"),
        );
        let mut l = found(Kind::Chance, "Lomba esai", "", "");
        l.item.due = "2026-12-31".into();
        d.put(l, Source::default(), "", day("2026-12-25 09:00"));
        let mut say = |s: &str| {
            d.reminders(at(s))
                .into_iter()
                .map(|(i, w)| format!("{}: {w}", i.title))
                .collect::<Vec<_>>()
                .join("; ")
        };
        assert_eq!(say("2026-12-27 18:59"), "");
        assert_eq!(say("2026-12-27 19:01"), "Demo: Besok");
        assert_eq!(say("2026-12-27 19:02"), "");
        assert_eq!(
            say("2026-12-28 09:10"),
            "Demo: 50 menit lagi; Lomba esai: Batasnya 3 hari lagi"
        );
        // the PC was off when it was due
        assert_eq!(say("2026-12-30 22:00"), "");
        assert_eq!(say("2026-12-28 10:10"), "");
    }

    #[test]
    fn at_the_very_time_and_again() {
        let mut d = Data::default();
        let at = |s: &str| At::read(s).unwrap();
        for (t, date, time, every) in [
            ("Bayar listrik", "2026-12-26", "07:00", ""),
            ("Vitamin", "2026-12-25", "21:00", "hari"),
            ("Kos", "2027-01-31", "08:00", "bulan"),
        ] {
            d.items.push(Item {
                title: t.into(),
                date: date.into(),
                time: time.into(),
                every: every.into(),
                exact: true,
                ..Item::default()
            });
        }
        let mut say = |s: &str| {
            d.reminders(at(s))
                .into_iter()
                .map(|(i, _)| i.title)
                .collect::<Vec<_>>()
                .join("; ")
        };
        assert_eq!(say("2026-12-25 20:59"), "");
        assert_eq!(say("2026-12-25 21:00"), "Vitamin");
        assert_eq!(say("2026-12-25 21:01"), "");
        assert_eq!(say("2026-12-26 07:00"), "Bayar listrik");
        assert_eq!(say("2026-12-26 21:03"), "Vitamin");
        // the PC was off for days: only today's
        assert_eq!(say("2026-12-30 21:30"), "Vitamin");
        assert_eq!(say("2027-01-31 08:00"), "Kos");
        assert_eq!(d.items[2].date, "2027-02-28");
    }

    #[test]
    fn proposals_only_when_asked_for_also_after_an_update() {
        let d: Data = serde_json::from_str(r#"{"settings":{"suggests":true}}"#).unwrap();
        assert!(!d.settings.suggests && d.settings.styles && d.ways.is_empty());
        let d: Data = serde_json::from_str(r#"{"settings":{"suggests_unasked":true}}"#).unwrap();
        assert!(d.settings.suggests);
    }

    #[test]
    fn which_chats_are_read() {
        let mut d = Data::default();
        assert!(!d.may_read("!a"));
        d.settings.chats.insert(
            "!a".into(),
            Chat {
                read: Some(true),
                ..Chat::default()
            },
        );
        assert!(!d.may_read("!a"));
        d.settings.reads = "pilihan".into();
        assert!(d.may_read("!a") && !d.may_read("!b"));
        d.settings.reads = "semua".into();
        d.settings.chats.get_mut("!a").unwrap().read = Some(false);
        assert!(!d.may_read("!a") && d.may_read("!b"));
    }
}
