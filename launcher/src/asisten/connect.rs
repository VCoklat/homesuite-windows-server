//! Services that the person connected, Canva or Notion for example: remote servers that speak MCP. Signing in goes by
//! OAuth in the person's own browser; HomeSuite never sees the password. What a service can do is offered to the model
//! when the work is about it, and whatever changes something there is asked about first.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::sync::Mutex;
use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::email::matrix::enc;
use crate::email::state::{lock, unlock};

/// the last one with a handshake, and the first without
const OLD: &str = "2025-11-25";
const NEW: &str = "2026-07-28";
/// an answer may be so long
const LARGE: u64 = 12 << 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub id: String,
    pub name: String,
    pub url: String,
    pub off: bool,
    /// whom the service knows us as; given by hand, or by the service itself
    pub client: String,
    /// the server that signs in, by its own name, and where it hands out the keys
    pub issuer: String,
    pub token_url: String,
    pub scope: String,
    /// the secret goes in the head and not in the form
    pub basic: bool,
    /// locked (email::state::lock)
    pub secret: String,
    pub access: String,
    pub refresh: String,
    /// until when the key is good (ms); 0: not said
    pub until: i64,
    /// it speaks without a handshake
    pub modern: bool,
    pub tools: Vec<Value>,
}

/// a sign-in that has begun and waits for the person's browser
pub struct Pending {
    link: Link,
    verifier: String,
    state: String,
    back: String,
    /// the service promised to say who it is
    iss: bool,
}

pub enum Begun {
    Ready(Box<Link>),
    SignIn(String, Box<Pending>),
}

enum Fail {
    /// a key is missing or old; what the service says of it
    Key(String),
    /// the session is over
    Gone,
    Other(String),
}

impl From<Fail> for String {
    fn from(f: Fail) -> String {
        match f {
            Fail::Key(_) => "layanannya minta masuk lagi. Sambungkan ulang di halaman Asisten > Atur > Layanan tersambung".into(),
            Fail::Gone => "sesinya habis".into(),
            Fail::Other(e) => e,
        }
    }
}

/// https, or this very PC
fn safe(url: &str) -> Result<&str, String> {
    let here = ["http://127.0.0.1:", "http://localhost:"];
    if url.starts_with("https://") || here.iter().any(|h| url.starts_with(h)) {
        Ok(url)
    } else {
        Err(format!("alamatnya harus https: {url}"))
    }
}

/// "https://a.b/c/d" > ("https://a.b", "/c/d")
fn split(url: &str) -> (&str, &str) {
    let from = url.find("://").map_or(0, |i| i + 3);
    match url[from..].find(['/', '?', '#']) {
        Some(i) => (
            &url[..from + i],
            url[from + i..]
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .trim_end_matches('/'),
        ),
        None => (url, ""),
    }
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(secs))
        // a key goes to nobody else
        .redirects(0)
        .try_proxy_from_env(true)
        .build()
}

fn get(url: &str) -> Option<Value> {
    let r = agent(20)
        .get(safe(url).ok()?)
        .set("accept", "application/json")
        .call()
        .ok()?;
    if r.status() != 200 {
        return None;
    }
    serde_json::from_reader(r.into_reader().take(1 << 20)).ok()
}

/// one value out of `Bearer resource_metadata="...", scope="..."`
fn part(head: &str, key: &str) -> Option<String> {
    let mut rest = head;
    while let Some(i) = rest.find(key) {
        let before = rest[..i].chars().next_back();
        let t = rest[i + key.len()..].trim_start();
        if let Some(t) = t
            .strip_prefix('=')
            .filter(|_| !before.is_some_and(|c| c.is_alphanumeric() || c == '_'))
        {
            let t = t.trim_start();
            return Some(match t.strip_prefix('"') {
                Some(t) => t.split('"').next().unwrap_or("").into(),
                None => t.split([',', ' ']).next().unwrap_or("").into(),
            });
        }
        rest = &rest[i + key.len()..];
    }
    None
}

