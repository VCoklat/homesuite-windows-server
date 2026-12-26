//! A mail as chat text: short lines of plain text, each with its HTML (bold, italic and links only).
//! What a reader of the mail does not see is left out (styles, hidden previews, padding), and so are
//! the older mails quoted below an answer: they are in the chat already.
use std::sync::OnceLock;

use mail_parser::add_html_token;
use regex_lite::Regex;

#[derive(Default, Debug, Clone)]
pub struct Line {
    pub plain: String,
    pub html: String,
}

#[derive(Default, Debug)]
pub struct Text {
    pub lines: Vec<Line>,
    /// something was left out
    pub cut: bool,
}

/// past this much HTML, links are written as text only (an event holds 64 KB)
const MAX_HTML: usize = 24 << 10;

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// characters that show nothing; mails use long runs of them to push text out of the preview
fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180e}' | '\u{200b}' | '\u{200c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}')
        || (c.is_control() && !c.is_whitespace())
}

/// "https://toko.id/a/very/long…" as "toko.id/…"
fn short_url(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.strip_prefix("www.").unwrap_or(host);
    format!("{host}/…")
}

fn web(url: &str) -> bool {
    let l = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

#[derive(Default)]
struct Out {
    lines: Vec<Line>,
    now: Line,
    /// line breaks owed before the next text: 1 a new line, 2 an empty one between
    breaks: u8,
    space: bool,
    bullet: bool,
    bold: u32,
    italic: u32,
    links: Vec<String>,
    /// the tags open in now.html, as they were opened
    open: (Option<String>, bool, bool),
    chars: usize,
    max: usize,
    html: usize,
    full: bool,
}

impl Out {
    fn started(&self) -> bool {
        !self.lines.is_empty() || !self.now.plain.is_empty()
    }

    fn close_tags(&mut self) {
        let (link, bold, italic) = std::mem::take(&mut self.open);
        if italic {
            self.now.html.push_str("</i>");
        }
        if bold {
            self.now.html.push_str("</b>");
        }
        if link.is_some() {
            self.now.html.push_str("</a>");
        }
    }

    fn end_line(&mut self) {
        self.close_tags();
        self.html += self.now.html.len();
        self.lines.push(std::mem::take(&mut self.now));
        self.space = false;
    }

    fn brk(&mut self, n: u8) {
        self.breaks = self.breaks.max(n);
    }

    fn br(&mut self) {
        self.breaks = (self.breaks + 1).min(2);
    }

    /// the tags the next word needs
    fn tags(&mut self, link: Option<String>) {
        let want = (link, self.bold > 0, self.italic > 0);
        if want == self.open {
            return;
        }
        self.close_tags();
        if let Some(l) = &want.0 {
            self.now
                .html
                .push_str(&format!("<a href=\"{}\">", escape(l)));
        }
        if want.1 {
            self.now.html.push_str("<b>");
        }
        if want.2 {
            self.now.html.push_str("<i>");
        }
        self.open = want;
    }

    fn word(&mut self, w: &str) {
        if self.breaks > 0 {
            if self.started() {
                self.end_line();
                if self.breaks == 2 {
                    self.lines.push(Line::default());
                }
            }
            self.breaks = 0;
        }
        if self.now.plain.is_empty() {
            self.space = false;
            if std::mem::take(&mut self.bullet) {
                self.now.plain.push_str("• ");
                self.now.html.push_str("• ");
            }
        }
        let room = self.html + self.now.html.len() < MAX_HTML;
        let mut shown = std::borrow::Cow::Borrowed(w);
        let mut link = self.links.last().filter(|_| room).cloned();
        if web(w) && w.len() > 48 {
            shown = short_url(w).into();
            if link.is_none() && room {
                link = Some(w.to_string());
            }
        }
        // the space goes inside a link or bold text that goes on, outside one that begins or ends
        let same = self.open == (link.clone(), self.bold > 0, self.italic > 0);
        if self.space && !same {
            self.close_tags();
        }
        if self.space {
            self.now.plain.push(' ');
            self.now.html.push(' ');
            self.space = false;
        }
        self.tags(link);
        self.now.plain.push_str(&shown);
        self.now.html.push_str(&escape(&shown));
        self.chars += shown.chars().count() + 1;
    }

    fn text(&mut self, s: &str) {
        let mut word = String::new();
        let mut before = ' ';
        for c in s.chars() {
            if self.full {
                return;
            }
            if c.is_whitespace() || c == '\u{2800}' {
                if !word.is_empty() {
                    self.word(&word);
                    word.clear();
                }
                self.space = true;
                if self.chars >= self.max {
                    self.full = true;
                }
            } else if invisible(c) || (c == '\u{200d}' && before.is_whitespace()) {
                continue;
            } else {
                word.push(c);
            }
            before = c;
        }
        if !word.is_empty() {
            self.word(&word);
        }
    }

    fn finish(mut self) -> Text {
        if self.full {
            self.now.plain.push('…');
            self.close_tags();
            self.now.html.push('…');
        }
        if !self.now.plain.is_empty() {
            self.end_line();
        }
        Text {
            lines: self.lines,
            cut: self.full,
        }
    }
}

// ------------------------------------------------------------------------------------- HTML
struct Tag<'a> {
    name: String,
    close: bool,
    attrs: Vec<(String, std::borrow::Cow<'a, str>)>,
}

impl Tag<'_> {
    fn attr(&self, k: &str) -> &str {
        self.attrs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_ref())
            .unwrap_or("")
    }

    fn hidden(&self) -> bool {
        if self.attrs.iter().any(|(k, _)| k == "hidden") {
            return true;
        }
        let style: String = self
            .attr("style")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        style.split(';').any(|d| {
            let d = d.trim_end_matches("!important");
            matches!(
                d,
                "display:none"
                    | "visibility:hidden"
                    | "mso-hide:all"
                    | "opacity:0"
                    | "font-size:0"
                    | "font-size:0px"
                    | "max-height:0"
                    | "max-height:0px"
            )
        }) && !style.contains("display:block")
    }

    /// the start of the older mail below an answer: Some(true) when all that follows belongs to it
    fn quote(&self) -> Option<bool> {
        let (class, id) = (self.attr("class"), self.attr("id"));
        let style = self.attr("style").to_ascii_lowercase();
        if ["divRplyFwdMsg", "appendonsend", "OLK_SRC_BODY_SECTION"]
            .iter()
            .any(|x| id.contains(x))
            || (style.contains("border-top:solid #e1e1e1")
                || style.contains("border-top:solid #b5c4df"))
        {
            return Some(true);
        }
        let quoted = [
            "gmail_quote",
            "yahoo_quoted",
            "protonmail_quote",
            "zmail_extra",
            "moz-cite-prefix",
        ]
        .iter()
        .any(|x| class.split_whitespace().any(|c| c.starts_with(x)))
            || (self.name == "blockquote" && self.attr("type") == "cite");
        quoted.then_some(false)
    }
}

