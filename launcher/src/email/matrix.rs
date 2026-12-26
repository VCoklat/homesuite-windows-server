//! The chat server, spoken to as the bot, as a sender's own chat user (@email_...), or as the person
//! on this server (the double puppet the other bridges use too).
use std::time::Duration;

use http_body_util::BodyExt;
use hyper::{header, Method, Request};
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::{json, Value};

use crate::web::{full, Body};

pub const TAG: &str = "u.homesuite.email";

#[derive(Debug)]
pub struct MxError {
    pub status: u16,
    pub code: String,
    pub text: String,
}

impl std::fmt::Display for MxError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} {} {}", self.status, self.code, self.text)
    }
}

type Result<T> = std::result::Result<T, MxError>;

/// who does it
#[derive(Clone, Copy)]
pub enum As<'a> {
    /// the bot or a sender's chat user
    Ours(&'a str),
    /// the person on this server
    Person(&'a str),
}

pub struct Matrix {
    base: String,
    pub server: String,
    token: String,
    puppet: String,
    client: Client<HttpConnector, Body>,
}

/// a word in an address
pub fn enc(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

impl Matrix {
    pub fn new(port: u16, server: String, token: String, puppet: String) -> Matrix {
        Matrix {
            base: format!("http://127.0.0.1:{port}"),
            server,
            token,
            puppet,
            client: Client::builder(TokioExecutor::new()).build_http(),
        }
    }

    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn bot(&self) -> String {
        format!("@emailbot:{}", self.server)
    }

    /// the address of a chat user (user_of the other way round)
    pub fn address_of(&self, user: &str) -> Option<String> {
        let l = user.strip_prefix("@email_")?;
        let l = l.strip_suffix(&format!(":{}", self.server))?;
        let l = l.replace('%', "%25").replace('=', "%");
        percent_encoding::percent_decode_str(&l)
            .decode_utf8()
            .ok()
            .map(|a| a.into_owned())
    }

    /// the chat user of an address: @email_budi=40contoh.id:home.lan
    pub fn user_of(&self, address: &str) -> String {
        let mut l = String::from("@email_");
        for b in address.to_lowercase().bytes() {
            if b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'.' | b'_' | b'-' | b'+')
            {
                l.push(b as char);
            } else {
                l.push_str(&format!("={b:02x}"));
            }
        }
        l.truncate(200);
        format!("{l}:{}", self.server)
    }

    async fn once(
        &self,
        who: As<'_>,
        method: &Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        let (token, user) = match who {
            As::Ours(u) => (&self.token, u),
            As::Person(u) => (&self.puppet, u),
        };
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut r = Request::builder()
            .method(method)
            .uri(format!("{}{path}{sep}user_id={}", self.base, enc(user)))
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        if body.is_some() {
            r = r.header(header::CONTENT_TYPE, "application/json");
        }
        let fail = |text: String| MxError {
            status: 0,
            code: String::new(),
            text,
        };
        let r = r
            .body(full(body.map(|b| b.to_string()).unwrap_or_default()))
            .map_err(|e| fail(e.to_string()))?;
        let ask = async {
            let r = self.client.request(r).await.map_err(|e| e.to_string())?;
            let status = r.status().as_u16();
            let b = r.into_body().collect().await.map_err(|e| e.to_string())?;
            Ok::<_, String>((status, b.to_bytes()))
        };
        let (status, b) = tokio::time::timeout(Duration::from_secs(90), ask)
            .await
            .map_err(|_| fail("no answer".into()))?
            .map_err(fail)?;
        let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(v);
        }
        Err(MxError {
            status,
            code: v["errcode"].as_str().unwrap_or("").into(),
            text: v["error"].as_str().unwrap_or("").into(),
        })
    }

    /// asks until the chat server answers: it may be starting, or stopped for a backup
    pub async fn call(
        &self,
        who: As<'_>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let mut pause = 1;
        loop {
            match self.once(who, &method, path, body.as_ref()).await {
                Err(e) if e.status == 0 || e.status == 429 || e.status >= 500 => {
                    if pause > 1000 {
                        return Err(e);
                    }
                    tokio::time::sleep(Duration::from_secs(pause.min(20))).await;
                    pause *= 2;
                }
                r => return r,
            }
        }
    }

    pub async fn register(&self, user: &str) -> Result<()> {
        let local = user[1..].split(':').next().unwrap_or("");
        let body = json!({"type": "m.login.application_service", "username": local, "inhibit_login": true});
        match self
            .call(
                As::Ours(user),
                Method::POST,
                "/_matrix/client/v3/register",
                Some(body),
            )
            .await
        {
            Err(e) if e.code != "M_USER_IN_USE" => Err(e),
            _ => Ok(()),
        }
    }

    pub async fn set_name(&self, user: &str, name: &str) -> Result<()> {
        let path = format!("/_matrix/client/v3/profile/{}/displayname", enc(user));
        self.call(
            As::Ours(user),
            Method::PUT,
            &path,
            Some(json!({"displayname": name})),
        )
        .await
        .map(|_| ())
    }

    /// a chat of `user` with the person, who is in it at once
    pub async fn open_chat(
        &self,
        user: &str,
        person: &str,
        name: &str,
        about: &str,
        tag: Option<&str>,
    ) -> Result<String> {
        let body = json!({
            "preset": "trusted_private_chat", "is_direct": true, "invite": [person],
            "name": name, "topic": about, "creation_content": {"m.federate": false},
        });
        let r = self
            .call(
                As::Ours(user),
                Method::POST,
                "/_matrix/client/v3/createRoom",
                Some(body),
            )
            .await?;
        let room = r["room_id"].as_str().unwrap_or("").to_string();
        // without the double puppet it stays an invitation
        let joined = self
            .call(
                As::Person(person),
                Method::POST,
                &format!("/_matrix/client/v3/join/{}", enc(&room)),
                Some(json!({})),
            )
            .await;
        if let Err(e) = joined {
            println!("a chat stays an invitation: {e}");
        } else if let Some(t) = tag {
            let _ = self.tag(person, &room, t).await;
        }
        Ok(room)
    }

    pub async fn tag(&self, person: &str, room: &str, tag: &str) -> Result<()> {
        let path = format!(
            "/_matrix/client/v3/user/{}/rooms/{}/tags/{}",
            enc(person),
            enc(room),
            enc(tag)
        );
        self.call(As::Person(person), Method::PUT, &path, Some(json!({})))
            .await
            .map(|_| ())
    }

    pub async fn rename(&self, user: &str, room: &str, name: &str) -> Result<()> {
        let path = format!("/_matrix/client/v3/rooms/{}/state/m.room.name/", enc(room));
        self.call(
            As::Ours(user),
            Method::PUT,
            &path,
            Some(json!({"name": name})),
        )
        .await
        .map(|_| ())
    }

    pub async fn join(&self, user: &str, room: &str) -> Result<()> {
        let path = format!("/_matrix/client/v3/join/{}", enc(room));
        self.call(As::Ours(user), Method::POST, &path, Some(json!({})))
            .await
            .map(|_| ())
    }

    pub async fn leave(&self, user: &str, room: &str) {
        let path = format!("/_matrix/client/v3/rooms/{}/leave", enc(room));
        let _ = self
            .call(As::Ours(user), Method::POST, &path, Some(json!({})))
            .await;
    }

    /// sends an event; the same `txn` twice is one event. `at`: when it was written (ms)
    pub async fn send(
        &self,
        user: &str,
        room: &str,
        kind: &str,
        txn: &str,
        content: Value,
        at: Option<i64>,
    ) -> Result<String> {
        let mut path = format!(
            "/_matrix/client/v3/rooms/{}/send/{kind}/{}",
            enc(room),
            enc(txn)
        );
        if let Some(t) = at {
            path.push_str(&format!("?ts={t}"));
        }
        let r = self
            .call(As::Ours(user), Method::PUT, &path, Some(content))
            .await?;
        Ok(r["event_id"].as_str().unwrap_or("").to_string())
    }

    /// marks a chat as read up to an event, for the person
    pub async fn read(&self, person: &str, room: &str, event: &str) -> Result<()> {
        let path = format!(
            "/_matrix/client/v3/rooms/{}/receipt/m.read/{}",
            enc(room),
            enc(event)
        );
        self.call(As::Person(person), Method::POST, &path, Some(json!({})))
            .await
            .map(|_| ())
    }

    pub async fn members(&self, who: As<'_>, room: &str) -> Vec<String> {
        let path = format!("/_matrix/client/v3/rooms/{}/joined_members", enc(room));
        match self.call(who, Method::GET, &path, None).await {
            Ok(v) => v["joined"]
                .as_object()
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default(),
            Err(_) => vec![],
        }
    }

    /// a chat a sender's user has with this person already
    pub async fn chat_with(&self, user: &str, person: &str) -> Option<String> {
        let v = self
            .call(
                As::Ours(user),
                Method::GET,
                "/_matrix/client/v3/joined_rooms",
                None,
            )
            .await
            .ok()?;
        for r in v["joined_rooms"].as_array()?.iter().rev() {
            let room = r.as_str()?;
            if self
                .members(As::Ours(user), room)
                .await
                .iter()
                .any(|m| m == person)
            {
                return Some(room.to_string());
            }
        }
        None
    }

    /// the newest events of a chat, the newest first
    pub async fn newest(&self, user: &str, room: &str) -> Vec<Value> {
        let path = format!(
            "/_matrix/client/v3/rooms/{}/messages?dir=b&limit=60",
            enc(room)
        );
        match self.call(As::Ours(user), Method::GET, &path, None).await {
            Ok(mut v) => match v["chunk"].take() {
                Value::Array(l) => l,
                _ => vec![],
            },
            Err(_) => vec![],
        }
    }

    pub async fn event(&self, user: &str, room: &str, event: &str) -> Result<Value> {
        let path = format!(
            "/_matrix/client/v3/rooms/{}/event/{}",
            enc(room),
            enc(event)
        );
        self.call(As::Ours(user), Method::GET, &path, None).await
    }

    /// puts a file on the chat server: its address (mxc://server/id)
    pub async fn upload(
        &self,
        user: &str,
        name: &str,
        mime: &str,
        b: Vec<u8>,
    ) -> std::result::Result<String, String> {
        let r = Request::builder()
            .method(Method::POST)
            .uri(format!(
                "{}/_matrix/media/v3/upload?filename={}&user_id={}",
                self.base,
                enc(name),
                enc(user)
            ))
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .header(header::CONTENT_TYPE, mime)
            .body(full(b))
            .map_err(|e| e.to_string())?;
        let r = self.client.request(r).await.map_err(|e| e.to_string())?;
        let status = r.status();
        let b = r.into_body().collect().await.map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_slice(&b.to_bytes()).unwrap_or(Value::Null);
        v["content_uri"]
            .as_str()
            .map(str::to_string)
            .ok_or(format!("{status} {}", v["error"].as_str().unwrap_or("")))
    }

    /// a file someone put in a chat (mxc://server/id)
    pub async fn file(&self, user: &str, mxc: &str) -> std::result::Result<Vec<u8>, String> {
        let id = mxc
            .strip_prefix("mxc://")
            .ok_or("not a file of this server")?;
        let (server, id) = id.split_once('/').ok_or("not a file of this server")?;
        let r = Request::builder()
            .uri(format!(
                "{}/_matrix/client/v1/media/download/{}/{}?user_id={}",
                self.base,
                enc(server),
                enc(id),
                enc(user)
            ))
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .body(full(""))
            .map_err(|e| e.to_string())?;
        let r = self.client.request(r).await.map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!("{}", r.status()));
        }
        let b = r.into_body().collect().await.map_err(|e| e.to_string())?;
        Ok(b.to_bytes().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_users() {
        let m = Matrix::new(1, "home.lan".into(), String::new(), String::new());
        for a in [
            "budi@contoh.id",
            "a+b_c.d-e@x.co",
            "aneh%=x/y@x.id",
            "é@x.id",
            "",
        ] {
            let u = m.user_of(a);
            assert!(u[1..]
                .split(':')
                .next()
                .unwrap()
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"=._-+".contains(&b)));
            assert_eq!(m.address_of(&u).as_deref(), Some(a), "{u}");
        }
        assert_eq!(
            m.user_of("Budi@Contoh.id"),
            "@email_budi=40contoh.id:home.lan"
        );
        assert_eq!(m.address_of("@dedy:home.lan"), None);
    }
}