/// the answer to request `id` in what a server sends, which may be a stream with other things in between
fn answer_in(from: impl Read, stream: bool, id: u64) -> Result<Value, Fail> {
    let bad = |e: String| Fail::Other(format!("jawaban layanannya tidak terbaca: {e}"));
    let mut from = BufReader::new(from.take(LARGE));
    if !stream {
        let mut t = String::new();
        from.read_to_string(&mut t)
            .map_err(|e| bad(e.to_string()))?;
        if t.trim().is_empty() {
            return Ok(Value::Null);
        }
        return serde_json::from_str(&t).map_err(|e| bad(e.to_string()));
    }
    let (mut line, mut data) = (String::new(), String::new());
    loop {
        line.clear();
        let n = from.read_line(&mut line).map_err(|e| bad(e.to_string()))?;
        let l = line.trim_end();
        if let Some(d) = l.strip_prefix("data:") {
            data.push_str(d.strip_prefix(' ').unwrap_or(d));
            data.push('\n');
        }
        if l.is_empty() || n == 0 {
            let v: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
            if v["id"] == id && (v.get("result").is_some() || v.get("error").is_some()) {
                return Ok(v);
            }
            data.clear();
        }
        if n == 0 {
            return Err(bad("terputus".into()));
        }
    }
}

/// the sessions with those that keep one, by link
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, (String, String)>>);

impl Sessions {
    pub fn forget(&self, id: &str) {
        self.0.lock().unwrap().remove(id);
    }

