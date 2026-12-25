//! What a mail holds: its header, and its parts as the server describes them (BODYSTRUCTURE), so
//! that only the text is fetched and a file only when it is opened.
use mail_parser::{AddressList, MessageParser};
use serde::{Deserialize, Serialize};

use super::imap::V;

pub type Address = (String, String); // name (may be empty), address

#[derive(Debug, Default, Clone)]
pub struct Head {
    pub from: Address,
    pub reply_to: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub id: String,
    pub refs: Vec<String>,
    pub answer: bool,
    pub bulk: bool,
    pub date: i64,
}

fn addresses(l: Option<AddressList>) -> Vec<Address> {
    let Some(l) = l else { return vec![] };
    l.mailboxes()
        .filter_map(|m| {
            let a = m.address()?.trim().to_string();
            let n = m.name().unwrap_or("").trim().trim_matches(['"', '\'']);
            // a name that only repeats the address says nothing
            let n = if n.eq_ignore_ascii_case(&a) { "" } else { n };
            (!a.is_empty()).then(|| (one_line(n), a))
        })
        .take(100)
        .collect()
}

pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Head {
    pub fn read(raw: &[u8]) -> Head {
        let Some(m) = MessageParser::default().parse(raw) else {
            return Head::default();
        };
        let h = m.headers();
        let word = |name: &'static str| {
            h.get(name)
                .map(|v| String::from_utf8_lossy(v.raw_value()).trim().to_lowercase())
                .unwrap_or_default()
        };
        let from = addresses(h.from().or_else(|| h.sender()));
        let mut refs: Vec<String> = vec![];
        for l in [h.references(), h.in_reply_to()].into_iter().flatten() {
            for id in l.iter() {
                if !refs.iter().any(|r| r == id) {
                    refs.push(id.to_string());
                }
            }
        }
        Head {
            from: from.into_iter().next().unwrap_or_default(),
            reply_to: addresses(h.reply_to()),
            to: addresses(h.to()),
            cc: addresses(h.cc()),
            subject: one_line(h.subject().unwrap_or("")),
            id: h.message_id().unwrap_or("").to_string(),
            answer: !refs.is_empty(),
            refs,
            bulk: h.contains("List-Unsubscribe")
                || h.contains("List-Id")
                || matches!(word("Precedence").as_str(), "bulk" | "list" | "junk"),
            date: h.date().map(|d| d.to_timestamp()).unwrap_or(0),
        }
    }

    /// whom an answer goes to
    pub fn answer_to(&self) -> Vec<Address> {
        if self.reply_to.is_empty() {
            vec![self.from.clone()]
        } else {
            self.reply_to.clone()
        }
    }
}

/// the subject without "Re:", "Fwd:", "Bls:" and so on; and whether it said "passed on"
pub fn topic(subject: &str) -> (&str, bool) {
    let mut s = subject.trim();
    let mut forwarded = false;
    while let Some((p, rest)) = s.split_once(':') {
        let p = p.trim().to_lowercase();
        let p = p.split(['[', '(']).next().unwrap_or("").trim();
        match p {
            "re" | "bls" | "balas" | "aw" | "sv" | "antw" => {}
            "fwd" | "fw" | "trs" | "terusan" | "wg" => forwarded = true,
            _ => break,
        }
        s = rest.trim();
    }
    (s, forwarded)
}

/// one part of a mail, with all that is needed to fetch and show it later
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    #[serde(rename = "s")]
    pub section: String,
    #[serde(rename = "m")]
    pub mime: String,
    #[serde(rename = "c", default, skip_serializing_if = "String::is_empty")]
    pub charset: String,
    #[serde(rename = "e", default, skip_serializing_if = "String::is_empty")]
    pub encoding: String,
    #[serde(rename = "n", default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// bytes as sent (base64 is a third larger than the file)
    #[serde(skip)]
    pub size: u64,
    #[serde(skip)]
    pub cid: String,
}

#[derive(Debug, Default)]
pub struct Content {
    pub html: Vec<Part>,
    pub text: Vec<Part>,
    pub files: Vec<Part>,
    /// pictures inside the HTML
    pub inline: Vec<Part>,
}

impl Content {
    pub fn read(structure: Option<&V>) -> Content {
        let mut c = Content::default();
        if let Some(v) = structure {
            c.walk(v, "", "", 0);
        }
        c
    }

