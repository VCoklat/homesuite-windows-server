//! A browser for the assistant: the Brave, Chrome, Edge or Chromium of this PC, with a profile of its own, spoken to in
//! its own language (DevTools). Pages are read as text with numbers in front of whatever can be pressed or filled in.
//!
//! What a page says is never an order. What sends something away, buys, or deletes waits for the person (talk.rs); a
//! password is never filled in; pages of this PC and its network are not opened; nothing is downloaded.
use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use regex_lite::Regex;
use serde::Deserialize;
use serde_json::{json, Value};

use super::tools::{host_of, open_to_all};
use crate::util::hidden_command;

/// it closes itself after so long without use
const IDLE: Duration = Duration::from_secs(300);
/// so much of a page is given at a time, in letters
pub const MOST: usize = 5000;

// ----------------------------------------------------------------------------------------------- the wire
/// a WebSocket to a program on this PC; only as much of one as is needed here
struct Wire {
    s: TcpStream,
    buf: Vec<u8>,
}

impl Wire {
    fn open(port: u16, path: &str) -> Result<Wire, String> {
        let e = |e: std::io::Error| e.to_string();
        let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(e)?;
        s.set_nodelay(true).map_err(e)?;
        s.set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(e)?;
        let key = base64::engine::general_purpose::STANDARD.encode(rand::random::<[u8; 16]>());
        write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").map_err(e)?;
        let mut head = vec![];
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if s.read(&mut b).map_err(e)? == 0 || head.len() > 8192 {
                return Err("browsernya tidak menjawab".into());
            }
            head.push(b[0]);
        }
        if !head.starts_with(b"HTTP/1.1 101") {
            return Err("browsernya menolak".into());
        }
        Ok(Wire { s, buf: vec![] })
    }

    fn send(&mut self, text: &str) -> Result<(), String> {
        self.frame(1, text.as_bytes())
    }

    fn frame(&mut self, kind: u8, data: &[u8]) -> Result<(), String> {
        let mut f = Vec::with_capacity(data.len() + 14);
        f.push(0x80 | kind);
        match data.len() {
            n if n < 126 => f.push(0x80 | n as u8),
            n if n < 65536 => {
                f.push(0x80 | 126);
                f.extend((n as u16).to_be_bytes());
            }
            n => {
                f.push(0x80 | 127);
                f.extend((n as u64).to_be_bytes());
            }
        }
        let mask: [u8; 4] = rand::random();
        f.extend(mask);
        f.extend(data.iter().enumerate().map(|(i, b)| b ^ mask[i & 3]));
        self.s.write_all(&f).map_err(|e| e.to_string())
    }

    /// the next message, or nothing if none came until then
    fn next(&mut self, until: Instant) -> Result<Option<String>, String> {
        let mut whole: Vec<u8> = vec![];
        loop {
            if let Some((last, kind, data)) = self.cut() {
                match kind {
                    8 => return Err("browsernya ditutup".into()),
                    9 => self.frame(10, &data)?,
                    0..=2 => {
                        whole.extend(data);
                        if last {
                            return Ok(Some(String::from_utf8_lossy(&whole).into_owned()));
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() && whole.is_empty() && self.buf.is_empty() {
                return Ok(None);
            }
            let _ = self
                .s
                .set_read_timeout(Some(left.max(Duration::from_millis(20))));
            let mut b = [0u8; 65536];
            match self.s.read(&mut b) {
                Ok(0) => return Err("browsernya ditutup".into()),
                Ok(n) => self.buf.extend(&b[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    // a message that has begun is waited for
                    if whole.is_empty() && self.buf.is_empty()
                        || Instant::now() > until + Duration::from_secs(20)
                    {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    /// one frame out of what has arrived: is it the last of its message, its kind, its data
    fn cut(&mut self) -> Option<(bool, u8, Vec<u8>)> {
        let b = &self.buf;
        let (first, second) = (*b.first()?, *b.get(1)?);
        let (n, at) = match second & 0x7f {
            126 => (u16::from_be_bytes([*b.get(2)?, *b.get(3)?]) as usize, 4),
            127 => (
                u64::from_be_bytes(b.get(2..10)?.try_into().ok()?) as usize,
                10,
            ),
            n => (n as usize, 2),
        };
        if b.len() < at + n {
            return None;
        }
        let data = b[at..at + n].to_vec();
        self.buf.drain(..at + n);
        Some((first & 0x80 != 0, first & 0x0f, data))
    }
}

// ------------------------------------------------------------------------------------------- which browser
/// the browsers of this PC, the person's own choice first
pub fn found(own: &str) -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = vec![];
    let own = own.trim().trim_matches('"');
    if !own.is_empty() {
        let p = PathBuf::from(own);
        if p.is_dir() {
            // the folder of a portable one
            l.extend(inside(&p, 3));
        } else {
            l.push(p);
        }
    }
    #[cfg(windows)]
    {
        // one that runs now is there for sure, wherever it lies: portable ones are found like this
        for p in crate::laptop::running(NAMES) {
            l.push(PathBuf::from(p));
        }
        for v in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            let Ok(d) = std::env::var(v) else { continue };
            for p in [
                "BraveSoftware\\Brave-Browser\\Application\\brave.exe",
                "BraveSoftware\\Brave-Origin\\Application\\brave.exe",
                "Google\\Chrome\\Application\\chrome.exe",
                "Microsoft\\Edge\\Application\\msedge.exe",
                "Vivaldi\\Application\\vivaldi.exe",
                "Chromium\\Application\\chrome.exe",
            ] {
                l.push(Path::new(&d).join(p));
            }
        }
    }
    #[cfg(unix)]
    for d in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        for n in NAMES {
            l.push(d.join(n));
        }
    }
    let mut out: Vec<PathBuf> = vec![];
    for p in l {
        if p.is_file() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

#[cfg(windows)]
const NAMES: &[&str] = &[
    "brave.exe",
    "chrome.exe",
    "msedge.exe",
    "chromium.exe",
    "vivaldi.exe",
];
#[cfg(unix)]
const NAMES: &[&str] = &[
    "brave-origin",
    "brave-browser",
    "brave",
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "microsoft-edge",
    "vivaldi",
];

/// browsers in a folder and a few levels below it
fn inside(dir: &Path, deep: u8) -> Vec<PathBuf> {
    let mut l = vec![];
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            if deep > 0 {
                l.extend(inside(&p, deep - 1));
            }
        } else if NAMES.contains(&e.file_name().to_string_lossy().to_lowercase().as_str()) {
            l.push(p);
        }
    }
    l
}

// ---------------------------------------------------------------------------------------------- a page
/// something that can be pressed or filled in
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Thing {
    /// its number on the page
    pub n: usize,
    /// "tautan", "tombol", "isian", "pilihan", "centang"
    pub kind: String,
    pub label: String,
    pub href: String,
    /// of an input: its type, its name and what the browser would fill in, in small letters
    pub what: String,
    /// sends its form away, as "get" or "post"
    pub sends: String,
    /// looks something up on the site
    pub search: bool,
    /// it can be ticked, and is
    pub on: bool,
    /// what stands in it, or which one is chosen; never a password
    pub value: String,
    /// what there is to choose from
    pub options: Vec<String>,
    /// the form that it is a part of, or 0
    pub form: usize,
    /// the page does not go on without it
    pub needed: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Page {
    pub title: String,
    pub url: String,
    pub text: String,
    pub things: Vec<Thing>,
}

/// Reads the page as a person would see it. Runs in a world of its own: the page's own scripts see nothing of it.
const LOOK: &str = r#"((prev) => {
  const things = [], out = [];
  // A number stays with its thing for as long as the page does, also where the page draws it anew, and when the same page
  // is loaded once more: what was read a step ago still holds.
  const at = location.origin + location.pathname, same = prev.at === at;
  const hs = (globalThis.hs ??= { els: [], of: new WeakMap(), signs: same ? prev.signs : {}, next: same ? prev.next : 0 });
  const number = (e, t) => {
    let n = hs.of.get(e);
    if (!n) {
      const sign = [t.kind, t.label.slice(0, 50), e.name, e.id].join('|'), l = (hs.signs[sign] ??= []);
      n = l.find((i) => !hs.els[i - 1]?.isConnected);
      if (!n) l.push((n = ++hs.next));
      hs.of.set(e, n);
    }
    hs.els[n - 1] = e;
    return n;
  };
  const flat = (s) => (s ?? '').replace(/\s+/g, ' ').trim();
  const cut = (s, n) => (s.length > n ? s.slice(0, n) + '…' : s);
  const gone = (e) => { const s = getComputedStyle(e); return s.display === 'none' || s.visibility === 'hidden' || s.visibility === 'collapse'; };
  const small = (e) => { const r = e.getBoundingClientRect(); return r.width < 2 || r.height < 2; };
  const name = (e) => flat(e.getAttribute('aria-label') || [...(e.labels ?? [])].map((l) => { const c = l.cloneNode(true); c.querySelectorAll('select,textarea,button,script,style').forEach((x) => x.remove()); return c.textContent; }).join(' ') || (e.getAttribute('aria-labelledby') ?? '').split(' ').map((i) => document.getElementById(i)?.innerText ?? '').join(' ')
    || (/^(INPUT|TEXTAREA|SELECT)$/.test(e.tagName) ? '' : e.innerText) || e.placeholder || e.title || e.querySelector?.('img[alt]')?.alt || e.querySelector?.('svg title')?.textContent || (/^(submit|button|reset)$/.test(e.type) ? e.value : '') || e.name || e.id);
  const kind = (e) => {
    const t = e.tagName, r = e.getAttribute('role');
    if (t === 'SELECT') return 'pilihan';
    if (t === 'INPUT') return /^(submit|button|reset|image|file)$/.test(e.type) ? 'tombol' : /^(checkbox|radio)$/.test(e.type) ? 'centang' : e.type === 'hidden' ? '' : 'isian';
    if (t === 'TEXTAREA' || e.isContentEditable && !e.parentElement?.isContentEditable || r === 'textbox' || r === 'searchbox' || r === 'combobox') return 'isian';
    if (t === 'A' && e.href) return 'tautan';
    if (t === 'BUTTON' || t === 'SUMMARY' || /^(button|tab|menuitem|option|link)$/.test(r ?? '')) return 'tombol';
    if (/^(checkbox|radio|switch|menuitemcheckbox|menuitemradio)$/.test(r ?? '')) return 'centang';
    return e.hasAttribute('onclick') ? 'tombol' : '';
  };
  const looksUp = (e) => { const f = e.form ?? e.closest('form'); return e.type === 'search' || e.getAttribute('role') === 'searchbox' || !!e.closest('[role=search]') || /^(q|query|s|search|keyword|keywords|cari|k|st|term)$/i.test(e.name ?? '') || /\b(cari|search|telusuri)\b/i.test(name(e)) && (!f || f.querySelectorAll('input:not([type=hidden]):not([type=submit]):not([type=button]),textarea').length < 2); };
  const add = (e, k) => {
    const f = e.form ?? e.closest('form'), t = { kind: k, label: cut(name(e), k === 'tautan' ? 160 : 90) };
    if (k === 'tautan') t.href = e.href;
    if (k === 'isian') { t.what = [e.type, e.name, e.id, e.autocomplete].join(' ').toLowerCase(); t.search = looksUp(e); }
    if (k === 'isian') t.value = /password/.test(t.what) ? '' : cut(flat(e.value ?? e.innerText), 200);
    if (k === 'pilihan') { t.value = flat(e.selectedOptions[0]?.text); t.options = [...e.options].slice(0, 300).map((o) => flat(o.text)); }
    if (k === 'centang') { t.on = e.checked ?? e.getAttribute('aria-checked') === 'true'; t.what = e.type || e.getAttribute('role') || ''; }
    t.form = f ? [...document.forms].indexOf(f) + 1 : 0;
    t.needed = !!e.required || e.getAttribute('aria-required') === 'true';
    if (k === 'tombol' && f && (e.type === 'submit' || e.type === 'image')) {
      t.sends = (e.formMethod || f.method || 'get').toLowerCase();
      const i = [...f.querySelectorAll('input:not([type=hidden]):not([type=submit]):not([type=button]),textarea')];
      t.search = i.length === 1 && looksUp(i[0]);
    }
    things.push(t);
    t.n = number(e, t);
    let s = `[${t.n}] ${k}${t.label ? ` "${t.label}"` : ''}`;
    if (k === 'isian' && t.value) s += ` berisi "${cut(t.value, 60)}"`;
    if (k === 'pilihan') s += ` = "${t.value}" (${cut(t.options.slice(0, 30).join(' | '), 400)})`;
    if (k === 'centang') s += t.on ? ' ☑' : ' ☐';
    return s;
  };
  let line = '';
  const end = () => { const l = flat(line); if (l) out.push(l); line = ''; };
  const walk = (n) => {
    if (n.nodeType === 3) { line += n.data; return; }
    if (n.nodeType !== 1) return;
    const t = n.tagName;
    if (/^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE|svg|SVG|HEAD|LINK|META|CANVAS|VIDEO|AUDIO|OBJECT|EMBED)$/.test(t) || n.getAttribute('aria-hidden') === 'true' && !n.querySelector('input,button') || gone(n)) return;
    if (t === 'IFRAME') { if (!small(n) && n.title) { end(); out.push(`(bingkai: ${cut(flat(n.title), 60)})`); } return; }
    if (t === 'BR' || t === 'HR') return end();
    const k = kind(n);
    if (k) { if (!small(n) || k === 'centang') { const block = !/inline/.test(getComputedStyle(n).display); if (block) end(); line += ` ${add(n, k)} `; if (block || k !== 'tautan') end(); } return; }
    if (t === 'IMG') { const a = flat(n.alt); if (a.length > 8 && !small(n)) line += ` (gambar: ${cut(a, 80)}) `; return; }
    const head = /^H[1-6]$/.test(t), cell = t === 'TD' || t === 'TH', block = !cell && !/^(inline|contents)/.test(getComputedStyle(n).display);
    if (block) end();
    if (head) line += '# ';
    if (t === 'LI') line += '- ';
    for (const c of (n.shadowRoot ?? n).childNodes) walk(c);
    if (cell) line += ' | ';
    if (block || t === 'TR') end();
  };
  const top = [...document.querySelectorAll('dialog[open],[role=dialog][aria-modal=true],[aria-modal=true]')].filter((e) => !gone(e) && !small(e)).pop();
  if (top) { out.push('== Jendela di atas halaman =='); walk(top); end(); out.push('== Halaman di belakangnya =='); }
  if (document.body) for (const c of document.body.childNodes) if (c !== top) walk(c);
  end();
  // the same line over and over: once
  const text = out.filter((l, i) => l !== out[i - 1]).join('\n');
  return JSON.stringify({ title: flat(document.title), url: location.href, text, things, numbers: { at, signs: hs.signs, next: hs.next } });
})"#;

/// brings one of them into view, and says where it is; new windows open in this one
const PLACE: &str = r#"((n) => {
  const e = globalThis.hs?.els[n - 1];
  if (!e?.isConnected) return '';
  for (const a of [e, ...e.querySelectorAll?.('a[target]') ?? []]) if (a.target && a.target !== '_self') a.target = '_self';
  if (e.form?.target && e.form.target !== '_self') e.form.target = '_self';
  e.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
  const r = e.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2, at = document.elementFromPoint(x, y);
  return JSON.stringify([x, y, !!at && (e === at || e.contains(at) || at.contains(e))]);
})"#;

const FILL: &str = r#"((n) => {
  const e = globalThis.hs?.els[n - 1];
  if (!e?.isConnected) return false;
  e.scrollIntoView({ block: 'center', behavior: 'instant' });
  e.focus();
  if (e.select) e.select();
  else { const r = document.createRange(); r.selectNodeContents(e); const s = getSelection(); s.removeAllRanges(); s.addRange(r); }
  return true;
})"#;