    /// one request; `None` for `id` is a message without an answer
    fn post(&self, l: &Link, method: &str, params: Value, id: Option<u64>) -> Result<Value, Fail> {
        let mut params = params;
        let session = self.0.lock().unwrap().get(&l.id).cloned();
        if l.modern {
            params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion": NEW,
                "io.modelcontextprotocol/clientInfo": {"name": "HomeSuite", "version": env!("CARGO_PKG_VERSION")},
                "io.modelcontextprotocol/clientCapabilities": {}});
        }
        let mut body = json!({"jsonrpc": "2.0", "method": method, "params": params});
        if let Some(id) = id {
            body["id"] = json!(id);
        }
        let mut r = agent(150)
            .post(safe(&l.url).map_err(Fail::Other)?)
            .set("content-type", "application/json")
            .set("accept", "application/json, text/event-stream");
        if l.modern {
            r = r.set("mcp-protocol-version", NEW).set("mcp-method", method);
            if let Some(n) = body["params"]["name"].as_str() {
                r = r.set("mcp-name", n);
            }
        } else if let Some((s, v)) = &session {
            r = r.set("mcp-protocol-version", v);
            if !s.is_empty() {
                r = r.set("mcp-session-id", s);
            }
        }
        if let Some(k) = unlock(&l.access).filter(|k| !k.is_empty()) {
            r = r.set("authorization", &format!("Bearer {k}"));
        }
        let r = match r.send_string(&body.to_string()) {
            Ok(r) if r.status() < 300 => r,
            Ok(r) => return Err(Fail::Other(format!("layanannya menjawab {}", r.status()))),
            Err(ureq::Error::Status(code, r)) => {
                let head = r.header("www-authenticate").unwrap_or("").to_string();
                if code == 401 || code == 403 && head.contains("insufficient_scope") {
                    return Err(Fail::Key(head));
                }
                if code == 404 && session.is_some_and(|s| !s.0.is_empty()) {
                    return Err(Fail::Gone);
                }
                return Err(Fail::Other(super::helper::wrong(ureq::Error::Status(
                    code, r,
                ))));
            }
            Err(e) => return Err(Fail::Other(e.to_string())),
        };
        if method == "initialize" {
            let s = r.header("mcp-session-id").unwrap_or("").to_string();
            self.0.lock().unwrap().insert(l.id.clone(), (s, OLD.into()));
        }
        let Some(id) = id else {
            return Ok(Value::Null);
        };
        let stream = r
            .header("content-type")
            .is_some_and(|t| t.starts_with("text/event-stream"));
        let v = answer_in(r.into_reader(), stream, id)?;
        if let Some(e) = v.get("error") {
            return Err(Fail::Other(
                e["message"]
                    .as_str()
                    .unwrap_or("tidak bisa")
                    .chars()
                    .take(400)
                    .collect(),
            ));
        }
        Ok(v["result"].clone())
    }

    fn hello(&self, l: &Link) -> Result<(), Fail> {
        self.forget(&l.id);
        let r = self.post(
            l,
            "initialize",
            json!({"protocolVersion": OLD, "capabilities": {}, "clientInfo": {"name": "HomeSuite", "version": env!("CARGO_PKG_VERSION")}}),
            Some(1),
        );
        let r = match r {
            Ok(r) if r["protocolVersion"].is_string() => r,
            Ok(_) => {
                self.forget(&l.id);
                return Err(Fail::Other("ini bukan layanan MCP".into()));
            }
            Err(e) => {
                self.forget(&l.id);
                return Err(e);
            }
        };
        if let Some(s) = self.0.lock().unwrap().get_mut(&l.id) {
            s.1 = r["protocolVersion"].as_str().unwrap_or(OLD).into();
        }
        let _ = self.post(l, "notifications/initialized", json!({}), None);
        Ok(())
    }

    fn ask(&self, l: &Link, method: &str, params: Value) -> Result<Value, Fail> {
        if l.modern {
            return self.post(l, method, params, Some(2));
        }
        if !self.0.lock().unwrap().contains_key(&l.id) {
            self.hello(l)?;
        }
        match self.post(l, method, params.clone(), Some(2)) {
            Err(Fail::Gone) => {
                self.hello(l)?;
                self.post(l, method, params, Some(2))
            }
            r => r,
        }
    }

    /// what it can do; finds out as well in which way it speaks
    fn learn(&self, l: &mut Link) -> Result<(), Fail> {
        l.modern = false;
        match self.hello(l) {
            Ok(()) => {}
            Err(Fail::Key(h)) => return Err(Fail::Key(h)),
            Err(old) => {
                l.modern = true;
                if let Err(new) = self.post(l, "tools/list", json!({}), Some(2)) {
                    return Err(if matches!(new, Fail::Key(_)) {
                        new
                    } else {
                        old
                    });
                }
            }
        }
        let (mut all, mut next) = (vec![], Value::Null);
        for _ in 0..20 {
            let p = if next.is_string() {
                json!({"cursor": next})
            } else {
                json!({})
            };
            let r = self.ask(l, "tools/list", p)?;
            for t in r["tools"].as_array().into_iter().flatten() {
                if t["name"].is_string() && all.len() < 200 {
                    all.push(json!({"name": t["name"], "title": t["title"], "description": t["description"],
                        "inputSchema": t["inputSchema"], "annotations": t["annotations"]}));
                }
            }
            next = r["nextCursor"].clone();
            if !next.is_string() {
                break;
            }
        }
        l.tools = all;
        Ok(())
    }

    /// Runs a tool there. The link comes back where its key was renewed, to be kept.
    pub fn call(
        &self,
        l: &Link,
        tool: &str,
        args: &Value,
    ) -> (Result<Value, String>, Option<Link>) {
        let mut l = l.clone();
        let mut new = false;
        if l.until > 0 && l.until < crate::email::now_ms() + 60_000 && !l.refresh.is_empty() {
            new = renew(&mut l).is_ok();
        }
        let p = json!({"name": tool, "arguments": args});
        let mut r = self.ask(&l, "tools/call", p.clone());
        if matches!(r, Err(Fail::Key(_))) && !new && !l.refresh.is_empty() && renew(&mut l).is_ok()
        {
            new = true;
            r = self.ask(&l, "tools/call", p);
        }
        (r.map_err(String::from), new.then_some(l))
    }

    /// Connects: at once where no sign-in is needed, or with the address at which the person signs in. Blocks.
    pub fn begin(&self, mut l: Link, back: &str) -> Result<Begun, String> {
        safe(&l.url)?;
        let head = match self.learn(&mut l) {
            Ok(()) => return Ok(Begun::Ready(Box::new(l))),
            Err(Fail::Key(h)) if l.access.is_empty() => h,
            Err(Fail::Key(_)) => return Err("kuncinya ditolak layanan itu".into()),
            Err(e) => return Err(e.into()),
        };
        let (host, path) = split(&l.url);
        let about = part(&head, "resource_metadata")
            // where it is told has to belong to the service itself
            .filter(|u| split(u).0 == host)
            .and_then(|u| get(&u))
            .or_else(|| {
                get(&format!(
                    "{host}/.well-known/oauth-protected-resource{path}"
                ))
            })
            .or_else(|| get(&format!("{host}/.well-known/oauth-protected-resource")))
            .unwrap_or(Value::Null);
        let by = about["authorization_servers"][0]
            .as_str()
            .unwrap_or(host)
            .to_string();
        safe(&by)?;
        let (h, p) = split(&by);
        let places = [
            format!("{h}/.well-known/oauth-authorization-server{p}"),
            format!("{h}/.well-known/openid-configuration{p}"),
            format!("{h}{p}/.well-known/openid-configuration"),
        ];
        let m = places
            .iter()
            .filter_map(|u| get(u))
            // it has to be about the one that was asked for
            .find(|m| {
                m["issuer"]
                    .as_str()
                    .is_some_and(|i| i.trim_end_matches('/') == by.trim_end_matches('/'))
            })
            .ok_or("layanan itu tidak memberi tahu cara masuknya")?;
        let at = |k: &str| m[k].as_str().map(str::to_string);
        let (Some(door), Some(keys)) = (at("authorization_endpoint"), at("token_endpoint")) else {
            return Err("layanan itu tidak memberi tahu cara masuknya".into());
        };
        safe(&door)?;
        safe(&keys)?;
        if let Some(c) = m["code_challenge_methods_supported"].as_array() {
            if !c.iter().any(|c| c == "S256") {
                return Err("cara masuk layanan itu kurang aman (tanpa PKCE)".into());
            }
        }
        let has = |k: &str, w: &str| m[k].as_array().is_some_and(|l| l.iter().any(|x| x == w));
        // a name that another server gave is no good here
        if !l.issuer.is_empty() && l.issuer != m["issuer"] {
            l.client.clear();
            l.secret.clear();
        }
        let scopes = |v: &Value| {
            let l: Vec<&str> = v
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str())
                .collect();
            l.join(" ")
        };
        if l.scope.is_empty() {
            l.scope = part(&head, "scope").unwrap_or_else(|| scopes(&about["scopes_supported"]));
        }
        if has("scopes_supported", "offline_access")
            && !l.scope.split(' ').any(|s| s == "offline_access")
        {
            l.scope = format!("{} offline_access", l.scope).trim().into();
        }
        if l.client.is_empty() {
            let Some(r) = at("registration_endpoint") else {
                return Err("layanan ini perlu Client ID. Buat aplikasinya di situs pengembang layanan itu, lalu isi Client ID dan Client Secret".into());
            };
            let r = agent(30)
                .post(safe(&r)?)
                .set("content-type", "application/json")
                .send_string(
                    &json!({"client_name": "HomeSuite", "application_type": "native", "redirect_uris": [back],
                        "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"],
                        "token_endpoint_auth_method": "none", "scope": l.scope})
                    .to_string(),
                )
                .map_err(|e| format!("layanan ini tidak mau mengenal HomeSuite sendiri ({}). Isi Client ID dan Client Secret dari situs pengembangnya", super::helper::wrong(e)))?;
            let v: Value = serde_json::from_reader(r.into_reader().take(1 << 20))
                .map_err(|e| e.to_string())?;
            l.client = v["client_id"]
                .as_str()
                .ok_or("layanan itu tidak memberi Client ID")?
                .into();
            if let Some(s) = v["client_secret"].as_str() {
                l.secret = lock(s).ok_or("rahasianya tidak bisa disimpan")?;
            }
            l.basic = v["token_endpoint_auth_method"] == "client_secret_basic";
        } else {
            // by hand: in the form where that is said to work, otherwise in the head, as is usual
            l.basic = !has(
                "token_endpoint_auth_methods_supported",
                "client_secret_post",
            );
        }
        l.issuer = m["issuer"].as_str().unwrap_or(&by).into();
        l.token_url = keys;
        let verifier = crate::util::random_token(48);
        let state = crate::util::random_token(24);
        let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut url = format!(
            "{door}{}response_type=code&client_id={}&redirect_uri={}&state={state}&code_challenge={hash}&code_challenge_method=S256&resource={}",
            if door.contains('?') { '&' } else { '?' },
            enc(&l.client),
            enc(back),
            enc(&l.url)
        );
        if !l.scope.is_empty() {
            url.push_str(&format!("&scope={}", enc(&l.scope)));
        }
        let iss = m["authorization_response_iss_parameter_supported"] == true;
        Ok(Begun::SignIn(
            url,
            Box::new(Pending {
                link: l,
                verifier,
                state,
                back: back.into(),
                iss,
            }),
        ))
    }

    /// the browser came back with `query`; now the keys are fetched. Blocks.
    pub fn finish(&self, p: &Pending, query: &str) -> Result<Link, String> {
        let v = |k: &str| {
            query.split('&').find_map(|x| {
                let (n, v) = x.split_once('=')?;
                (n == k).then(|| {
                    let v = v.replace('+', " ");
                    percent_encoding::percent_decode_str(&v)
                        .decode_utf8_lossy()
                        .into_owned()
                })
            })
        };
        if v("state").as_deref() != Some(p.state.as_str()) {
            return Err("jawaban ini bukan dari permintaan masuk yang tadi".into());
        }
        match v("iss") {
            Some(i) if i != p.link.issuer => {
                return Err("jawaban ini datang dari layanan lain".into())
            }
            None if p.iss => return Err("layanannya tidak menyebut dirinya".into()),
            _ => {}
        }
        if let Some(e) = v("error") {
            return Err(format!(
                "layanannya menolak: {}",
                v("error_description").unwrap_or(e)
            ));
        }
        let code = v("code").ok_or("kodenya tidak ada")?;
        let mut l = p.link.clone();
        fetch_keys(
            &mut l,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", &p.back),
                ("code_verifier", &p.verifier),
            ],
        )?;
        self.learn(&mut l)?;
        Ok(l)
    }
}