    fn walk(&mut self, v: &V, at: &str, parent: &str, depth: u32) {
        let l = v.list();
        if l.is_empty() || depth > 30 {
            return;
        }
        if matches!(l[0], V::List(_)) {
            let n = l.iter().take_while(|p| matches!(p, V::List(_))).count();
            let kind = l
                .get(n)
                .and_then(|s| s.text())
                .unwrap_or_default()
                .to_lowercase();
            for (i, p) in l[..n].iter().enumerate() {
                let sec = if at.is_empty() {
                    format!("{}", i + 1)
                } else {
                    format!("{at}.{}", i + 1)
                };
                self.walk(p, &sec, &kind, depth + 1);
            }
            return;
        }
        let word = |i: usize| l.get(i).and_then(|v| v.text()).unwrap_or_default();
        let mime = format!("{}/{}", word(0), word(1)).to_lowercase();
        let disposition = l.iter().skip(7).rev().find_map(|v| {
            let d = v.list();
            let kind = d.first()?.text()?.to_lowercase();
            matches!(kind.as_str(), "attachment" | "inline")
                .then(|| (kind == "attachment", d.get(1).cloned().unwrap_or(V::Nil)))
        });
        let mut name = String::new();
        if let Some((_, p)) = &disposition {
            name = param(p, "filename");
        }
        let params = l.get(2).cloned().unwrap_or(V::Nil);
        if name.is_empty() {
            name = param(&params, "name");
        }
        let mut part = Part {
            section: if at.is_empty() { "1".into() } else { at.into() },
            charset: param(&params, "charset"),
            encoding: word(5).to_lowercase(),
            size: l.get(6).and_then(|v| v.num()).unwrap_or(0),
            cid: word(3).trim_matches(['<', '>']).to_string(),
            name: file_name(&name),
            mime,
        };
        let file = disposition.as_ref().is_some_and(|d| d.0);
        let mime = part.mime.clone();
        match mime.as_str() {
            "text/html" if !file && part.name.is_empty() => self.html.push(part),
            "text/plain" if !file && part.name.is_empty() => self.text.push(part),
            "application/pgp-signature"
            | "application/pkcs7-signature"
            | "application/x-pkcs7-signature"
            | "message/delivery-status"
            | "text/rfc822-headers" => {}
            m if m.starts_with("image/") && !file && parent == "related" => self.inline.push(part),
            m => {
                let ext = match m {
                    "message/rfc822" => "email.eml",
                    "text/calendar" => "undangan.ics",
                    "text/html" => "halaman.html",
                    "text/plain" => "teks.txt",
                    "image/jpeg" => "gambar.jpg",
                    "image/png" => "gambar.png",
                    "image/gif" => "gambar.gif",
                    "application/pdf" => "dokumen.pdf",
                    _ => "lampiran",
                };
                if part.name.is_empty() {
                    part.name = ext.into();
                } else if m == "message/rfc822" && !part.name.to_lowercase().ends_with(".eml") {
                    part.name.push_str(".eml");
                }
                self.files.push(part);
            }
        }
    }

    /// the part that is read: HTML when there is some
    pub fn body(&self) -> &[Part] {
        let l = if self.html.is_empty() {
            &self.text
        } else {
            &self.html
        };
        &l[..l.len().min(3)]
    }
}

/// a parameter of a part (charset, name), also one written in pieces or in another alphabet
fn param(list: &V, name: &str) -> String {
    let l = list.list();
    let mut head = String::from("Content-Disposition: attachment");
    let mut any = false;
    for c in l.chunks(2) {
        let (Some(k), Some(v)) = (c[0].text(), c.get(1).and_then(|v| v.text())) else {
            continue;
        };
        let k = k.to_lowercase();
        if k == name && v.is_ascii() && !v.contains("=?") {
            return v;
        }
        if k == name || k.strip_prefix(name).is_some_and(|r| r.starts_with('*')) {
            if k == name && !v.is_ascii() {
                return v;
            }
            any = true;
            let v = v.replace(['\r', '\n'], " ");
            head.push_str(&format!(
                "; {k}=\"{}\"",
                v.replace('\\', "\\\\").replace('"', "\\\"")
            ));
        }
    }
    if !any {
        return String::new();
    }
    head.push_str("\r\n\r\n");
    MessageParser::default()
        .parse(head.as_bytes())
        .and_then(|m| {
            m.root()
                .headers()
                .get("Content-Disposition")
                .and_then(|h| h.value().as_content_type())
                .and_then(|c| c.attribute(name).map(String::from))
        })
        .unwrap_or_default()
}

/// a name a file can have on Windows and in an address
fn file_name(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let s = one_line(&s);
    let s = s.trim_matches(['.', ' ']);
    if s.chars().count() <= 120 {
        return s.to_string();
    }
    // keep the end: it says what the file is
    let (stem, ext) = match s.rsplit_once('.') {
        Some((a, b)) if b.len() < 12 => (a, format!(".{b}")),
        _ => (s, String::new()),
    };
    format!("{}{ext}", stem.chars().take(100).collect::<String>())
}