/// the text with its entities (&amp;, &#233;) decoded
pub(crate) fn decode(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('&') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest
            .bytes()
            .take(34)
            .skip(1)
            .position(|b| !(b.is_ascii_alphanumeric() || b == b'#'))
            .map(|n| n + 1)
            .filter(|&n| n > 1 && rest.as_bytes()[n] == b';');
        match end {
            Some(n) => {
                add_html_token(&mut out, rest[..=n].as_bytes(), false);
                rest = &rest[n + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.into()
}

/// reads the tag at the start of `s` ("<a href=...>"); its length too
fn tag(s: &str) -> Option<(Tag<'_>, usize)> {
    let b = s.as_bytes();
    let mut i = 1;
    let close = b.get(1) == Some(&b'/');
    if close {
        i += 1;
    }
    if !b.get(i)?.is_ascii_alphabetic() {
        return None;
    }
    let from = i;
    while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'>' | b'/') {
        i += 1;
    }
    let mut t = Tag {
        name: s[from..i].to_ascii_lowercase(),
        close,
        attrs: vec![],
    };
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        if i >= b.len() {
            return Some((t, b.len()));
        }
        if b[i] == b'>' {
            return Some((t, i + 1));
        }
        let from = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'>' | b'=' | b'/') {
            i += 1;
        }
        let mut name = s[from..i].to_ascii_lowercase();
        if i == from {
            // a stray "="
            i += 1;
            name.clear();
        }
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = "";
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q @ (b'"' | b'\'')) => {
                    let from = i + 1;
                    let len = b[from..].iter().position(|&x| x == q);
                    let end = len.map(|n| from + n).unwrap_or(b.len());
                    value = &s[from..end];
                    i = (end + 1).min(b.len());
                }
                _ => {
                    let from = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    value = &s[from..i];
                }
            }
        }
        if !name.is_empty() && t.attrs.len() < 60 {
            t.attrs.push((name, decode(value)));
        }
    }
}