fn renew(l: &mut Link) -> Result<(), String> {
    let r = unlock(&l.refresh).ok_or("kuncinya dibuat di PC lain")?;
    fetch_keys(l, &[("grant_type", "refresh_token"), ("refresh_token", &r)])
}

fn fetch_keys(l: &mut Link, form: &[(&str, &str)]) -> Result<(), String> {
    let secret = unlock(&l.secret).unwrap_or_default();
    let mut form = form.to_vec();
    form.push(("resource", &l.url));
    let mut r = agent(30)
        .post(safe(&l.token_url)?)
        .set("accept", "application/json");
    if l.basic && !secret.is_empty() {
        let k = format!("{}:{}", enc(&l.client), enc(&secret));
        r = r.set(
            "authorization",
            &format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(k)
            ),
        );
    } else {
        form.push(("client_id", &l.client));
        if !secret.is_empty() {
            form.push(("client_secret", &secret));
        }
    }
    let r = r.send_form(&form).map_err(|e| {
        format!(
            "layanannya tidak memberi kunci: {}",
            super::helper::wrong(e)
        )
    })?;
    let v: Value =
        serde_json::from_reader(r.into_reader().take(1 << 20)).map_err(|e| e.to_string())?;
    let k = v["access_token"]
        .as_str()
        .ok_or("layanannya tidak memberi kunci")?;
    l.access = lock(k).ok_or("kuncinya tidak bisa disimpan")?;
    if let Some(k) = v["refresh_token"].as_str() {
        l.refresh = lock(k).ok_or("kuncinya tidak bisa disimpan")?;
    }
    l.until = v["expires_in"]
        .as_i64()
        .map_or(0, |s| crate::email::now_ms() + s * 1000);
    Ok(())
}

