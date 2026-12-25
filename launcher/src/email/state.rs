//! What the email part remembers (data\chat\email\email.json): the accounts, how far each inbox was
//! read, the chat of each sender, and answers still to be sent.
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::mail::Address;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub accounts: BTreeMap<String, Account>,
    /// by "person sender's address"
    pub rooms: BTreeMap<String, Room>,
    /// each person's chat with the bot
    pub bots: BTreeMap<String, String>,
    pub outbox: Vec<Outgoing>,
    /// events that were sent as mail, the newest last
    pub sent: VecDeque<String>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub id: String,
    /// whose chats it fills (@dedy:home.lan)
    pub owner: String,
    pub email: String,
    /// the name others see on mails sent from here
    pub name: String,
    pub secret: String,
    pub imap: (String, u16),
    pub smtp: (String, u16),
    pub uidvalidity: u64,
    pub last_uid: u32,
    /// when the newest mail that was brought arrived
    pub last_time: i64,
    /// days of older mail still to bring in (a new account)
    pub days: Option<u32>,
    /// the server refused the password: what it said
    pub refused: Option<String>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Room {
    pub id: String,
    pub owner: String,
    pub address: String,
    pub name: String,
    /// mails from this address carry several names (a service that writes for many people)
    pub mixed: bool,
    pub last: Option<About>,
    /// the newest mail's event
    pub event: String,
    pub unseen: Vec<Unseen>,
}