/// where `word` is (a tag's name, in any case) from `from` on
fn find_close(s: &str, from: usize, name: &str) -> usize {
    let b = s.as_bytes();
    let mut i = from;
    while let Some(n) = b[i..].iter().position(|&x| x == b'<') {
        i += n;
        let at = i + 2;
        if b.get(i + 1) == Some(&b'/')
            && b.get(at..at + name.len())
                .is_some_and(|x| x.eq_ignore_ascii_case(name.as_bytes()))
        {
            return i;
        }
        i += 1;
    }
    b.len()
}

#[derive(Default)]
struct Open {
    name: String,
    mute: bool,
    bold: bool,
    italic: bool,
    link: bool,
}

pub fn from_html(src: &str, max: usize, keep_quotes: bool) -> Text {
    let mut o = Out {
        max,
        ..Default::default()
    };
    let mut stack: Vec<Open> = vec![];
    let mut mute = 0u32;
    let mut quotes = false;
    let mut alts: Vec<String> = vec![];
    let mut i = 0;
    while i < src.len() && !o.full {
        let rest = &src[i..];
        if !rest.starts_with('<') {
            let n = rest.find('<').unwrap_or(rest.len());
            if mute == 0 {
                o.text(&decode(&rest[..n]));
            }
            i += n;
            continue;
        }
        if rest.starts_with("<!--") {
            i += rest.find("-->").map(|n| n + 3).unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            i += rest.find('>').map(|n| n + 1).unwrap_or(rest.len());
            continue;
        }
        let Some((t, n)) = tag(rest) else {
            if mute == 0 {
                o.text("<");
            }
            i += 1;
            continue;
        };
        i += n;
        let name = t.name.as_str();
        if !t.close
            && matches!(
                name,
                "script" | "style" | "title" | "template" | "noscript" | "svg"
            )
        {
            i = find_close(src, i, name);
            continue;
        }
        match name {
            "br" => {
                if mute == 0 {
                    o.br();
                }
                continue;
            }
            "hr" => {
                o.brk(2);
                continue;
            }
            "img" => {
                let alt = t.attr("alt").trim();
                let tiny = ["width", "height"]
                    .iter()
                    .any(|k| matches!(t.attr(k).trim_end_matches("px"), "0" | "1" | "2"));
                if mute == 0 && alt.chars().count() > 2 && !tiny && alts.len() < 20 {
                    alts.push(alt.to_string());
                }
                continue;
            }
            "meta" | "link" | "base" | "input" | "col" | "area" | "wbr" | "source" | "embed"
            | "param" | "track" => continue,
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "blockquote" | "pre"
            | "table" => o.brk(2),
            "div" | "tr" | "li" | "section" | "article" | "header" | "footer" | "center" | "dl"
            | "dt" | "dd" | "address" | "main" | "caption" | "figure" | "form" | "body" => o.brk(1),
            "td" | "th" => o.space = true,
            _ => {}
        }
        if t.close {
            if let Some(at) = stack.iter().rposition(|x| x.name == name) {
                for x in stack.drain(at..) {
                    mute -= x.mute as u32;
                    o.bold -= x.bold as u32;
                    o.italic -= x.italic as u32;
                    if x.link {
                        o.links.pop();
                    }
                }
            }
            continue;
        }
        let mut x = Open {
            name: t.name.clone(),
            mute: t.hidden(),
            ..Default::default()
        };
        if !keep_quotes && o.started() {
            match t.quote() {
                Some(true) => {
                    quotes = true;
                    break;
                }
                Some(false) => {
                    quotes = true;
                    x.mute = true;
                }
                None => {}
            }
        }
        match name {
            "b" | "strong" | "h1" | "h2" | "h3" | "h4" => x.bold = true,
            "i" | "em" => x.italic = true,
            "li" => o.bullet = true,
            "a" => {
                let href = t.attr("href").trim();
                let l = href.get(..7).unwrap_or(href).to_ascii_lowercase();
                if web(href) || l == "mailto:" || l.starts_with("tel:") {
                    x.link = true;
                    o.links.push(href.to_string());
                }
            }
            _ => {}
        }
        mute += x.mute as u32;
        o.bold += x.bold as u32;
        o.italic += x.italic as u32;
        if stack.len() < 5000 {
            stack.push(x);
        }
    }
    // a mail made of pictures: what they are said to show
    if o.chars < 25 && !o.full {
        for a in alts {
            o.brk(1);
            o.text(&a);
        }
    }
    let mut t = o.finish();
    t.cut |= quotes;
    if !keep_quotes {
        t.unquote();
    }
    t
}