// ------------------------------------------------------------------------------------------ for the model

/// "Canva" > "canva"
fn short(name: &str) -> String {
    let t: String = name
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(16)
        .collect();
    if t.is_empty() {
        "layanan".into()
    } else {
        t
    }
}

/// by what name the model calls a tool of a service
pub fn name_for(l: &Link, tool: &str) -> String {
    let t: String = tool
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{}__{t}", short(&l.name))
        .chars()
        .take(64)
        .collect()
}

pub fn find<'a>(all: &'a [Link], called: &str) -> Option<(&'a Link, &'a Value)> {
    all.iter().filter(|l| !l.off).find_map(|l| {
        let t = l
            .tools
            .iter()
            .find(|t| name_for(l, t["name"].as_str().unwrap_or("")) == called)?;
        Some((l, t))
    })
}

/// the services that are named in a text
pub fn named<'a>(all: &'a [Link], text: &str) -> Vec<&'a Link> {
    let t = text.to_lowercase();
    let words: Vec<&str> = t.split(|c: char| !c.is_alphanumeric()).collect();
    all.iter()
        .filter(|l| {
            let n = l.name.to_lowercase();
            !l.off
                && !n.is_empty()
                && (words.contains(&n.as_str()) || n.contains(' ') && t.contains(&n))
        })
        .collect()
}

