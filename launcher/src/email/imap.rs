//! A small IMAP client: what the email part needs, over TLS. Replies are read whole (with their
//! literals) and taken apart into simple values, so no reply can stop it.
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::client::TlsStream;

/// a mail part larger than this is not fetched
const MAX_LITERAL: usize = 80 << 20;
const MAX_LINE: usize = 4 << 20;
/// how long a server may be silent while it owes an answer
const ANSWER: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub enum Error {
    /// the connection or the server has trouble: try again later
    Net(String),
    /// the server understood and refuses
    No(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Net(s) | Error::No(s) => f.write_str(s),
        }
    }
}

fn net(e: impl std::fmt::Display) -> Error {
    Error::Net(e.to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub enum V {
    Nil,
    Atom(String),
    Str(Vec<u8>),
    List(Vec<V>),
}

impl V {
    pub fn text(&self) -> Option<String> {
        match self {
            V::Atom(s) => Some(s.clone()),
            V::Str(b) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    }

    pub fn list(&self) -> &[V] {
        match self {
            V::List(l) => l,
            _ => &[],
        }
    }

    pub fn num(&self) -> Option<u64> {
        self.text()?.parse().ok()
    }

    pub fn is(&self, word: &str) -> bool {
        matches!(self, V::Atom(s) if s.eq_ignore_ascii_case(word))
    }
}

/// one answer of the server: its values, and its text for people
#[derive(Debug)]
pub struct Reply {
    pub v: Vec<V>,
    pub raw: String,
}

impl Reply {
    fn at(&self, i: usize, word: &str) -> bool {
        self.v.get(i).is_some_and(|v| v.is(word))
    }
}

enum Piece {
    Text(Vec<u8>),
    Literal(Vec<u8>),
}

fn parse(pieces: Vec<Piece>) -> Vec<V> {
    let mut open: Vec<Vec<V>> = vec![vec![]];
    let push = |open: &mut Vec<Vec<V>>, v: V| open.last_mut().unwrap().push(v);
    for p in pieces {
        let t = match p {
            Piece::Literal(b) => {
                push(&mut open, V::Str(b));
                continue;
            }
            Piece::Text(t) => t,
        };
        let mut i = 0;
        while i < t.len() {
            match t[i] {
                b' ' | b'\t' => i += 1,
                b'(' => {
                    open.push(vec![]);
                    i += 1;
                }
                b')' => {
                    if open.len() > 1 {
                        let l = open.pop().unwrap();
                        push(&mut open, V::List(l));
                    }
                    i += 1;
                }
                b'"' => {
                    let mut s = vec![];
                    i += 1;
                    while i < t.len() && t[i] != b'"' {
                        if t[i] == b'\\' && i + 1 < t.len() {
                            i += 1;
                        }
                        s.push(t[i]);
                        i += 1;
                    }
                    i += 1;
                    push(&mut open, V::Str(s));
                }
                _ => {
                    // BODY[HEADER.FIELDS (DATE)] and [UIDNEXT 5] are one word each
                    let from = i;
                    let mut inside = 0u32;
                    while i < t.len() {
                        match t[i] {
                            b'[' => inside += 1,
                            b']' => inside = inside.saturating_sub(1),
                            b' ' | b'(' | b')' if inside == 0 => break,
                            _ => {}
                        }
                        i += 1;
                    }
                    let word = String::from_utf8_lossy(&t[from..i]).into_owned();
                    let v = if word.eq_ignore_ascii_case("NIL") {
                        V::Nil
                    } else {
                        V::Atom(word)
                    };
                    push(&mut open, v);
                }
            }
        }
    }
    while open.len() > 1 {
        let l = open.pop().unwrap();
        push(&mut open, V::List(l));
    }
    open.pop().unwrap()
}

/// the size in a line that ends in {123} (what follows is that many bytes, as they are)
fn literal(line: &[u8]) -> Option<(usize, usize)> {
    let body = line.strip_suffix(b"}")?;
    let at = body.iter().rposition(|&b| b == b'{')?;
    let n = std::str::from_utf8(&body[at + 1..])
        .ok()?
        .trim_end_matches('+')
        .parse()
        .ok()?;
    let at = if at > 0 && line[at - 1] == b'~' {
        at - 1
    } else {
        at
    };
    Some((at, n))
}

/// a text as IMAP wants it in a command
pub fn quote(s: &str) -> String {
    let clean: String = s.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
    format!("\"{}\"", clean.replace('\\', "\\\\").replace('"', "\\\""))
}

#[derive(Clone)]
pub struct Selected {
    pub uidvalidity: u64,
    pub uidnext: u64,
}

/// what a FETCH gave for one mail: UID, FLAGS, BODY[...] and so on
pub struct Fetched(Vec<V>);

impl Fetched {
    pub fn get(&self, key: &str) -> Option<&V> {
        self.0
            .chunks(2)
            .find(|c| {
                matches!(&c[0], V::Atom(k) if {
                    // BODY[1]<0> answers BODY[1]
                    let k = k.split('<').next().unwrap_or("");
                    k.eq_ignore_ascii_case(key)
                })
            })
            .and_then(|c| c.get(1))
    }

    pub fn uid(&self) -> Option<u32> {
        self.get("UID")?.num().map(|n| n as u32)
    }

    pub fn bytes(&self, key: &str) -> Option<&[u8]> {
        match self.get(key)? {
            V::Str(b) => Some(b),
            _ => None,
        }
    }

    pub fn seen(&self) -> bool {
        self.get("FLAGS")
            .is_some_and(|f| f.list().iter().any(|f| f.is("\\Seen")))
    }
}

pub struct Imap {
    io: BufReader<TlsStream<TcpStream>>,
    n: u32,
    idle: Option<String>,
    can_idle: bool,
    /// the server spoke of new mail since the last look
    news: bool,
    /// it spoke of a mail whose marks changed (read in another program)
    marks: bool,
    /// the inbox as it was selected, while it is
    inbox: Option<Selected>,
}

impl Imap {
    pub async fn connect(host: &str, port: u16, user: &str, pass: &str) -> Result<Imap, Error> {
        let stream = super::net::tls(host, port).await.map_err(Error::Net)?;
        let mut me = Imap {
            io: BufReader::with_capacity(16 << 10, stream),
            n: 0,
            idle: None,
            can_idle: false,
            news: false,
            marks: false,
            inbox: None,
        };
        let hello = me.reply(ANSWER).await?;
        if !hello.at(1, "OK") {
            return Err(Error::Net(hello.raw));
        }
        me.cmd(&format!("LOGIN {} {}", quote(user), quote(pass)))
            .await?;
        let caps = me.cmd("CAPABILITY").await?;
        me.can_idle = caps
            .iter()
            .any(|r| r.at(1, "CAPABILITY") && r.v.iter().any(|v| v.is("IDLE")));
        Ok(me)
    }

    async fn line(&mut self, wait: Duration) -> Result<Vec<u8>, Error> {
        let mut line = vec![];
        loop {
            let buf = timeout(wait, self.io.fill_buf())
                .await
                .map_err(|_| net("no answer from the mail server"))?
                .map_err(net)?;
            if buf.is_empty() {
                return Err(net("the mail server closed the connection"));
            }
            let (n, done) = match buf.iter().position(|&b| b == b'\n') {
                Some(i) => (i + 1, true),
                None => (buf.len(), false),
            };
            line.extend_from_slice(&buf[..n]);
            self.io.consume(n);
            if done {
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(line);
            }
            if line.len() > MAX_LINE {
                return Err(net("the mail server's answer is too long"));
            }
        }
    }

    async fn reply(&mut self, wait: Duration) -> Result<Reply, Error> {
        let mut pieces = vec![];
        let mut raw = String::new();
        loop {
            let mut line = self.line(wait).await?;
            if pieces.is_empty() {
                raw = String::from_utf8_lossy(&line).into_owned();
            }
            let Some((at, n)) = literal(&line) else {
                pieces.push(Piece::Text(line));
                break;
            };
            if n > MAX_LITERAL {
                return Err(net("that part of the mail is too large"));
            }
            line.truncate(at);
            pieces.push(Piece::Text(line));
            let mut data = vec![0; n];
            let mut have = 0;
            while have < n {
                let got = timeout(wait, self.io.read(&mut data[have..]))
                    .await
                    .map_err(|_| net("no answer from the mail server"))?
                    .map_err(net)?;
                if got == 0 {
                    return Err(net("the mail server closed the connection"));
                }
                have += got;
            }
            pieces.push(Piece::Literal(data));
        }
        let r = Reply {
            v: parse(pieces),
            raw,
        };
        self.news |= r.at(2, "EXISTS");
        Ok(r)
    }

    async fn write(&mut self, b: &[u8]) -> Result<(), Error> {
        let io = self.io.get_mut();
        timeout(ANSWER, async {
            io.write_all(b).await?;
            io.flush().await
        })
        .await
        .map_err(|_| net("the mail server takes nothing"))?
        .map_err(net)
    }

    fn tag(&mut self) -> String {
        self.n += 1;
        format!("h{}", self.n)
    }

    async fn cmd(&mut self, line: &str) -> Result<Vec<Reply>, Error> {
        let tag = self.tag();
        self.write(format!("{tag} {line}\r\n").as_bytes()).await?;
        self.finish(&tag).await
    }

    /// everything up to the answer to `tag`
    async fn finish(&mut self, tag: &str) -> Result<Vec<Reply>, Error> {
        let mut all = vec![];
        loop {
            let r = self.reply(ANSWER).await?;
            if r.at(0, tag) {
                if r.at(1, "OK") {
                    return Ok(all);
                }
                let why = r.raw.splitn(3, ' ').nth(2).unwrap_or("").to_string();
                // "try again later" is no refusal
                let later = ["[UNAVAILABLE]", "[INUSE]", "[LIMIT]", "[SERVERBUG]"];
                return Err(if later.iter().any(|c| why.contains(c)) {
                    Error::Net(why)
                } else {
                    Error::No(why)
                });
            }
            if r.at(1, "BYE") && all.is_empty() {
                return Err(Error::Net(r.raw));
            }
            all.push(r);
        }
    }

    /// selects the inbox, unless it is
    pub async fn inbox(&mut self) -> Result<Selected, Error> {
        if let Some(s) = &self.inbox {
            return Ok(s.clone());
        }
        let s = self.select("INBOX").await?;
        self.inbox = Some(s.clone());
        Ok(s)
    }

    pub async fn select(&mut self, folder: &str) -> Result<Selected, Error> {
        self.inbox = None;
        let all = self.cmd(&format!("SELECT {}", quote(folder))).await?;
        let code = |name: &str| {
            all.iter().find_map(|r| {
                let V::Atom(a) = r.v.get(2)? else { return None };
                let mut w = a.trim_matches(['[', ']']).split(' ');
                w.next()?
                    .eq_ignore_ascii_case(name)
                    .then(|| w.next()?.parse().ok())?
            })
        };
        // who selects a folder looks at all of it
        self.news = false;
        Ok(Selected {
            uidvalidity: code("UIDVALIDITY").unwrap_or(0),
            uidnext: code("UIDNEXT").unwrap_or(0),
        })
    }

    /// the folder with this use (\Sent, \All, \Trash ...)
    pub async fn folder(&mut self, usage: &str) -> Result<Option<String>, Error> {
        let all = self.cmd("LIST \"\" \"*\"").await?;
        Ok(all.iter().find_map(|r| {
            let flags = r.v.get(2)?.list();
            (r.at(1, "LIST") && flags.iter().any(|f| f.is(usage))).then(|| r.v.last()?.text())?
        }))
    }

    pub async fn search(&mut self, what: &str) -> Result<Vec<u32>, Error> {
        let all = self.cmd(&format!("UID SEARCH {what}")).await?;
        let mut found: Vec<u32> = all
            .iter()
            .filter(|r| r.at(1, "SEARCH"))
            .flat_map(|r| r.v.iter().skip(2).filter_map(|v| v.num()))
            .map(|n| n as u32)
            .collect();
        found.sort_unstable();
        Ok(found)
    }

    pub async fn fetch(&mut self, uids: &str, what: &str) -> Result<Vec<Fetched>, Error> {
        let all = self.cmd(&format!("UID FETCH {uids} {what}")).await?;
        let mut got: Vec<Fetched> = all
            .into_iter()
            .filter(|r| r.at(2, "FETCH"))
            .filter_map(|mut r| match r.v.pop() {
                Some(V::List(l)) => Some(Fetched(l)),
                _ => None,
            })
            .filter(|f| f.uid().is_some())
            .collect();
        got.sort_by_key(|f| f.uid());
        Ok(got)
    }

    pub async fn mark_seen(&mut self, uids: &[u32]) -> Result<(), Error> {
        let set: Vec<String> = uids.iter().map(|u| u.to_string()).collect();
        self.cmd(&format!(
            "UID STORE {} +FLAGS.SILENT (\\Seen)",
            set.join(",")
        ))
        .await
        .map(|_| ())
    }

    pub async fn append(&mut self, folder: &str, mail: &[u8]) -> Result<(), Error> {
        let tag = self.tag();
        self.write(
            format!(
                "{tag} APPEND {} (\\Seen) {{{}}}\r\n",
                quote(folder),
                mail.len()
            )
            .as_bytes(),
        )
        .await?;
        loop {
            let r = self.reply(ANSWER).await?;
            if r.at(0, "+") {
                break;
            }
            if r.at(0, &tag) {
                return Err(Error::No(r.raw));
            }
        }
        self.write(mail).await?;
        self.write(b"\r\n").await?;
        self.finish(&tag).await.map(|_| ())
    }

    /// tells the server to say when something happens
    pub async fn idle(&mut self) -> Result<(), Error> {
        if !self.can_idle {
            return Ok(());
        }
        let tag = self.tag();
        self.write(format!("{tag} IDLE\r\n").as_bytes()).await?;
        loop {
            let r = self.reply(ANSWER).await?;
            if r.at(0, "+") {
                break;
            }
            if r.at(0, &tag) {
                return Err(Error::No(r.raw));
            }
        }
        self.idle = Some(tag);
        Ok(())
    }

    /// waits until the server says something; may be dropped half way without losing anything
    pub async fn wait(&mut self) -> Result<(), Error> {
        self.io.fill_buf().await.map(|_| ()).map_err(net)
    }

    /// reads what the server said
    pub async fn heard(&mut self) -> Result<(), Error> {
        loop {
            let r = self.reply(ANSWER).await?;
            if r.at(1, "BYE") {
                return Err(Error::Net(r.raw));
            }
            self.marks |= r.at(2, "FETCH");
            if self.io.buffer().is_empty() {
                return Ok(());
            }
        }
    }

    /// how long to wait before asking again: a server that cannot tell is asked every minute
    pub fn patience(&self) -> Duration {
        Duration::from_secs(if self.can_idle { 9 * 60 } else { 60 })
    }

    /// new mail, or other marks
    pub fn has_news(&self) -> bool {
        self.news || self.marks
    }

    /// ends idle(); true when there may be new mail
    pub async fn done(&mut self) -> Result<bool, Error> {
        self.marks = false;
        match self.idle.take() {
            None => {
                self.cmd("NOOP").await?;
            }
            Some(tag) => {
                self.write(b"DONE\r\n").await?;
                self.finish(&tag).await?;
            }
        }
        Ok(std::mem::take(&mut self.news))
    }

    pub async fn logout(&mut self) {
        let _ = timeout(Duration::from_secs(5), self.cmd("LOGOUT")).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<V> {
        parse(vec![Piece::Text(s.as_bytes().to_vec())])
    }

    #[test]
    fn answers_become_values() {
        let v = text(r#"* LIST (\HasNoChildren \Sent) "/" "[Gmail]/Sent \"Mail\"""#);
        assert!(v[2].list()[1].is("\\sent"));
        assert_eq!(v[4].text().unwrap(), "[Gmail]/Sent \"Mail\"");
        let v = text("* OK [UIDVALIDITY 12] ok");
        assert!(v[2].is("[UIDVALIDITY 12]"));
        let v = parse(vec![
            Piece::Text(b"* 3 FETCH (UID 7 BODY[HEADER.FIELDS (DATE FROM)] ".to_vec()),
            Piece::Literal(b"Date: (\"\r\n".to_vec()),
            Piece::Text(b" FLAGS (\\Seen) X NIL)".to_vec()),
        ]);
        let V::List(l) = v[3].clone() else { panic!() };
        let f = Fetched(l);
        assert_eq!(f.uid(), Some(7));
        assert!(f.seen());
        assert_eq!(
            f.bytes("BODY[HEADER.FIELDS (DATE FROM)]").unwrap(),
            b"Date: (\"\r\n"
        );
        assert_eq!(f.get("X"), Some(&V::Nil));
        // nonsense is no trouble
        text("* )) ( \"open");
        text("]] [ (");
        assert_eq!(text(""), vec![]);
    }

    #[test]
    fn literals_are_seen_at_the_end_of_a_line() {
        assert_eq!(literal(b"* 1 FETCH (BODY[] {42}"), Some((18, 42)));
        assert_eq!(literal(b"BODY[] ~{4}"), Some((7, 4)));
        assert_eq!(literal(b"a {x}"), None);
        assert_eq!(literal(b"plain"), None);
        assert_eq!(quote("a\"b\\c\r\nd"), r#""a\"b\\cd""#);
    }
}