// ------------------------------------------------------------------------------------- plain text
/// true when the break after `a` is only there because the next word did not fit (mails are often
/// wrapped at 72 to 78 characters)
fn wrapped(a: &str, b: &str) -> bool {
    let n = a.chars().count();
    let first = b.split_whitespace().next().unwrap_or("");
    n <= 80
        && n + 1 + first.chars().count() > 71
        && !first.is_empty()
        && !b.starts_with([' ', '\t', '>', '-', '*', '•', '|', '#'])
        && !a.starts_with(['>', '|'])
        && !a.contains("  ")
        && !(first.ends_with(['.', ')']) && first.starts_with(|c: char| c.is_ascii_digit()))
}

pub fn from_plain(src: &str, max: usize, keep_quotes: bool) -> Text {
    let mut o = Out {
        max,
        ..Default::default()
    };
    let mut quotes = false;
    let lines: Vec<&str> = src.lines().map(|l| l.trim_end()).collect();
    for (i, l) in lines.iter().enumerate() {
        if o.full {
            break;
        }
        if l.trim().is_empty() {
            o.brk(2);
            continue;
        }
        if l.starts_with('>') && !keep_quotes {
            quotes = true;
            continue;
        }
        o.text(l);
        match lines.get(i + 1) {
            Some(next) if wrapped(l, next) => o.space = true,
            _ => o.brk(1),
        }
    }
    let mut t = o.finish();
    t.cut |= quotes;
    if !keep_quotes {
        t.unquote();
    }
    t
}