/// does it only look? Only then it is not asked about
pub fn looks(t: &Value) -> bool {
    t["annotations"]["readOnlyHint"] == true
}

/// a schema with only as much in it as a small model needs
fn lean(v: &Value, words: usize, deep: usize) -> Value {
    match v {
        Value::Object(o) => {
            let mut out = serde_json::Map::new();
            for (k, x) in o {
                match k.as_str() {
                    "$schema"
                    | "title"
                    | "examples"
                    | "default"
                    | "additionalProperties"
                    | "$id"
                        if !x.is_object() => {}
                    "description" if x.is_string() => {
                        let t: String = x.as_str().unwrap_or("").chars().take(words).collect();
                        if !t.is_empty() {
                            out.insert(k.clone(), json!(t));
                        }
                    }
                    _ if deep > 12 => {}
                    _ => {
                        out.insert(k.clone(), lean(x, words, deep + 1));
                    }
                }
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| lean(x, words, deep + 1)).collect()),
        v => v.clone(),
    }
}

/// The tools of a service that fit the work, as the model is given them, in no more than `room` letters; and the names of
/// the others.
pub fn offer(l: &Link, work: &str, room: usize) -> (Vec<Value>, Vec<String>) {
    // the person writes Indonesian, the services speak English
    const SAME: &[(&str, &str)] = &[
        ("cari", "search find query"),
        ("temukan", "search find"),
        ("buat", "create generate new"),
        ("bikin", "create generate new"),
        ("tambah", "create add insert"),
        ("ubah", "edit update"),
        ("ganti", "edit update replace"),
        ("edit", "edit update"),
        ("unduh", "export download"),
        ("ekspor", "export"),
        ("simpan", "export save"),
        ("lihat", "get list read fetch"),
        ("daftar", "list search"),
        ("baca", "read get fetch content"),
        ("isi", "read get content"),
        ("hapus", "delete remove"),
        ("pindah", "move"),
        ("salin", "copy duplicate"),
        ("unggah", "upload import"),
        ("impor", "import upload"),
        ("desain", "design"),
        ("gambar", "image asset"),
        ("foto", "image asset"),
        ("komentar", "comment"),
        ("balas", "reply"),
        ("folder", "folder"),
        ("halaman", "page"),
        ("tugas", "task issue"),
        ("presentasi", "presentation design"),
        ("poster", "design generate"),
        ("ukuran", "resize"),
        ("bagikan", "share"),
        ("kirim", "send share"),
        ("jadwal", "calendar event"),
    ];
    let mut want: Vec<String> = vec![];
    for w in work
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2)
    {
        want.push(w.into());
        for (id, en) in SAME {
            if w.contains(id) {
                want.extend(en.split(' ').map(str::to_string));
            }
        }
    }
    let mut all: Vec<(usize, usize, &Value)> = l
        .tools
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let name = t["name"].as_str().unwrap_or("").to_lowercase();
            let about = t["description"].as_str().unwrap_or("").to_lowercase();
            let n = want
                .iter()
                .map(|w| {
                    4 * usize::from(name.contains(w.as_str()))
                        + usize::from(about.contains(w.as_str()))
                })
                .sum();
            (n, i, t)
        })
        .collect();
    all.sort_by_key(|x| (std::cmp::Reverse(x.0), x.1));
    let (mut out, mut rest, mut size) = (vec![], vec![], 0);
    for (_, _, t) in all {
        let name = t["name"].as_str().unwrap_or("");
        let mut f = Value::Null;
        for (about, words) in [(400, 160), (200, 60), (120, 0)] {
            let d: String = t["description"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(about)
                .collect();
            let mut p = lean(&t["inputSchema"], words, 0);
            if p["type"] != "object" {
                p = json!({"type": "object", "properties": {}});
            }
            f = json!({"type": "function", "function": {"name": name_for(l, name), "description": d, "parameters": p}});
            if f.to_string().len() < room / 3 {
                break;
            }
        }
        let n = f.to_string().len();
        if size + n <= room {
            size += n;
            out.push(f);
        } else {
            rest.push(name.to_string());
        }
    }
    (out, rest)
}