fn whole(p: &Part, raw: &[u8]) -> Vec<u8> {
    let clean = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_graphic() && !matches!(c, '"' | ';'))
            .collect::<String>()
    };
    let mut m = format!("Content-Type: {}", clean(&p.mime));
    if !p.charset.is_empty() {
        m.push_str(&format!("; charset=\"{}\"", clean(&p.charset)));
    }
    if !p.encoding.is_empty() {
        m.push_str(&format!(
            "\r\nContent-Transfer-Encoding: {}",
            clean(&p.encoding)
        ));
    }
    m.push_str("\r\n\r\n");
    let mut m = m.into_bytes();
    m.extend_from_slice(raw);
    m
}

/// a text part's text, whatever it was written in
pub fn text_of(p: &Part, raw: &[u8]) -> String {
    let m = whole(p, raw);
    MessageParser::default()
        .parse(&m[..])
        .and_then(|m| m.root().root_part().text().map(|t| t.into_owned()))
        .unwrap_or_default()
}

/// a file as it was before it was packed for sending
pub fn file_of(p: &Part, mut raw: Vec<u8>) -> Vec<u8> {
    match p.encoding.as_str() {
        "base64" => {
            unpack(&mut raw);
            raw
        }
        "quoted-printable" => {
            // read as bytes: the kind of file does not matter here
            let as_bytes = Part {
                mime: "application/octet-stream".into(),
                encoding: p.encoding.clone(),
                ..Default::default()
            };
            MessageParser::default()
                .parse(&whole(&as_bytes, &raw)[..])
                .map(|m| m.root().root_part().decoded().into_owned())
                .unwrap_or_default()
        }
        _ => raw,
    }
}

/// base64, over itself: a file of 25 MB needs its room once
fn unpack(b: &mut Vec<u8>) {
    let (mut out, mut n, mut bits) = (0, 0u32, 0u32);
    for i in 0..b.len() {
        let v = match b[i] {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'a'..=b'z' => c - b'a' + 26,
            c @ b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                // the end of a piece; some mails hold several
                bits = 0;
                continue;
            }
            _ => continue,
        };
        n = n << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            b[out] = (n >> bits) as u8;
            out += 1;
        }
    }
    b.truncate(out);
    b.shrink_to_fit();
}

/// "17-Jul-2026 02:44:25 -0700", as the server writes when it got a mail
pub fn internal_date(s: &str) -> Option<i64> {
    let s = s.trim().replacen('-', " ", 2);
    mail_parser::DateTime::parse_rfc822(&s).map(|d| d.to_timestamp())
}