impl Text {
    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|l| l.plain.trim().is_empty())
    }

    /// cuts at the line that introduces an older mail ("On ... wrote:", "-----Original Message-----"),
    /// and drops "Sent from my iPhone"
    fn unquote(&mut self) {
        static RE: OnceLock<(Regex, Regex, Regex, Regex, Regex)> = OnceLock::new();
        let (bar, wrote, from, field, sent) = RE.get_or_init(|| {
            let re = |s: &str| Regex::new(s).unwrap();
            (
                re(r"(?i)^[-_]{2,}\s*(original message|original appointment|forwarded message|pesan asli|pesan terusan|pesan yang diteruskan|pesan diteruskan)\s*[-_]{2,}$"),
                re(r"^(On|Pada)\s.{6,300}?(wrote|menulis)\s*:"),
                re(r"^\*?(From|Dari)\s?\*?:\*?\s.+"),
                re(r"^\*?(Sent|Date|To|Subject|Dikirim|Tanggal|Kepada|Untuk|Subjek|Perihal)\s?\*?:"),
                re(r"^(Sent from|Dikirim dari|Terkirim dari|Get Outlook|Dapatkan Outlook)\b.{0,70}$"),
            )
        });
        let text = |i: usize| self.lines.get(i).map(|l| l.plain.trim()).unwrap_or("");
        let started = |i: usize| (0..i).any(|n| !text(n).is_empty());
        let at = (0..self.lines.len()).find(|&i| {
            let l = text(i);
            started(i)
                && (bar.is_match(l)
                    || ((l.starts_with("On ") || l.starts_with("Pada "))
                        && wrote.is_match(&format!("{l} {} {}", text(i + 1), text(i + 2))))
                    || (from.is_match(l)
                        && (1..5).filter(|n| field.is_match(text(i + n))).count() > 1))
        });
        if let Some(at) = at {
            self.lines.truncate(at);
            self.cut = true;
        }
        while let Some(l) = self.lines.last() {
            let l = l.plain.trim();
            if !l.is_empty() && !(sent.is_match(l) && self.lines.len() > 1) {
                break;
            }
            self.lines.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(s: &str) -> (String, String) {
        both(from_html(s, 2000, false))
    }

    fn both(t: Text) -> (String, String) {
        let j = |f: fn(&Line) -> &str| t.lines.iter().map(f).collect::<Vec<_>>().join("\n");
        (j(|l| &l.plain), j(|l| &l.html))
    }

    #[test]
    fn a_shop_mail() {
        let (p, h) = html(
            r#"<!DOCTYPE html><html><head><title>x</title><style>p{color:red}</style></head><body>
            <!--[if mso]><p>Outlook</p><![endif]-->
            <div style="display: none; max-height:0px">Pratinjau tersembunyi &zwnj;&nbsp;&zwnj;</div>
            <span style="font-size:0px">&#847; &#847;</span><img src="t.gif" width="1" height="1" alt="pixel">
            <table><tr><td><h1>Pesanan   Anda</h1></td></tr><tr><td>Total</td><td><b>Rp&nbsp;25.000</b></td></tr></table>
            <p>Klik <a href="https://toko.id/v?a=1&amp;b=2">di sini</a> ya, <em>segera</em>.</p>
            <ul><li>Satu<li>Dua</ul></body></html>"#,
        );
        assert_eq!(
            p,
            "Pesanan Anda\n\nTotal Rp 25.000\n\nKlik di sini ya, segera.\n\n• Satu\n• Dua"
        );
        assert_eq!(h, "<b>Pesanan Anda</b>\n\nTotal <b>Rp 25.000</b>\n\nKlik <a href=\"https://toko.id/v?a=1&amp;b=2\">di sini</a> ya, <i>segera</i>.\n\n• Satu\n• Dua");
    }

    #[test]
    fn answers_lose_the_older_mail() {
        let (p, _) = html(
            r#"<div dir="ltr">Baik, saya setuju.<div><br></div><div>Budi</div></div><br>
            <div class="gmail_quote gmail_quote_container"><div class="gmail_attr">Pada tanggal Kam, 12 Des 2026 menulis:<br></div><blockquote>lama</blockquote></div>"#,
        );
        assert_eq!(p, "Baik, saya setuju.\n\nBudi");
        let (p, _) = html(
            "<p>Oke</p><div style='border:none;border-top:solid #E1E1E1 1.0pt'><p><b>From:</b> A</p></div><p>lama</p>",
        );
        assert_eq!(p, "Oke");
        let (p, _) = html("Siap<br><br>On Thu, 12 Dec 2026 at 10:23,<br>Budi &lt;b@c.id&gt; wrote:<br><blockquote type=\"cite\">lama</blockquote>");
        assert_eq!(p, "Siap");
        // a mail that only passes another on keeps it
        let (p, _) = html(r#"<div class="gmail_quote">Isi terusan</div>"#);
        assert_eq!(p, "Isi terusan");
        assert!(both(from_html(
            "Lihat ini<div class=gmail_quote>Isi</div>",
            99,
            true
        ))
        .0
        .contains("Isi"));
    }

    #[test]
    fn plain_text() {
        let (p, h) = both(from_plain(
            "Halo,\r\n\r\nini kalimat panjang yang dibungkus oleh program surat pada kolom ke tujuh\r\npuluh dua lalu lanjut.\r\n- satu\r\n- dua <b>\r\n\r\nPada Kam, 12 Des 2026 pukul 10.23 Budi <budi@contoh.id> menulis:\r\n> lama\r\n",
            2000,
            false,
        ));
        assert_eq!(p, "Halo,\n\nini kalimat panjang yang dibungkus oleh program surat pada kolom ke tujuh puluh dua lalu lanjut.\n- satu\n- dua <b>");
        assert!(h.ends_with("- dua &lt;b&gt;"));
        let (p, _) = both(from_plain(
            "Ok\n\nFrom: Budi\nSent: Kamis\nTo: Dedy\nSubject: X\n\nlama",
            99,
            false,
        ));
        assert_eq!(p, "Ok");
        let (p, _) = both(from_plain(
            "Besok jam 9.\n\nDikirim dari iPhone saya",
            99,
            false,
        ));
        assert_eq!(p, "Besok jam 9.");
        // not an older mail: a list of facts
        let (p, _) = both(from_plain("Jadwal\nDari: Jakarta\nNaik kereta", 99, false));
        assert_eq!(p, "Jadwal\nDari: Jakarta\nNaik kereta");
    }

    #[test]
    fn long_links_and_long_mails() {
        let url = format!("https://www.contoh.id/{}", "x".repeat(80));
        let (p, h) = both(from_plain(&format!("Buka {url} ya"), 999, false));
        assert_eq!(p, "Buka contoh.id/… ya");
        assert_eq!(h, format!("Buka <a href=\"{url}\">contoh.id/…</a> ya"));
        let t = from_plain(&"kata ".repeat(500), 100, false);
        assert!(t.cut);
        assert!(t.lines[0].plain.ends_with("…") && t.lines[0].plain.chars().count() < 110);
        let t = from_html(&format!("<b>{}</b>", "kata ".repeat(500)), 100, false);
        assert!(t.lines[0].html.ends_with("</b>…"), "{}", t.lines[0].html);
    }

    #[test]
    fn pictures_only_and_nonsense() {
        let (p, _) =
            html(r#"<a href="https://x.id"><img src=a.jpg alt="Diskon 50% hari ini"></a>"#);
        assert_eq!(p, "Diskon 50% hari ini");
        for s in [
            "<",
            "<a",
            "<a href",
            "<a href=",
            "<a href='x",
            "</",
            "<!--",
            "&",
            "&#",
            "&#xZZ;",
            "<b><i></b>x</i>",
            "a < b",
            "<=>",
            "é<é é=é>é",
            "&éé;",
            "<a =x>",
        ] {
            let _ = from_html(s, 100, false);
            let _ = from_plain(s, 100, false);
        }
        assert_eq!(
            html("a &lt; b &amp;&amp; c &copy; &tidakada; &#8364;5").0,
            "a < b && c © &tidakada; €5"
        );
    }
}