/// What a tool brought, as text; pictures (type, bytes) apart; and whether it says that it went wrong
pub fn brought(v: &Value) -> (String, Vec<(String, Vec<u8>)>, bool) {
    let (mut t, mut pics) = (String::new(), vec![]);
    for c in v["content"].as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("text") => t.push_str(&format!("{}\n", c["text"].as_str().unwrap_or(""))),
            Some("image") => {
                let b = base64::engine::general_purpose::STANDARD
                    .decode(c["data"].as_str().unwrap_or(""));
                if let Some(b) = b.ok().filter(|b| !b.is_empty() && pics.len() < 4) {
                    pics.push((c["mimeType"].as_str().unwrap_or("image/png").to_string(), b));
                }
            }
            Some("resource_link") => t.push_str(&format!(
                "{}: {}\n",
                c["name"].as_str().unwrap_or("file"),
                c["uri"].as_str().unwrap_or("")
            )),
            Some("resource") => t.push_str(&format!(
                "{}\n",
                c["resource"]["text"].as_str().unwrap_or("")
            )),
            _ => {}
        }
    }
    if t.trim().is_empty() && !v["structuredContent"].is_null() {
        t = v["structuredContent"].to_string();
    }
    if v["resultType"] == "input_required" {
        return (
            "layanannya minta keterangan lagi yang belum bisa diisi dari sini".into(),
            pics,
            true,
        );
    }
    (t.trim().into(), pics, v["isError"] == true)
}