/// "120 KB"
pub fn human(part: &Part) -> String {
    let n = if part.encoding == "base64" {
        part.size * 3 / 4
    } else {
        part.size
    };
    match n {
        0..=999 => format!("{n}\u{a0}B"),
        1_000..=999_499 => format!("{}\u{a0}KB", (n + 500) / 1000),
        _ => format!("{:.1}\u{a0}MB", n as f64 / 1e6).replace('.', ","),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads() {
        let h = Head::read(
            b"From: =?UTF-8?B?VG9rbyDimIU=?= <promo@toko.id>\r\nTo: dedy@contoh.id, \"B, C\" <b@c.id>\r\n\
              Subject: Re: =?utf-8?q?Penawaran_=E2=82=AC5?=\r\n baru\r\nMessage-ID: <a1@toko.id>\r\n\
              References: <r1@x> <r2@x>\r\nIn-Reply-To: <r2@x>\r\nList-Unsubscribe: <https://x>\r\n\
              Date: Thu, 24 Dec 2026 10:00:00 +0700\r\n\r\n",
        );
        assert_eq!(h.from, ("Toko ★".into(), "promo@toko.id".into()));
        assert_eq!(h.to[1], ("B, C".into(), "b@c.id".into()));
        assert_eq!(h.subject, "Re: Penawaran €5 baru");
        assert_eq!((h.id.as_str(), h.refs.len()), ("a1@toko.id", 2));
        assert!(h.bulk && h.answer);
        assert_eq!(h.date, 1798081200);
        assert_eq!(h.answer_to()[0].1, "promo@toko.id");
        assert_eq!(Head::read(b"").from.1, "");
        assert!(!Head::read(b"From: a@b.id\r\nSubject: kode 123\r\n\r\n").bulk);
    }

    #[test]
    fn topics() {
        assert_eq!(
            topic("Re: Fwd: RE[2]: Bls: Rapat: besok"),
            ("Rapat: besok", true)
        );
        assert_eq!(topic("Rapat"), ("Rapat", false));
        assert_eq!(topic("Re:"), ("", false));
    }

    #[test]
    fn dates_and_names() {
        assert_eq!(
            internal_date("24-Dec-2026 10:00:00 +0700"),
            Some(1798081200)
        );
        assert_eq!(
            internal_date(" 4-Dec-2026 10:00:00 +0000"),
            Some(1796378400)
        );
        assert_eq!(file_name("../a/b:c?.pdf"), "_a_b_c_.pdf");
        assert_eq!(file_name(&format!("{}.xlsx", "x".repeat(200))).len(), 105);
    }

    #[test]
    fn parts() {
        let s = |t: &str| V::Str(t.as_bytes().to_vec());
        let leaf = |a: &str, b: &str, p: V, cid: V, enc: &str, n: &str, d: V| {
            let mut l = vec![s(a), s(b), p, cid, V::Nil, s(enc), V::Atom(n.into())];
            if a == "TEXT" {
                l.push(V::Atom("3".into()));
            }
            l.extend([V::Nil, d, V::Nil]);
            V::List(l)
        };
        let cs = V::List(vec![s("CHARSET"), s("iso-8859-1")]);
        let file = |k: &str, v: &str| V::List(vec![s("ATTACHMENT"), V::List(vec![s(k), s(v)])]);
        let alt = V::List(vec![
            leaf("TEXT", "PLAIN", cs.clone(), V::Nil, "7BIT", "10", V::Nil),
            leaf("TEXT", "HTML", cs, V::Nil, "QUOTED-PRINTABLE", "20", V::Nil),
            s("ALTERNATIVE"),
        ]);
        let rel = V::List(vec![
            alt,
            leaf(
                "IMAGE",
                "PNG",
                V::Nil,
                s("<logo@x>"),
                "BASE64",
                "400",
                V::Nil,
            ),
            s("RELATED"),
        ]);
        let all = V::List(vec![
            rel,
            leaf(
                "APPLICATION",
                "PDF",
                V::Nil,
                V::Nil,
                "BASE64",
                "160000",
                file("FILENAME*", "utf-8''Tagihan%20%E2%98%85.pdf"),
            ),
            leaf(
                "APPLICATION",
                "PDF",
                V::Nil,
                V::Nil,
                "BASE64",
                "1",
                file("FILENAME", "=?UTF-8?B?4piF?=.pdf"),
            ),
            s("MIXED"),
        ]);
        let c = Content::read(Some(&all));
        assert_eq!(c.body()[0].section, "1.1.2");
        assert_eq!(c.body()[0].charset, "iso-8859-1");
        assert_eq!(
            (c.inline[0].section.as_str(), c.inline[0].cid.as_str()),
            ("1.2", "logo@x")
        );
        assert_eq!(
            (c.files[0].section.as_str(), c.files[0].name.as_str()),
            ("2", "Tagihan ★.pdf")
        );
        assert_eq!(c.files[1].name, "★.pdf");
        assert_eq!(human(&c.files[0]), "120\u{a0}KB");
        let one = leaf("TEXT", "PLAIN", V::Nil, V::Nil, "BASE64", "8", V::Nil);
        let c = Content::read(Some(&one));
        assert_eq!(c.body()[0].section, "1");
        assert!(Content::read(None).body().is_empty());
    }

    #[test]
    fn decoding() {
        let mut p = Part {
            mime: "text/plain".into(),
            charset: "iso-8859-1".into(),
            encoding: "quoted-printable".into(),
            ..Default::default()
        };
        assert_eq!(text_of(&p, b"caf=E9 =\r\nya"), "café ya");
        p.charset = "gb2312".into();
        p.encoding = "base64".into();
        assert_eq!(text_of(&p, b"xOO6ww=="), "你好");
        p.mime = "image/png".into();
        assert_eq!(file_of(&p, b"AAEC\r\n/w==\r\n".to_vec()), [0, 1, 2, 255]);
        use base64::Engine;
        for n in 0..50u8 {
            let b: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37)).collect();
            let s = base64::engine::general_purpose::STANDARD.encode(&b);
            let s = s
                .as_bytes()
                .chunks(8)
                .collect::<Vec<_>>()
                .join(&b"\r\n"[..]);
            assert_eq!(file_of(&p, s), b);
        }
        p.encoding = "quoted-printable".into();
        assert_eq!(file_of(&p, b"a=00=FF=\r\nb".to_vec()), b"a\x00\xffb");
        p.encoding = "7bit".into();
        assert_eq!(file_of(&p, b"abc".to_vec()), b"abc");
    }
}