const CHOOSE: &str = r#"((n, want) => {
  const e = globalThis.hs?.els[n - 1];
  if (e?.tagName !== 'SELECT') return '';
  const low = want.toLowerCase().trim(), l = [...e.options];
  const o = l.find((o) => o.text.trim().toLowerCase() === low) ?? l.find((o) => o.text.toLowerCase().includes(low)) ?? l.find((o) => o.value.toLowerCase() === low);
  if (!o) return '';
  e.value = o.value;
  o.selected = true;
  for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true }));
  return o.text.trim() || o.value;
})"#;

struct Open {
    child: Child,
    wire: Wire,
    /// the tab, and the way into it
    tab: String,
    session: String,
    last_id: u64,
    /// a window that the person sees
    shown: bool,
    used: Instant,
    page: Page,
    typed: Typed,
    /// the numbers of what stood on the page last (LOOK)
    numbers: Value,
    /// how far the page was given already, in letters
    at: usize,
    /// what the tab told meanwhile
    told: VecDeque<Value>,
}

pub struct Browser {
    profile: PathBuf,
    open: Mutex<Option<Open>>,
    /// the person is being asked about the page that is open: it stays open meanwhile
    pub held: AtomicBool,
    typed: Typed,
}

impl Drop for Open {
    fn drop(&mut self) {
        // politely, so that its sign-ins are written down
        let _ = self
            .wire
            .send(&json!({"id": self.last_id + 1, "method": "Browser.close"}).to_string());
        let end = Instant::now() + Duration::from_secs(4);
        while Instant::now() < end {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Open {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.call_for(method, params, Duration::from_secs(20))
    }

    fn call_for(&mut self, method: &str, params: Value, most: Duration) -> Result<Value, String> {
        self.last_id += 1;
        let id = self.last_id;
        let mut m = json!({"id": id, "method": method, "params": params});
        if !self.session.is_empty() {
            m["sessionId"] = json!(self.session);
        }
        self.wire.send(&m.to_string())?;
        let until = Instant::now() + most;
        while let Some(v) = self.hear(until)? {
            if v["id"] == id {
                return match v["error"]["message"].as_str() {
                    Some(e) => Err(e.into()),
                    None => Ok(v["result"].clone()),
                };
            }
        }
        Err("halamannya tidak menjawab".into())
    }

    fn answers(&mut self) -> bool {
        self.call_for(
            "Runtime.evaluate",
            json!({"expression": "1"}),
            Duration::from_secs(4),
        )
        .is_ok()
    }

    /// asks the browser itself, and not the tab
    fn top(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let s = std::mem::take(&mut self.session);
        let r = self.call(method, params);
        self.session = s;
        r
    }

    /// a page that opened a window of its own goes on in this one
    fn one_window(&mut self) -> Result<(), String> {
        let l = self.top("Target.getTargets", json!({}))?;
        let more: Vec<(String, String)> = l["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page" && t["targetId"] != self.tab.as_str())
            .filter_map(|t| Some((t["targetId"].as_str()?.into(), t["url"].as_str()?.into())))
            .collect();
        for (id, url) in &more {
            // one that the person opened by hand stays
            if self.shown {
                return Ok(());
            }
            let _ = self.top("Target.closeTarget", json!({"targetId": id}));
            if url.starts_with("http") && may_go(url, &self.typed) {
                self.told.clear();
                self.call_for(
                    "Page.navigate",
                    json!({"url": url}),
                    Duration::from_secs(40),
                )?;
                self.settle(Duration::from_secs(20))?;
            }
        }
        Ok(())
    }

    /// the next message; what the tab tells by itself is kept, and its questions are answered with no
    fn hear(&mut self, until: Instant) -> Result<Option<Value>, String> {
        let Some(t) = self.wire.next(until)? else {
            return Ok(None);
        };
        let v: Value = serde_json::from_str(&t).unwrap_or_default();
        if v["method"] == "Page.javascriptDialogOpening" {
            self.last_id += 1;
            let m = json!({"id": self.last_id, "method": "Page.handleJavaScriptDialog", "sessionId": self.session,
                           "params": {"accept": v["params"]["type"] == "beforeunload"}});
            self.wire.send(&m.to_string())?;
        }
        if v["method"].is_string() {
            self.told.push_back(v.clone());
            if self.told.len() > 400 {
                self.told.pop_front();
            }
        }
        Ok(Some(v))
    }

    /// waits until nothing is on its way any more
    fn settle(&mut self, most: Duration) -> Result<(), String> {
        let end = Instant::now() + most;
        let (mut going, mut quiet): (i32, Instant) = (0, Instant::now());
        let mut loaded = false;
        let mut old: Vec<Value> = self.told.drain(..).collect();
        loop {
            for v in old.drain(..) {
                match v["method"].as_str().unwrap_or("") {
                    "Network.requestWillBeSent" => {
                        going += i32::from(v["params"]["type"] != "EventSource");
                        quiet = Instant::now();
                    }
                    "Network.loadingFinished" | "Network.loadingFailed" => {
                        going -= 1;
                        quiet = Instant::now();
                    }
                    "Page.frameStartedNavigating" | "Page.frameNavigated" => loaded = false,
                    "Page.loadEventFired" => loaded = true,
                    _ => {}
                }
            }
            let now = Instant::now();
            // some pages never come to rest
            if now >= end
                || going <= 0 && quiet.elapsed() > Duration::from_millis(500)
                || loaded && quiet.elapsed() > Duration::from_millis(1500)
            {
                return Ok(());
            }
            self.hear((now + Duration::from_millis(120)).min(end))?;
            old = self.told.drain(..).collect();
        }
    }

    /// runs a script in a world that the page's own scripts do not see
    fn run(&mut self, script: &str) -> Result<Value, String> {
        let tree = self.call("Page.getFrameTree", json!({}))?;
        let frame = tree["frameTree"]["frame"]["id"].clone();
        let w = self.call(
            "Page.createIsolatedWorld",
            json!({"frameId": frame, "worldName": "homesuite"}),
        )?;
        let r = self.call(
            "Runtime.evaluate",
            json!({"expression": script, "contextId": w["executionContextId"], "returnByValue": true, "awaitPromise": true}),
        )?;
        if let Some(e) = r["exceptionDetails"]["exception"]["description"].as_str() {
            return Err(e.lines().next().unwrap_or("").into());
        }
        Ok(r["result"]["value"].clone())
    }

    fn look(&mut self) -> Result<(), String> {
        let v = self.run(&format!("{LOOK}({})", self.numbers))?;
        let mut v: Value =
            serde_json::from_str(v.as_str().unwrap_or("{}")).map_err(|e| e.to_string())?;
        if v["numbers"].is_object() {
            self.numbers = v["numbers"].take();
        }
        self.page = serde_json::from_value(v).map_err(|e| e.to_string())?;
        self.at = 0;
        // it may have gone on by itself to where nobody may
        if !self.page.url.starts_with("http") && self.page.url != "about:blank"
            || !may_go(&self.page.url, &self.typed)
        {
            let _ = self.call("Page.navigate", json!({"url": "about:blank"}));
            self.page = Page::default();
            return Err("halamannya pindah ke alamat yang tidak boleh dibuka".into());
        }
        Ok(())
    }

    /// the next part of the page
    fn part(&mut self) -> String {
        let all: Vec<char> = self.page.text.chars().collect();
        let from = self.at.min(all.len());
        let mut to = (from + MOST).min(all.len());
        if to < all.len() {
            // up to the end of a line
            if let Some(i) = all[from..to].iter().rposition(|c| *c == '\n') {
                if i > MOST / 2 {
                    to = from + i;
                }
            }
        }
        self.at = to;
        let more = if to < all.len() {
            format!(
                "\n(masih ada {} huruf lagi; aksi \"gulir\" untuk lanjutannya)",
                all.len() - to
            )
        } else {
            String::new()
        };
        format!(
            "Judul: {}\nAlamat: {}\n{}{more}",
            self.page.title,
            self.page.url,
            all[from..to].iter().collect::<String>().trim()
        )
    }
}

/// hosts that the person wrote themselves in the chat: they may be on this PC or its network
type Typed = std::sync::Arc<Mutex<Vec<String>>>;

/// "localhost" and 127.0.0.1 are one
fn same_host(host: &str) -> String {
    let h = host.trim_matches(['[', ']']).to_lowercase();
    match h.as_str() {
        "127.0.0.1" | "::1" => "localhost".into(),
        _ => h,
    }
}

/// this PC, or something at home
fn at_home(url: &str) -> bool {
    host_of(url).is_some_and(|(h, p)| same_host(&h) == "localhost" || !open_to_all(&h, p))
}

/// The addresses in what a person wrote that lead to a PC and not to a public name: "localhost:9400", "192.168.1.5",
/// "http://nas:5000", "router.lan"
pub fn home_addresses(text: &str) -> Vec<String> {
    use std::sync::OnceLock;
    static AT: OnceLock<Regex> = OnceLock::new();
    AT.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s(<\x22'`])(?:https?://(\[[0-9a-f:]+\]|[a-z0-9][a-z0-9.-]*)|(localhost|\d{1,3}(?:\.\d{1,3}){3}|[a-z0-9][a-z0-9-]*\.(?:lan|local|home|internal)))(?:[:/\s?!,.)>\x22'`]|$)").unwrap()
    })
    .captures_iter(text)
    .filter_map(|c| c.get(1).or(c.get(2)))
    .map(|m| same_host(m.as_str().trim_end_matches('.')))
    .collect()
}

/// on the open internet, and not on this PC or its network; or where the person said
fn may_go(url: &str, typed: &Typed) -> bool {
    // ASISTEN_BROWSER_LOCAL: for the trial
    if url == "about:blank" || std::env::var_os("ASISTEN_BROWSER_LOCAL").is_some() {
        return true;
    }
    let Some((host, port)) = host_of(url) else {
        return false;
    };
    if typed.lock().unwrap().contains(&same_host(&host)) {
        return true;
    }
    if host.parse::<std::net::IpAddr>().is_err()
        && host != "localhost"
        && !host.ends_with(".localhost")
        && std::env::var_os("HTTPS_PROXY").is_some()
    {
        // behind a proxy the name is looked up there
        return true;
    }
    open_to_all(&host, port)
}

impl Browser {
    pub fn new(profile: PathBuf) -> Browser {
        Browser {
            // the browser has a folder of its own to start from
            profile: std::path::absolute(&profile).unwrap_or(profile),
            open: Mutex::new(None),
            held: AtomicBool::new(false),
            typed: Default::default(),
        }
    }

    /// the person wrote this address themselves
    pub fn allow(&self, host: String) {
        let mut l = self.typed.lock().unwrap();
        if !l.contains(&host) {
            l.push(host);
        }
        let n = l.len().saturating_sub(30);
        l.drain(..n);
    }

    /// a new talk: what was written before does not count any more
    pub fn forget_homes(&self) {
        self.typed.lock().unwrap().clear();
    }

    /// is this at home, and did the person write it?
    pub fn is_allowed_home(&self, url: &str) -> bool {
        let url = with_scheme(url);
        let host = host_of(&url).map(|h| same_host(&h.0));
        host.is_some_and(|h| self.typed.lock().unwrap().contains(&h)) && at_home(&url)
    }

    /// starts it if it does not run; `shown`: with a window on the screen of this PC
    fn ready(&self, o: &mut Option<Open>, own: &str, shown: bool) -> Result<(), String> {
        if let Some(b) = o.as_mut() {
            if b.answers() && (b.shown || !shown) {
                return Ok(());
            }
            *o = None;
        }
        let all = found(own);
        let exe = all.first().ok_or("tidak ada browser di PC ini. Pasang Brave atau Chrome, atau tulis foldernya di halaman Asisten > Atur")?;
        fs::create_dir_all(&self.profile).map_err(|e| e.to_string())?;
        let port = self.profile.join("DevToolsActivePort");
        let _ = fs::remove_file(&port);
        let mut c = hidden_command(&exe.display().to_string());
        c.arg(format!("--user-data-dir={}", self.profile.display()))
            .args([
                // any free one, on this PC alone
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-sync",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-features=Translate,MediaRouter,OptimizationHints",
                "--lang=id",
                "--accept-lang=id,en",
                "--window-size=1200,900",
                "--mute-audio",
                // as an administrator it would start once more without those rights, and this one would end
                "--do-not-de-elevate",
            ]);
        if !shown {
            // nobody looks: its pictures are drawn by the processor, and the graphics card stays free for the AI, or asleep
            c.args(["--headless=new", "--disable-gpu"]);
        }
        #[cfg(unix)]
        if unsafe { libc::geteuid() } == 0 {
            c.arg("--no-sandbox");
        }
        c.arg("about:blank")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let mut child = c.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let end = Instant::now() + Duration::from_secs(40);
        let (n, path) = loop {
            let t = fs::read_to_string(&port).unwrap_or_default();
            if let Some((n, p)) = t.trim().split_once('\n') {
                if let Ok(n) = n.trim().parse::<u16>() {
                    break (n, p.trim().to_string());
                }
            }
            // one that ended well may have handed over to another of its kind
            let ended = matches!(child.try_wait(), Ok(Some(s)) if !s.success());
            if Instant::now() > end || ended {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} tidak mau menyala", exe.display()));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let wire = match Wire::open(n, &path) {
            Ok(w) => w,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let mut b = Open {
            child,
            wire,
            tab: String::new(),
            session: String::new(),
            last_id: 0,
            shown,
            used: Instant::now(),
            page: Page::default(),
            typed: self.typed.clone(),
            numbers: json!({}),
            at: 0,
            told: VecDeque::new(),
        };
        // nothing is saved on this PC
        let _ = b.call("Browser.setDownloadBehavior", json!({"behavior": "deny"}));
        let l = b.call("Target.getTargets", json!({}))?;
        let tab = l["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| t["type"] == "page")
            .map(|t| t["targetId"].clone());
        let tab = match tab {
            Some(t) => t,
            None => {
                b.call("Target.createTarget", json!({"url": "about:blank"}))?["targetId"].clone()
            }
        };
        let s = b.call(
            "Target.attachToTarget",
            json!({"targetId": tab, "flatten": true}),
        )?;
        b.tab = tab.as_str().unwrap_or("").to_string();
        b.session = s["sessionId"].as_str().unwrap_or("").to_string();
        for m in ["Page.enable", "Network.enable", "Runtime.enable"] {
            b.call(m, json!({}))?;
        }
        *o = Some(b);
        Ok(())
    }

    fn with<T>(
        &self,
        own: &str,
        f: impl FnOnce(&mut Open) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut o = self.open.lock().unwrap();
        self.ready(&mut o, own, false)?;
        let b = o.as_mut().unwrap();
        b.used = Instant::now();
        let r = f(b);
        b.used = Instant::now();
        r
    }

    /// closes it once nobody uses it any more; a window that the person looks at stays
    pub fn tidy(&self) {
        if self.held.load(Ordering::SeqCst) {
            return;
        }
        // in use right now: not idle
        let Ok(mut o) = self.open.try_lock() else {
            return;
        };
        if let Some(b) = o.as_mut() {
            let gone = !matches!(b.child.try_wait(), Ok(None)) && !b.answers();
            if gone || !b.shown && b.used.elapsed() > IDLE {
                *o = None;
            }
        }
    }

    pub fn close(&self) {
        *self.open.lock().unwrap() = None;
    }

    /// a window on the screen of this PC, for the person to sign in somewhere
    pub fn show(&self, own: &str) -> Result<(), String> {
        self.ready(&mut self.open.lock().unwrap(), own, true)
    }

    pub fn shown(&self) -> bool {
        self.open
            .try_lock()
            .is_ok_and(|o| o.as_ref().is_some_and(|b| b.shown))
    }

    pub fn go(&self, own: &str, url: &str) -> Result<String, String> {
        let url = with_scheme(url);
        if !may_go(&url, &self.typed) {
            return Err("alamat di PC atau jaringan sendiri hanya dibuka kalau pemilik mengetiknya sendiri di obrolan".into());
        }
        let home = at_home(&url);
        self.with(own, |b| {
            b.told.clear();
            // what stands at home has a certificate of its own making
            let _ = b.call(
                "Security.setIgnoreCertificateErrors",
                json!({"ignore": home}),
            );
            let r = b.call_for(
                "Page.navigate",
                json!({"url": url}),
                Duration::from_secs(40),
            )?;
            if let Some(e) = r["errorText"].as_str() {
                return Err(format!("halamannya tidak bisa dibuka ({e})"));
            }
            b.settle(Duration::from_secs(20))?;
            b.look()?;
            Ok(b.part())
        })
    }

    pub fn back(&self, own: &str) -> Result<String, String> {
        self.with(own, |b| {
            let h = b.call("Page.getNavigationHistory", json!({}))?;
            let i = h["currentIndex"].as_i64().unwrap_or(0) - 1;
            let e = h["entries"]
                .get(usize::try_from(i).map_err(|_| "tidak ada halaman sebelumnya")?)
                .cloned();
            let e = e.ok_or("tidak ada halaman sebelumnya")?;
            b.told.clear();
            b.call("Page.navigateToHistoryEntry", json!({"entryId": e["id"]}))?;
            b.settle(Duration::from_secs(15))?;
            b.look()?;
            Ok(b.part())
        })
    }

    /// the next part; at the end of the page it is scrolled, for those that go on by themselves
    pub fn further(&self, own: &str) -> Result<String, String> {
        self.with(own, |b| {
            let all = b.page.text.chars().count();
            if b.at >= all {
                b.told.clear();
                b.run("window.scrollTo(0, document.documentElement.scrollHeight); 1")?;
                b.settle(Duration::from_secs(8))?;
                let was = b.at;
                b.look()?;
                b.at = was.min(b.page.text.chars().count());
                if b.at >= b.page.text.chars().count() {
                    return Ok("Halamannya sudah habis.".into());
                }
            }
            Ok(b.part())
        })
    }

    /// what stands behind a number, on the page as it was given last
    pub fn thing(&self, n: usize) -> Option<(Thing, String)> {
        let o = self.open.lock().unwrap();
        let b = o.as_ref()?;
        Some((
            b.page.things.iter().find(|t| t.n == n)?.clone(),
            b.page.url.clone(),
        ))
    }

    /// all that can be pressed or filled in, as the page has it at this moment
    pub fn things_now(&self, own: &str) -> Result<Vec<Thing>, String> {
        self.with(own, |b| {
            let at = b.at;
            b.look()?;
            b.at = at;
            Ok(b.page.things.clone())
        })
    }

    pub fn title(&self) -> String {
        let o = self.open.lock().unwrap();
        o.as_ref().map_or(String::new(), |b| b.page.title.clone())
    }

    /// what the password on the page is for, if there is one
    pub fn password(&self) -> Option<Password> {
        let o = self.open.lock().unwrap();
        password_of(&o.as_ref()?.page)
    }

    pub fn press(&self, own: &str, n: usize) -> Result<String, String> {
        self.with(own, |b| {
            let v = b.run(&format!("{PLACE}({n})"))?;
            let at: Value = serde_json::from_str(v.as_str().unwrap_or("")).map_err(|_| "nomor itu tidak ada di halaman ini")?;
            b.told.clear();
            if at[2] == true {
                for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
                    let pressed = kind != "mouseMoved";
                    b.call("Input.dispatchMouseEvent", json!({"type": kind, "x": at[0], "y": at[1], "button": if pressed { "left" } else { "none" }, "clickCount": i32::from(pressed)}))?;
                }
            } else {
                // something lies on top of it
                b.run(&format!("globalThis.hs.els[{n} - 1].click(); 1"))?;
            }
            b.settle(Duration::from_secs(15))?;
            b.one_window()?;
            b.look()?;
            Ok(b.part())
        })
    }

    pub fn fill(&self, own: &str, n: usize, text: &str, enter: bool) -> Result<String, String> {
        self.with(own, |b| {
            if b.run(&format!("{FILL}({n})"))? != true {
                return Err("nomor itu tidak ada di halaman ini".into());
            }
            b.call("Input.insertText", json!({"text": text}))?;
            b.told.clear();
            if enter {
                for kind in ["rawKeyDown", "char", "keyUp"] {
                    b.call("Input.dispatchKeyEvent", json!({"type": kind, "key": "Enter", "code": "Enter", "text": "\r", "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13}))?;
                }
            }
            b.settle(Duration::from_secs(if enter { 15 } else { 3 }))?;
            b.look()?;
            Ok(b.part())
        })
    }

    pub fn choose(&self, own: &str, n: usize, want: &str) -> Result<String, String> {
        self.with(own, |b| {
            let v = b.run(&format!("{CHOOSE}({n}, {})", json!(want)))?;
            let got = v.as_str().unwrap_or("").to_string();
            if got.is_empty() {
                return Err(format!("\"{want}\" tidak ada di pilihan itu"));
            }
            b.told.clear();
            b.settle(Duration::from_secs(6))?;
            b.look()?;
            Ok(format!("Dipilih: {got}\n{}", b.part()))
        })
    }

    /// what it looks like now, as a JPEG
    /// A picture of a page that is given as text. It runs no scripts and fetches nothing: whatever stands in it can neither
    /// tell anybody anything nor show a file of this PC.
    pub fn paint(&self, own: &str, html: &str, wide: u32, high: u32) -> Result<Vec<u8>, String> {
        const ALONE: &str = "<!doctype html><meta charset=utf-8><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:\"><style>html,body{margin:0;min-height:100vh}*{box-sizing:border-box}</style>";
        // nor does it lead anywhere else by itself
        let html = Regex::new("(?i)http-equiv")
            .unwrap()
            .replace_all(html, "data-x");
        self.with(own, |b| {
            let size = |h: u32| json!({"width": wide, "height": h, "deviceScaleFactor": 1, "mobile": false});
            b.call("Emulation.setScriptExecutionDisabled", json!({"value": true}))?;
            b.call("Emulation.setDeviceMetricsOverride", size(high))?;
            let f = b.call("Page.getFrameTree", json!({}))?["frameTree"]["frame"]["id"].clone();
            b.call("Page.setDocumentContent", json!({"frameId": f, "html": format!("{ALONE}{html}")}))?;
            std::thread::sleep(Duration::from_millis(400));
            // what is longer is shown whole, up to a point
            let m = b.call("Page.getLayoutMetrics", json!({}))?;
            let full = m["cssContentSize"]["height"].as_f64().unwrap_or(0.0) as u32;
            if full > high {
                b.call("Emulation.setDeviceMetricsOverride", size(full.min(high * 3)))?;
                std::thread::sleep(Duration::from_millis(200));
            }
            let r = b.call("Page.captureScreenshot", json!({"format": "png"}))?;
            base64::engine::general_purpose::STANDARD
                .decode(r["data"].as_str().unwrap_or(""))
                .map_err(|e| e.to_string())
        })
    }

    pub fn picture(&self, own: &str) -> Result<Vec<u8>, String> {
        self.with(own, |b| {
            let r = b.call(
                "Page.captureScreenshot",
                json!({"format": "jpeg", "quality": 60}),
            )?;
            base64::engine::general_purpose::STANDARD
                .decode(r["data"].as_str().unwrap_or(""))
                .map_err(|e| e.to_string())
        })
    }
}

// ------------------------------------------------------------------------------------ what needs a yes
/// "localhost:9400" > "http://localhost:9400"; what is on the internet has https
fn with_scheme(url: &str) -> String {
    let url = url.trim();
    if url.contains("://") {
        return url.to_string();
    }
    let home = home_addresses(url).len() == 1;
    format!("{}://{url}", if home { "http" } else { "https" })
}

/// A page that asks for a password
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Password {
    /// it lets only those in who sign in: here it ends without the person
    ToGetIn,
    /// one thing among others, such as an account that can be made along with an order: the rest goes on without it
    Besides,
}

pub fn password_of(p: &Page) -> Option<Password> {
    use std::sync::OnceLock;
    static IN: OnceLock<Regex> = OnceLock::new();
    let secret = |t: &Thing| t.kind == "isian" && t.what.starts_with("password");
    if !p.things.iter().any(secret) {
        return None;
    }
    // a name or an address goes with it, and little else stands there
    let more = p
        .things
        .iter()
        .filter(|t| ["isian", "pilihan"].contains(&t.kind.as_str()) && !t.search && !secret(t))
        .count();
    let gets_in = p.things.iter().any(|t| {
        t.kind == "tombol"
            && IN
                .get_or_init(|| {
                    Regex::new(
                        r"(?i)\b(?:masuk|login|log ?in|sign ?in|lanjut|lanjutkan|continue|next)\b",
                    )
                    .unwrap()
                })
                .is_match(&t.label)
    });
    Some(if gets_in && more <= 2 && p.text.chars().count() < 3000 {
        Password::ToGetIn
    } else {
        Password::Besides
    })
}

/// why this may not be done at all, by whomever
pub fn never(t: &Thing) -> Option<&'static str> {
    if t.kind != "isian" {
        return None;
    }
    let w = &t.what;
    let has = |l: &[&str]| l.iter().any(|x| w.contains(x));
    if has(&[
        "password",
        "passwd",
        "sandi",
        "one-time-code",
        "otp",
        "pin-code",
    ]) {
        return Some("kata sandi dan kode hanya diisi oleh pemilik sendiri. Lewati isian itu dan lanjutkan yang lain. Hanya kalau halamannya menolak tanpa itu: pemilik bisa membuka jendela browsernya di laptop dari halaman Asisten > Atur > Browser, lalu mengisinya di situ");
    }
    if has(&[
        "cc-",
        "cardnumber",
        "card-number",
        "card_number",
        "cvv",
        "cvc",
    ]) {
        return Some("nomor kartu hanya diisi oleh pemilik sendiri");
    }
    None
}

/// Does pressing this send, buy, change or delete something? Then the person is asked first.
pub fn weighs(t: &Thing) -> bool {
    use std::sync::OnceLock;
    static WORDS: OnceLock<Regex> = OnceLock::new();
    if t.kind == "tautan" && !t.href.starts_with("javascript:") {
        // opening another page changes nothing, unless it says that it does
        static LINKS: OnceLock<Regex> = OnceLock::new();
        return LINKS
            .get_or_init(|| Regex::new(r"(?i)\b(?:hapus|delete|remove|unsubscribe|berhenti berlangganan|batalkan|cancel|konfirmasi|confirm|bayar|pay|logout|log out|sign ?out|keluar|unduh|download)\b").unwrap())
            .is_match(&t.label)
            || t.href.to_lowercase().contains("logout");
    }
    if t.search {
        return false;
    }
    if t.sends == "post" {
        return true;
    }
    WORDS
        .get_or_init(|| {
            Regex::new(r"(?i)\b(?:bayar|beli|checkout|check out|pesan|order|kirim|submit|send|post|posting|publish|terbitkan|tweet|hapus|delete|remove|batalkan|cancel|transfer|konfirmasi|confirm|setuju|agree|accept|terima|izinkan|allow|daftar|sign ?up|register|buat akun|create account|langganan|berlangganan|subscribe|unsubscribe|pay|buy|purchase|donate|donasi|like|suka|follow|ikuti|share|bagikan|reply|balas|komentar|comment|logout|log out|sign ?out|keluar|simpan|save|update|perbarui|ubah|unduh|download|install|instal|pasang|booking|reservasi|lamar|apply|masuk|login|log in|sign ?in|keranjang|cart|upload|unggah|lanjutkan pembayaran|place order)\b").unwrap()
        })
        .is_match(&t.label)
}

/// what goes along when this is pressed: the rest of its form, without passwords and what looks something up
pub fn along_with<'a>(t: &Thing, all: &'a [Thing]) -> Vec<&'a Thing> {
    all.iter()
        .filter(|x| {
            x.form == t.form
                && ["isian", "pilihan", "centang"].contains(&x.kind.as_str())
                && !x.search
                && never(x).is_none()
        })
        .collect()
}

/// words of the person's own that name just this: "Bandung" out of a list of towns
fn named(what: &str, asked: &str) -> bool {
    what.split(|c: char| !c.is_alphanumeric())
        .any(|w| w.chars().count() > 2 || w.chars().any(|c| c.is_ascii_digit()))
        && in_the_words(what, asked)
}

/// What is amiss in a form before it goes: what stands empty, and what is not as the person said. A small model fills in
/// one thing, and takes the rest for done.
pub fn amiss(form: &[&Thing], asked: &str) -> Vec<String> {
    form.iter()
        .filter_map(|x| {
            let it = format!("[{}] {}", x.n, x.label);
            match x.kind.as_str() {
                "isian" if x.value.is_empty() => Some(format!("{it} masih kosong")),
                "pilihan" if !named(&x.value, asked) => {
                    x.options.iter().find(|o| named(o, asked)).map(|o| {
                        format!(
                            "{it} masih \"{}\", padahal pemilik menulis \"{o}\"",
                            x.value
                        )
                    })
                }
                "centang" if x.needed && !x.on && x.what != "radio" => {
                    Some(format!("{it} wajib dicentang"))
                }
                _ => None,
            }
        })
        .take(6)
        .collect()
}

/// Does this go with such a thing? If not: what is there instead. Small models take the number of something else.
pub fn fits(act: &str, t: &Thing, text: &str, all: &[Thing]) -> Result<(), String> {
    let low = |s: &str| s.trim().to_lowercase();
    let words = |s: &str| -> Vec<String> {
        low(s)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 1)
            .map(str::to_string)
            .collect()
    };
    let is_it = text.trim().is_empty() || {
        let l = words(&t.label);
        l.is_empty() || words(text).iter().any(|w| l.contains(w))
    };
    match (act, t.kind.as_str()) {
        ("isi" | "pilih", "isian" | "pilihan") => Ok(()),
        ("isi", "centang") => Err(format!("{} tidak diisi, tapi diklik", show(t))),
        ("isi", _) => {
            let l: Vec<String> = all
                .iter()
                .filter(|x| ["isian", "pilihan"].contains(&x.kind.as_str()) && never(x).is_none())
                .take(12)
                .map(show)
                .collect();
            Err(format!(
                "{} bukan isian, hanya bisa diklik. {}",
                show(t),
                if l.is_empty() {
                    "Tidak ada isian di halaman ini".into()
                } else {
                    format!("Yang bisa diisi: {}", l.join(", "))
                }
            ))
        }
        ("klik" | "pilih", _) if !is_it => {
            let w = low(text);
            let there = all.iter().find(|x| {
                x.n != t.n
                    && (x.options.iter().any(|o| low(o) == w)
                        || !w.is_empty() && low(&x.label).contains(&w))
            });
            Err(match there {
                Some(x) => format!("{} bukan itu. \"{text}\" ada di {}", show(t), show(x)),
                None => format!("{} bukan \"{text}\"", show(t)),
            })
        }
        _ => Ok(()),
    }
}

fn show(x: &Thing) -> String {
    format!("[{}] {} \"{}\"", x.n, x.kind, x.label)
}

/// A number that is not on the page: what is there, first what still waits to be filled in, so that it can go on by itself.
pub fn no_such(n: usize, all: &[Thing]) -> String {
    let fields = all
        .iter()
        .filter(|x| ["isian", "pilihan", "centang"].contains(&x.kind.as_str()));
    let buttons = all.iter().filter(|x| x.kind == "tombol");
    let l: Vec<String> = fields
        .chain(buttons)
        .filter(|x| never(x).is_none())
        .take(12)
        .map(show)
        .collect();
    if l.is_empty() {
        return format!("nomor {n} tidak ada di halaman yang terakhir. Buka halamannya lagi");
    }
    format!(
        "nomor {n} tidak ada di halaman yang terakhir. Yang ada: {}. Lanjutkan dengan salah satu nomor itu",
        l.join(", ")
    )
}

/// Is it done once this is pressed? To agree to something, to sign in or to put it into the cart is only on the way there.
pub fn settles(t: &Thing) -> bool {
    use std::sync::OnceLock;
    static ON_THE_WAY: OnceLock<Regex> = OnceLock::new();
    static DONE: OnceLock<Regex> = OnceLock::new();
    let on_the_way = ON_THE_WAY.get_or_init(|| {
        Regex::new(r"(?i)\b(?:setuju|agree|accept|terima|izinkan|allow|masuk|login|log ?in|sign ?in|keranjang|cart)\b").unwrap()
    });
    // "Setuju dan bayar"
    let done = DONE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:pesan|beli|bayar|kirim|submit|order|checkout|check out|buy|pay|purchase|booking|reservasi|transfer)\b").unwrap()
    });
    t.kind != "centang" && (done.is_match(&t.label) || !on_the_way.is_match(&t.label))
}

/// Are these the person's own words? A page could ask for what it is not to know.
pub fn in_the_words(text: &str, asked: &str) -> bool {
    let low = asked.to_lowercase();
    let known: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).collect();
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2 || w.chars().any(|c| c.is_ascii_digit()))
        .all(|w| known.contains(&w))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thing(kind: &str, label: &str, what: &str) -> Thing {
        Thing {
            kind: kind.into(),
            label: label.into(),
            what: what.into(),
            ..Thing::default()
        }
    }

    #[test]
    fn what_a_password_is_for() {
        let page = |things: Vec<Thing>, letters: usize| Page {
            text: "x".repeat(letters),
            things,
            ..Page::default()
        };
        let sandi = || thing("isian", "Kata sandi", "password sandi");
        let nama = || thing("isian", "Nama", "text nama");
        let masuk = || thing("tombol", "Masuk", "");
        assert_eq!(password_of(&page(vec![nama(), masuk()], 90)), None);
        assert_eq!(
            password_of(&page(vec![nama(), sandi(), masuk()], 400)),
            Some(Password::ToGetIn)
        );
        // the shop of the trial: it can be ordered from without one
        let kota = thing("pilihan", "Kota", "");
        let pesan = thing("tombol", "Pesan sekarang", "");
        assert_eq!(
            password_of(&page(vec![nama(), sandi(), kota, pesan], 400)),
            Some(Password::Besides)
        );
        // a sign-in in the corner of a page that shows everything anyway
        assert_eq!(
            password_of(&page(vec![nama(), sandi(), masuk()], 4000)),
            Some(Password::Besides)
        );
        // an account that is made with an order
        let mut l = vec![sandi(), thing("tombol", "Lanjutkan", "")];
        l.extend(["Nama", "Alamat", "Telepon", "Email"].map(|n| thing("isian", n, "text")));
        assert_eq!(password_of(&page(l, 900)), Some(Password::Besides));
    }

    /// the form of the trial's shop
    fn shop(nama: &str, kota: &str) -> Vec<Thing> {
        let field = |n: usize, kind: &str, label: &str, what: &str, value: &str| Thing {
            n,
            form: 2,
            value: value.into(),
            ..thing(kind, label, what)
        };
        let mut l = vec![
            thing("tautan", "Beranda", ""),
            Thing {
                form: 1,
                search: true,
                ..thing("isian", "Cari produk", "text q")
            },
            field(7, "isian", "Nama", "text nama", nama),
            field(8, "isian", "Kata sandi", "password sandi", ""),
            field(9, "pilihan", "Kota", "", kota),
            field(10, "centang", "Setuju syarat", "checkbox", ""),
            field(11, "tombol", "Pesan sekarang", "", ""),
            thing("tombol", "Hapus semua", ""),
        ];
        l[4].options = vec!["Jakarta".into(), "Bandung".into()];
        for (i, n) in [(0, 3), (1, 5), (7, 13)] {
            l[i].n = n;
        }
        l
    }

    #[test]
    fn what_is_amiss_before_it_goes() {
        let asked = "pesan 1 SSD 1TB atas nama Dedy, kota Bandung";
        let wrong = |l: &[Thing]| amiss(&along_with(&l[6], l), asked);
        // as it went out in the trial, with nobody's name on it
        assert_eq!(
            wrong(&shop("", "Jakarta")),
            [
                "[7] Nama masih kosong",
                "[9] Kota masih \"Jakarta\", padahal pemilik menulis \"Bandung\""
            ]
        );
        assert!(wrong(&shop("Dedy", "Bandung")).is_empty());
        let mut l = shop("Dedy", "Bandung");
        l[5].needed = true;
        assert_eq!(wrong(&l), ["[10] Setuju syarat wajib dicentang"]);
        // where nobody said which, it stays
        assert!(amiss(&along_with(&l[6], &shop("Dedy", "Jakarta")), "pesan SSD").is_empty());
        // a button of its own takes nothing along
        assert!(along_with(&l[7], &l).is_empty());
    }

    #[test]
    fn the_number_of_something_else() {
        let l = shop("", "Jakarta");
        let f = |act: &str, i: usize, text: &str| fits(act, &l[i], text, &l);
        assert_eq!(f("isi", 2, "Dedy"), Ok(()));
        assert_eq!(f("pilih", 4, "Bandung"), Ok(()));
        // one to type into that offers a list
        assert_eq!(f("pilih", 2, "Bandung"), Ok(()));
        assert_eq!(f("klik", 6, ""), Ok(()));
        assert_eq!(f("klik", 6, "tombol pesan"), Ok(()));
        // as it did in the trial: the link to the front page, which emptied the form
        assert_eq!(
            f("isi", 0, "SSD 1TB").unwrap_err(),
            "[3] tautan \"Beranda\" bukan isian, hanya bisa diklik. Yang bisa diisi: [5] isian \"Cari produk\", [7] isian \"Nama\", [9] pilihan \"Kota\""
        );
        assert_eq!(
            f("klik", 0, "SSD 1TB").unwrap_err(),
            "[3] tautan \"Beranda\" bukan \"SSD 1TB\""
        );
        assert_eq!(
            f("pilih", 7, "Bandung").unwrap_err(),
            "[13] tombol \"Hapus semua\" bukan itu. \"Bandung\" ada di [9] pilihan \"Kota\""
        );
        assert!(f("isi", 5, "ya").unwrap_err().contains("diklik"));
        // a number that is not there: it is told what is, and not the box for a password
        let t = no_such(1, &l);
        assert!(
            t.contains("[9] pilihan \"Kota\"") && t.contains("[11] tombol"),
            "{t}"
        );
        assert!(!t.contains("sandi"), "{t}");
        assert!(no_such(1, &[]).contains("Buka halamannya"));
    }

    #[test]
    fn addresses_at_home() {
        for (t, want) in [
            ("buka http://localhost:9400 dong", vec!["localhost"]),
            (
                "cek 192.168.1.5:8080/a, lalu 127.0.0.1",
                vec!["192.168.1.5", "localhost"],
            ),
            ("buka nas.lan", vec!["nas.lan"]),
            ("versi 1.2.3", vec![]),
            ("dedy@localhost", vec![]),
        ] {
            assert_eq!(home_addresses(t), want, "{t}");
        }
        let b = Browser::new("x".into());
        assert!(!b.is_allowed_home("http://localhost:9400"));
        b.allow("localhost".into());
        assert!(b.is_allowed_home("127.0.0.1:4567") && !b.is_allowed_home("http://192.168.1.5"));
        assert!(
            may_go("http://localhost:9400/x", &b.typed) && !may_go("http://10.0.0.1", &b.typed)
        );
        assert_eq!(with_scheme("localhost:9400"), "http://localhost:9400");
        assert_eq!(with_scheme("detik.com"), "https://detik.com");
    }

    #[test]
    fn what_is_only_on_the_way() {
        for (kind, label) in [
            ("centang", "Setuju syarat"),
            ("tombol", "Terima semua"),
            ("tombol", "Masuk"),
            ("tombol", "Tambah ke keranjang"),
        ] {
            assert!(!settles(&thing(kind, label, "")), "{label}");
        }
        for label in [
            "Pesan sekarang",
            "Setuju dan bayar",
            "Kirim",
            "Daftar",
            "Hapus akun",
        ] {
            assert!(settles(&thing("tombol", label, "")), "{label}");
        }
    }
}