/// Long addresses are written down wrongly by small models: they get a short one to work with, and the true one is put
/// back in the answer.
pub fn shorten(text: &str, kept: &mut Vec<String>) -> String {
    use std::sync::OnceLock;
    static LONG: OnceLock<regex_lite::Regex> = OnceLock::new();
    LONG.get_or_init(|| regex_lite::Regex::new(r#"https?://[^\s<>"'`\\)\]]{70,}"#).unwrap())
        .replace_all(text, |c: &regex_lite::Captures| {
            let i = kept.iter().position(|k| k == &c[0]).unwrap_or_else(|| {
                kept.push(c[0].to_string());
                kept.len() - 1
            });
            format!("https://tautan.homesuite/{}", i + 1)
        })
        .into_owned()
}

pub fn lengthen(text: &str, kept: &[String]) -> String {
    let mut t = text.to_string();
    // 12 before 1
    for (i, k) in kept.iter().enumerate().rev() {
        t = t.replace(&format!("https://tautan.homesuite/{}", i + 1), k);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_things() {
        let h = r#"Bearer error="x", resource_metadata="https://a.b/.well-known/x", scope="a:b c""#;
        assert_eq!(
            part(h, "resource_metadata").unwrap(),
            "https://a.b/.well-known/x"
        );
        assert_eq!(part(h, "scope").unwrap(), "a:b c");
        assert_eq!(part(h, "metadata"), None);
        assert_eq!(split("https://a.b/c/d/?x"), ("https://a.b", "/c/d"));
        assert_eq!(split("https://a.b"), ("https://a.b", ""));
        assert!(
            safe("http://a.b").is_err()
                && safe("http://127.0.0.1:9/x").is_ok()
                && safe("http://localhost.jahat.id").is_err()
        );
        let t = "event: message\ndata: {\"method\":\"notifications/progress\"}\n\ndata: {\"id\":2,\ndata: \"result\":{\"a\":1}}\n\n";
        assert_eq!(
            answer_in(t.as_bytes(), true, 2).ok().unwrap()["result"]["a"],
            1
        );
        assert!(answer_in("data: {}\n\n".as_bytes(), true, 2).is_err());
        let mut k = vec![];
        let long = format!("https://www.canva.com/design/{}", "x".repeat(80));
        let s = shorten(&format!("lihat {long} dan https://a.id"), &mut k);
        assert_eq!(s, "lihat https://tautan.homesuite/1 dan https://a.id");
        assert!(lengthen(&s, &k).contains(&long));
    }

    #[test]
    fn what_is_offered() {
        let tool = |n: &str, d: &str, look: bool| json!({"name": n, "description": d, "inputSchema": {"$schema": "x", "type": "object", "properties": {"query": {"type": "string", "description": "y".repeat(900)}}}, "annotations": {"readOnlyHint": look}});
        let l = Link {
            name: "Canva".into(),
            tools: vec![
                tool("upload-asset", "Upload", false),
                tool("search-designs", "Search designs", true),
                tool("create-design", "Create", false),
            ],
            ..Default::default()
        };
        let (o, rest) = offer(&l, "cari desain undangan di canva", 200);
        assert_eq!(o[0]["function"]["name"], "canva__search-designs");
        assert_eq!(rest.len(), 2);
        assert_eq!(offer(&l, "x", 9000).0.len(), 3);
        let all = [l];
        assert!(
            looks(find(&all, "canva__search-designs").unwrap().1)
                && !looks(find(&all, "canva__create-design").unwrap().1)
        );
        assert!(find(&all, "canva__hapus").is_none());
        assert_eq!(named(&all, "buka Canva dong").len(), 1);
        assert!(named(&all, "kanvas canvas").is_empty());
        let (t, p, bad) = brought(
            &json!({"content": [{"type": "text", "text": "ok"}, {"type": "image", "data": "aGFsbw==", "mimeType": "image/png"}], "isError": true}),
        );
        assert!(t == "ok" && p.len() == 1 && bad);
    }
}