/// what an answer to a mail needs; it stands in the mail's chat event too
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub account: String,
    pub id: String,
    pub refs: Vec<String>,
    pub subject: String,
    pub to: Vec<Address>,
    /// the others who got it (for !semua)
    pub others: Vec<Address>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Unseen {
    pub account: String,
    pub validity: u64,
    pub uid: u32,
    /// when it came into the chat (ms)
    pub at: i64,
    /// read in the chat, not yet marked on the mail server
    #[serde(default)]
    pub read: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Outgoing {
    pub event: String,
    /// key in rooms
    pub to: String,
    pub content: Value,
    /// not before (ms)
    pub due: i64,
    #[serde(default)]
    pub tries: u32,
}

impl State {
    pub fn load(file: &Path) -> State {
        let Ok(b) = std::fs::read(file) else {
            return State::default();
        };
        match serde_json::from_slice(&b) {
            Ok(s) => s,
            Err(e) => {
                // never over what may still be saved by hand
                let kept = file.with_extension("rusak.json");
                println!("{}: {e}; kept as {}", file.display(), kept.display());
                let _ = std::fs::rename(file, kept);
                State::default()
            }
        }
    }

    pub fn save(&self, file: &Path) {
        let tmp = file.with_extension("tmp");
        let r = serde_json::to_vec(self)
            .map_err(std::io::Error::other)
            .and_then(|b| private(&tmp, &b))
            .and_then(|_| std::fs::rename(&tmp, file));
        if let Err(e) = r {
            println!("{} could not be written: {e}", file.display());
        }
    }

    /// passwords that came along from another PC are locked to this one again
    pub fn lock_again(&mut self) -> bool {
        let mut changed = false;
        for a in self.accounts.values_mut() {
            if let Some(locked) = lock_here(&a.secret) {
                a.secret = locked;
                changed = true;
            }
        }
        changed
    }

    /// this person's chats with this id
    pub fn room_of(&mut self, id: &str) -> Option<(String, &mut Room)> {
        self.rooms
            .iter_mut()
            .find(|(_, r)| r.id == id)
            .map(|(k, r)| (k.clone(), r))
    }
}

/// writes a file only this user can read
fn private(file: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    let mut f = o.open(file)?;
    f.write_all(b)?;
    f.sync_all()
}

/// a file with locked words (the mail passwords, the assistant's keys) for another PC: with the words as they are, for
/// only this one can read them otherwise
pub fn movable(file: &[u8]) -> Option<Vec<u8>> {
    fn open(v: &mut Value) {
        match v {
            Value::String(s) if s.starts_with("pc:") => {
                if let Some(word) = unlock(s) {
                    *s = format!("b64:{}", STANDARD.encode(word));
                }
            }
            Value::Array(l) => l.iter_mut().for_each(open),
            Value::Object(o) => o.values_mut().for_each(open),
            _ => {}
        }
    }
    let mut v: Value = serde_json::from_slice(file).ok()?;
    open(&mut v);
    serde_json::to_vec(&v).ok()
}

/// one that came along from another PC is locked to this one again
pub fn lock_here(s: &str) -> Option<String> {
    if !cfg!(windows) || !s.starts_with("b64:") {
        return None;
    }
    unlock(s).and_then(|p| lock(&p))
}

/// a password as it is written down: on Windows only this PC can read it (a backup or a copied folder
/// gives nothing away), elsewhere the file's rights protect it
pub fn lock(pass: &str) -> Option<String> {
    #[cfg(windows)]
    return dpapi(pass.as_bytes(), true).map(|b| format!("pc:{}", STANDARD.encode(b)));
    #[cfg(not(windows))]
    Some(format!("b64:{}", STANDARD.encode(pass)))
}

pub fn unlock(s: &str) -> Option<String> {
    let (kind, b) = s.split_once(':')?;
    let b = STANDARD.decode(b).ok()?;
    let b = match kind {
        "b64" => b,
        #[cfg(windows)]
        "pc" => dpapi(&b, false)?,
        _ => return None,
    };
    String::from_utf8(b).ok()
}

/// Windows' own vault for programs' secrets, for every user of this PC (HomeSuite may run as a service)
#[cfg(windows)]
fn dpapi(b: &[u8], lock: bool) -> Option<Vec<u8>> {
    use std::ptr::null;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_LOCAL_MACHINE,
        CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let data = CRYPT_INTEGER_BLOB {
        cbData: b.len() as u32,
        pbData: b.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let flags = CRYPTPROTECT_LOCAL_MACHINE | CRYPTPROTECT_UI_FORBIDDEN;
    unsafe {
        let ok = if lock {
            CryptProtectData(&data, null(), null(), null(), null(), flags, &mut out)
        } else {
            CryptUnprotectData(
                &data,
                std::ptr::null_mut(),
                null(),
                null(),
                null(),
                flags,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_come_back() {
        let l = lock("abcd efgh ★").unwrap();
        assert!(!l.contains("abcd"));
        assert_eq!(unlock(&l).as_deref(), Some("abcd efgh ★"));
        assert_eq!(unlock("pc:!!"), None);
        assert_eq!(unlock(""), None);
        // to another PC and back under lock there
        let mut s = State::default();
        s.accounts.insert(
            "a".into(),
            Account {
                secret: l.clone(),
                email: "a@b.id".into(),
                last_uid: 7,
                ..Default::default()
            },
        );
        s.accounts.insert(
            "b".into(),
            Account {
                secret: "pc:!!".into(),
                ..Default::default()
            },
        );
        let mut there: State =
            serde_json::from_slice(&movable(&serde_json::to_vec(&s).unwrap()).unwrap()).unwrap();
        assert!(
            there.accounts["a"].secret.starts_with("b64:") && there.accounts["a"].last_uid == 7
        );
        assert_eq!(there.accounts["b"].secret, "pc:!!");
        assert_eq!(there.lock_again(), cfg!(windows));
        assert_eq!(
            unlock(&there.accounts["a"].secret).as_deref(),
            Some("abcd efgh ★")
        );
        assert_eq!(there.accounts["a"].secret.starts_with("pc:"), cfg!(windows));
    }

    #[test]
    fn it_is_kept() {
        let d = std::env::temp_dir().join(format!("hs-email-{}", crate::util::random_token(6)));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("email.json");
        let mut s = State::load(&f);
        s.accounts.insert(
            "a".into(),
            Account {
                email: "dedy@contoh.id".into(),
                last_uid: 7,
                ..Default::default()
            },
        );
        s.save(&f);
        s.save(&f); // over the older one
        assert_eq!(State::load(&f).accounts["a"].last_uid, 7);
        // a file cut short is set aside, not written over
        std::fs::write(&f, b"{\"accounts\":").unwrap();
        assert!(State::load(&f).accounts.is_empty());
        assert!(d.join("email.rusak.json").exists() && !f.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
