//! Documents: what is written in a file that someone sent, and files made from Markdown, the form in which models write.
//! Word, Excel and PowerPoint files are zips with XML in them; a PDF is made with the fonts every reader has.
use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;

// ------------------------------------------------------------------------------------------- Markdown
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Head(u8, String),
    Para(String),
    Item {
        level: u8,
        number: Option<u32>,
        text: String,
    },
    Table(Vec<Vec<String>>),
    Code(String),
    Quote(String),
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

pub fn blocks(md: &str) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    let mut para: Vec<&str> = vec![];
    let lines: Vec<&str> = md.lines().collect();
    let cells = |l: &str| -> Vec<String> {
        l.trim()
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect()
    };
    let line_of_table = |l: &str| l.trim().starts_with('|') && l.trim().len() > 1;
    let between = |l: &str| {
        line_of_table(l)
            && l.contains('-')
            && l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
    };
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim();
        let mut flush = |out: &mut Vec<Block>| {
            if !para.is_empty() {
                out.push(Block::Para(para.join("\n")));
                para.clear();
            }
        };
        if let Some(rest) = t.strip_prefix("```") {
            let _ = rest;
            flush(&mut out);
            let mut code = vec![];
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code.push(lines[i]);
                i += 1;
            }
            out.push(Block::Code(code.join("\n")));
        } else if t.is_empty() {
            flush(&mut out);
        } else if t.starts_with('#')
            && t.trim_start_matches('#').starts_with(' ')
            && t.len() - t.trim_start_matches('#').len() <= 6
        {
            flush(&mut out);
            let n = t.len() - t.trim_start_matches('#').len();
            out.push(Block::Head(
                n as u8,
                t[n..].trim().trim_end_matches('#').trim().to_string(),
            ));
        } else if t.len() >= 3
            && (t.chars().all(|c| c == '-')
                || t.chars().all(|c| c == '*')
                || t.chars().all(|c| c == '_'))
        {
            flush(&mut out);
            out.push(Block::Rule);
        } else if line_of_table(l) {
            flush(&mut out);
            let mut rows = vec![];
            while i < lines.len() && line_of_table(lines[i]) {
                if !between(lines[i]) {
                    rows.push(cells(lines[i]));
                }
                i += 1;
            }
            let w = rows.iter().map(Vec::len).max().unwrap_or(0);
            for r in &mut rows {
                r.resize(w, String::new());
            }
            out.push(Block::Table(rows));
            continue;
        } else if let Some((number, text)) = item(t) {
            flush(&mut out);
            let level = ((l.len() - l.trim_start().len())
                + l.chars().take_while(|c| *c == '\t').count() * 3)
                / 2;
            out.push(Block::Item {
                level: level.min(4) as u8,
                number,
                text: text.to_string(),
            });
        } else if let Some(q) = t.strip_prefix('>') {
            flush(&mut out);
            match out.last_mut() {
                Some(Block::Quote(s)) => {
                    s.push('\n');
                    s.push_str(q.trim());
                }
                _ => out.push(Block::Quote(q.trim().into())),
            }
        } else if let (true, Some(Block::Item { text, .. })) =
            (para.is_empty() && l.starts_with("  "), out.last_mut())
        {
            // an item goes on in the next line
            text.push(' ');
            text.push_str(t);
        } else {
            para.push(t);
        }
        i += 1;
    }
    if !para.is_empty() {
        out.push(Block::Para(para.join("\n")));
    }
    out
}

fn item(t: &str) -> Option<(Option<u32>, &str)> {
    for b in ["- ", "* ", "+ ", "• ", "– "] {
        if let Some(r) = t.strip_prefix(b) {
            return Some((None, r.trim()));
        }
    }
    let n = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let r = t.get(n..)?;
    (n > 0 && n < 4 && (r.starts_with(". ") || r.starts_with(") ")))
        .then(|| (t[..n].parse().ok(), r[2..].trim()))
}

pub fn runs(s: &str) -> Vec<Run> {
    let c: Vec<char> = s.chars().collect();
    let mut out: Vec<Run> = vec![];
    let mut now = Run::default();
    let mut i = 0;
    let at = |i: usize| c.get(i).copied().unwrap_or(' ');
    let push = |now: &mut Run, out: &mut Vec<Run>| {
        if !now.text.is_empty() {
            out.push(now.clone());
            now.text.clear();
        }
    };
    let find = |from: usize, what: &str| -> Option<usize> {
        let w: Vec<char> = what.chars().collect();
        (from..c.len().saturating_sub(w.len() - 1)).find(|j| c[*j..*j + w.len()] == w[..])
    };
    while i < c.len() {
        match c[i] {
            '\\' if at(i + 1).is_ascii_punctuation() => {
                now.text.push(at(i + 1));
                i += 2;
                continue;
            }
            '`' => {
                if let Some(j) = find(i + 1, "`") {
                    push(&mut now, &mut out);
                    out.push(Run {
                        text: c[i + 1..j].iter().collect(),
                        code: true,
                        ..now.clone()
                    });
                    i = j + 1;
                    continue;
                }
            }
            '*' | '_' if at(i + 1) == c[i] => {
                let two: String = [c[i], c[i]].iter().collect();
                if now.bold || find(i + 2, &two).is_some() && at(i + 2) != ' ' {
                    push(&mut now, &mut out);
                    now.bold = !now.bold;
                    i += 2;
                    continue;
                }
            }
            '*' | '_' => {
                // not inside a word (nama_file), and not a lonely star
                let word = |x: char| x.is_alphanumeric();
                let inside = c[i] == '_' && i > 0 && word(at(i - 1)) && word(at(i + 1));
                let opens = !now.italic
                    && at(i + 1) != ' '
                    && find(i + 1, &c[i].to_string()).is_some_and(|j| j > i + 1 && c[j - 1] != ' ');
                if !inside && (now.italic || opens) {
                    push(&mut now, &mut out);
                    now.italic = !now.italic;
                    i += 1;
                    continue;
                }
            }
            '[' => {
                if let Some(j) = find(i + 1, "](") {
                    if let Some(k) = find(j + 2, ")") {
                        let url: String = c[j + 2..k].iter().collect();
                        let text: String = c[i + 1..j].iter().collect();
                        if !text.contains('[') && !url.contains(' ') {
                            push(&mut now, &mut out);
                            out.push(Run {
                                text,
                                link: Some(url),
                                ..now.clone()
                            });
                            i = k + 1;
                            continue;
                        }
                    }
                }
            }
            'h' if s_at(&c, i, "https://") || s_at(&c, i, "http://") => {
                let mut j = i;
                while j < c.len() && !c[j].is_whitespace() && !matches!(c[j], '<' | '>' | '"' | '|')
                {
                    j += 1;
                }
                while matches!(c[j - 1], '.' | ',' | ';' | ')' | '!' | '?' | '*' | '_') {
                    j -= 1;
                }
                let url: String = c[i..j].iter().collect();
                push(&mut now, &mut out);
                out.push(Run {
                    text: url.clone(),
                    link: Some(url),
                    ..now.clone()
                });
                i = j;
                continue;
            }
            _ => {}
        }
        now.text.push(c[i]);
        i += 1;
    }
    push(&mut now, &mut out);
    out
}

fn s_at(c: &[char], i: usize, w: &str) -> bool {
    w.chars().enumerate().all(|(k, x)| c.get(i + k) == Some(&x))
}

fn plain(s: &str) -> String {
    runs(s).into_iter().map(|r| r.text).collect()
}

fn x(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            // XML takes no other control characters
            c if (c as u32) < 32 && !matches!(c, '\n' | '\t') => {}
            c => o.push(c),
        }
    }
    o
}

/// for the chat
pub fn html(md: &str) -> String {
    let line = |s: &str| {
        let mut o = String::new();
        for r in runs(s) {
            let mut t = x(&r.text).replace('\n', "<br>");
            if r.code {
                t = format!("<code>{t}</code>");
            }
            if r.italic {
                t = format!("<em>{t}</em>");
            }
            if r.bold {
                t = format!("<strong>{t}</strong>");
            }
            if let Some(l) = r
                .link
                .filter(|l| l.starts_with("http") || l.starts_with("mailto:"))
            {
                t = format!("<a href=\"{}\">{t}</a>", x(&l));
            }
            o.push_str(&t);
        }
        o
    };
    let mut o = String::new();
    let mut open: Vec<&str> = vec![];
    for b in blocks(md) {
        let want = match &b {
            Block::Item { level, .. } => *level as usize + 1,
            _ => 0,
        };
        while open.len() > want {
            o.push_str(&format!("</{}>", open.pop().unwrap()));
        }
        match b {
            Block::Head(_, t) => {
                o.push_str(&format!("<p><strong>{}</strong></p>", line(&plain(&t))))
            }
            Block::Para(t) => o.push_str(&format!("<p>{}</p>", line(&t))),
            Block::Item { number, text, .. } => {
                while open.len() < want {
                    let l = if number.is_some() { "ol" } else { "ul" };
                    open.push(l);
                    match number {
                        Some(n) if n > 1 => o.push_str(&format!("<ol start=\"{n}\">")),
                        _ => o.push_str(&format!("<{l}>")),
                    }
                }
                o.push_str(&format!("<li>{}</li>", line(&text)));
            }
            Block::Table(rows) => {
                o.push_str("<table>");
                for (i, r) in rows.iter().enumerate() {
                    let c = if i == 0 { "th" } else { "td" };
                    o.push_str("<tr>");
                    for v in r {
                        o.push_str(&format!("<{c}>{}</{c}>", line(v)));
                    }
                    o.push_str("</tr>");
                }
                o.push_str("</table>");
            }
            Block::Code(t) => o.push_str(&format!("<pre><code>{}</code></pre>", x(&t))),
            Block::Quote(t) => o.push_str(&format!("<blockquote>{}</blockquote>", line(&t))),
            Block::Rule => o.push_str("<hr>"),
        }
    }
    while let Some(l) = open.pop() {
        o.push_str(&format!("</{l}>"));
    }
    // a single line needs no paragraph around it
    if o.matches("<p>").count() == 1 && o.starts_with("<p>") && o.ends_with("</p>") {
        o = o[3..o.len() - 4].to_string();
    }
    o
}

// ------------------------------------------------------------------------------------------- reading
/// what is written in a file, or why it cannot be read
pub fn read(name: &str, b: &[u8], most: usize) -> Result<String, String> {
    let ext = name
        .rsplit_once('.')
        .map_or(String::new(), |n| n.1.to_lowercase());
    let text = match ext.as_str() {
        "docx" | "docm" | "dotx" => word(b)?,
        "xlsx" | "xlsm" => sheets(b)?,
        "pptx" | "ppsx" | "pptm" => slides(b)?,
        "pdf" => pdf_text(b)?,
        "html" | "htm" => crate::email::plain_text(&String::from_utf8_lossy(b), most * 2),
        _ if b.iter().take(4000).filter(|c| **c == 0).count() == 0
            && std::str::from_utf8(&b[..b.len().min(4000)])
                .map_or_else(|e| e.valid_up_to() + 4 >= b.len().min(4000), |_| true) =>
        {
            String::from_utf8_lossy(b).into_owned()
        }
        "doc" | "xls" | "ppt" | "odt" | "ods" | "odp" | "rtf" => {
            return Err(format!("file .{ext} belum bisa saya baca; simpan sebagai .{}x atau PDF dulu (Office di HomeSuite bisa)", ext.trim_start_matches('o')))
        }
        _ => return Err("jenis file ini tidak bisa saya baca".into()),
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(
            "tidak ada tulisan di dalamnya (mungkin hasil pindaian; kirim sebagai foto)".into(),
        );
    }
    Ok(cut(text, most))
}

/// the beginning and the end of a long text, whole lines
pub fn cut(s: &str, most: usize) -> String {
    let n = s.chars().count();
    if n <= most {
        return s.to_string();
    }
    let head: String = s.chars().take(most * 4 / 5).collect();
    let tail: String = s.chars().skip(n - most / 5).collect();
    format!("{head}\n[... {} huruf dilewati ...]\n{tail}", n - most)
}

fn entry(b: &[u8], name: &str) -> Option<String> {
    let mut z = zip::ZipArchive::new(Cursor::new(b)).ok()?;
    let mut s = vec![];
    z.by_name(name)
        .ok()?
        .take(64 << 20)
        .read_to_end(&mut s)
        .ok()?;
    Some(String::from_utf8_lossy(&s).into_owned())
}

/// tags and text in turn: ("w:t", attributes, closing?, self-closing?) or text
fn walk(xml: &str, mut on: impl FnMut(Option<(&str, &str, bool)>, &str)) {
    let mut i = 0;
    while let Some(j) = xml[i..].find('<') {
        if j > 0 {
            on(None, &xml[i..i + j]);
        }
        let from = i + j + 1;
        let Some(k) = xml[from..].find('>') else {
            return;
        };
        let t = &xml[from..from + k];
        i = from + k + 1;
        if t.starts_with('?') || t.starts_with('!') {
            continue;
        }
        let (t, close) = match t.strip_prefix('/') {
            Some(t) => (t, true),
            None => (t, false),
        };
        let own = t.ends_with('/');
        let t = t.trim_end_matches('/');
        let (name, attrs) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
        on(Some((name, attrs, close)), "");
        if own {
            on(Some((name, "", true)), "");
        }
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", "\n")
        .replace("&amp;", "&")
}

fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let i = attrs.find(&format!("{name}=\""))? + name.len() + 2;
    attrs[i..].split('"').next()
}

fn word(b: &[u8]) -> Result<String, String> {
    let xml = entry(b, "word/document.xml").ok_or("ini bukan dokumen Word yang utuh")?;
    let mut out = String::new();
    let (mut text, mut cell) = (false, 0);
    walk(&xml, |tag, t| match tag {
        Some(("w:t", _, close)) => text = !close,
        Some(("w:tab", _, false)) => out.push('\t'),
        Some(("w:br", _, false)) => out.push('\n'),
        Some(("w:tc", _, close)) => {
            cell += if close { -1 } else { 1 };
            if close {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push_str(" | ");
            }
        }
        Some(("w:tr", _, true)) => out.push('\n'),
        Some(("w:p", _, true)) => out.push(if cell > 0 { ' ' } else { '\n' }),
        None if text => out.push_str(&unescape(t)),
        _ => {}
    });
    Ok(out)
}

fn slides(b: &[u8]) -> Result<String, String> {
    let mut out = String::new();
    for n in 1..400 {
        let Some(xml) = entry(b, &format!("ppt/slides/slide{n}.xml")) else {
            break;
        };
        out.push_str(&format!("[Slide {n}]\n"));
        let mut text = false;
        walk(&xml, |tag, t| match tag {
            Some(("a:t", _, close)) => text = !close,
            Some(("a:p", _, true)) => out.push('\n'),
            None if text => out.push_str(&unescape(t)),
            _ => {}
        });
    }
    if out.is_empty() {
        return Err("ini bukan presentasi yang utuh".into());
    }
    Ok(out)
}

fn sheets(b: &[u8]) -> Result<String, String> {
    let book = entry(b, "xl/workbook.xml").ok_or("ini bukan file Excel yang utuh")?;
    let mut names = vec![];
    walk(&book, |tag, _| {
        if let Some(("sheet", a, false)) = tag {
            names.push(unescape(attr(a, "name").unwrap_or("")));
        }
    });
    let mut shared: Vec<String> = vec![];
    if let Some(xml) = entry(b, "xl/sharedStrings.xml") {
        let mut text = false;
        walk(&xml, |tag, t| match tag {
            Some(("si", _, false)) => shared.push(String::new()),
            Some(("t", _, close)) => text = !close,
            None if text => {
                if let Some(s) = shared.last_mut() {
                    s.push_str(&unescape(t));
                }
            }
            _ => {}
        });
    }
    let mut out = String::new();
    for (i, name) in names.iter().enumerate() {
        let Some(xml) = entry(b, &format!("xl/worksheets/sheet{}.xml", i + 1)) else {
            continue;
        };
        out.push_str(&format!("[Lembar {name}]\n"));
        let (mut kind, mut value, mut formula) = (String::new(), String::new(), String::new());
        let (mut in_v, mut in_f) = (false, false);
        let mut row: Vec<String> = vec![];
        let mut col = 0usize;
        walk(&xml, |tag, t| match tag {
            Some(("row", _, false)) => row.clear(),
            Some(("row", _, true)) => {
                while row.last().is_some_and(|c| c.is_empty()) {
                    row.pop();
                }
                if !row.is_empty() {
                    out.push_str(&row.join(" | "));
                    out.push('\n');
                }
            }
            Some(("c", a, false)) => {
                kind = attr(a, "t").unwrap_or("").to_string();
                value.clear();
                formula.clear();
                col = attr(a, "r").map_or(row.len(), |r| {
                    r.bytes()
                        .take_while(|c| c.is_ascii_alphabetic())
                        .fold(0usize, |n, c| {
                            n * 26 + (c.to_ascii_uppercase() - b'A') as usize + 1
                        })
                        .saturating_sub(1)
                });
            }
            Some(("v" | "t", _, close)) => in_v = !close,
            Some(("f", _, close)) => in_f = !close,
            Some(("c", _, true)) => {
                let v = if kind == "s" {
                    value
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| shared.get(i).cloned())
                        .unwrap_or_default()
                } else {
                    value.clone()
                };
                let v = if formula.is_empty() {
                    v
                } else {
                    format!("{v} (={formula})")
                };
                while row.len() < col.min(200) {
                    row.push(String::new());
                }
                row.push(v.replace('\n', " "));
            }
            None if in_v => value.push_str(&unescape(t)),
            None if in_f => formula.push_str(&unescape(t)),
            _ => {}
        });
    }
    Ok(out)
}

fn pdf_text(b: &[u8]) -> Result<String, String> {
    // some files make the reader stumble: then it says so, and nothing else stops
    let b = b.to_vec();
    std::thread::Builder::new()
        .stack_size(32 << 20)
        .spawn(move || pdf_extract::extract_text_from_mem(&b).map_err(|e| e.to_string()))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "PDF ini tidak bisa dibaca".to_string())?
        .map_err(|e| format!("PDF ini tidak bisa dibaca ({e})"))
        .map(|t| {
            // it leaves many empty lines
            let mut out = String::new();
            let mut empty = 0;
            for l in t.lines() {
                if l.trim().is_empty() {
                    empty += 1;
                    continue;
                }
                if empty > 1 && !out.is_empty() {
                    out.push('\n');
                }
                empty = 0;
                out.push_str(l.trim_end());
                out.push('\n');
            }
            out
        })
}

// ------------------------------------------------------------------------------------------- writing
/// a file from Markdown: its name, its kind, and what is in it
pub fn make(kind: &str, name: &str, md: &str) -> Result<(String, &'static str, Vec<u8>), String> {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " .-_()".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    let safe = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    let safe = safe.trim_matches(['.', ' ']);
    let safe: String = if safe.is_empty() {
        "Dokumen".into()
    } else {
        safe.chars().take(80).collect()
    };
    let b = blocks(md);
    if b.is_empty() {
        return Err("isinya kosong".into());
    }
    let (ext, mime, bytes) = match kind {
        "word" => (
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            docx(&b)?,
        ),
        "excel" => (
            "xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            xlsx(&b, &safe)?,
        ),
        "ppt" => (
            "pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            pptx(&b)?,
        ),
        "pdf" => ("pdf", "application/pdf", pdf(&b, &safe)),
        _ => return Err(format!("jenis {kind} tidak ada")),
    };
    let safe = safe
        .strip_suffix(&format!(".{ext}"))
        .unwrap_or(&safe)
        .to_string();
    Ok((format!("{safe}.{ext}"), mime, bytes))
}

struct Pack(zip::ZipWriter<Cursor<Vec<u8>>>);

impl Pack {
    fn new() -> Pack {
        Pack(zip::ZipWriter::new(Cursor::new(vec![])))
    }

    fn add(&mut self, name: &str, body: &str) -> Result<(), String> {
        self.0
            .start_file(name, SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        self.0
            .write_all(
                format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{body}")
                    .as_bytes(),
            )
            .map_err(|e| e.to_string())
    }

    fn end(self) -> Result<Vec<u8>, String> {
        Ok(self.0.finish().map_err(|e| e.to_string())?.into_inner())
    }
}

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

fn rels(list: &[(String, &str, String, bool)]) -> String {
    let mut s = format!("<Relationships xmlns=\"{RELS}\">");
    for (id, kind, target, outside) in list {
        s.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{REL}/{kind}\" Target=\"{}\"{}/>",
            x(target),
            if *outside {
                " TargetMode=\"External\""
            } else {
                ""
            }
        ));
    }
    s + "</Relationships>"
}

fn docx(b: &[Block]) -> Result<Vec<u8>, String> {
    let mut links: Vec<(String, &str, String, bool)> = vec![
        ("rId1".into(), "styles", "styles.xml".into(), false),
        ("rId2".into(), "numbering", "numbering.xml".into(), false),
    ];
    let mut lists = 1;
    let mut body = String::new();
    let mut line = |s: &str, bold: bool| -> String {
        let mut o = String::new();
        for r in runs(s) {
            let mut p = String::new();
            if r.code {
                p.push_str("<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/>");
            }
            if r.bold || bold {
                p.push_str("<w:b/>");
            }
            if r.italic {
                p.push_str("<w:i/>");
            }
            if r.link.is_some() {
                p.push_str("<w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/>");
            }
            let mut t = String::new();
            for (i, part) in r.text.split('\n').enumerate() {
                if i > 0 {
                    t.push_str("<w:br/>");
                }
                t.push_str(&format!("<w:t xml:space=\"preserve\">{}</w:t>", x(part)));
            }
            let run = format!("<w:r><w:rPr>{p}</w:rPr>{t}</w:r>");
            match r.link {
                Some(l) => {
                    let id = format!("rId{}", links.len() + 1);
                    links.push((id.clone(), "hyperlink", l, true));
                    o.push_str(&format!("<w:hyperlink r:id=\"{id}\">{run}</w:hyperlink>"));
                }
                None => o.push_str(&run),
            }
        }
        o
    };
    let mut counting = false;
    for (i, block) in b.iter().enumerate() {
        match block {
            Block::Head(n, t) => {
                let style = if i == 0 && *n == 1 {
                    "Title".to_string()
                } else {
                    format!("Heading{}", (*n).min(3))
                };
                body.push_str(&format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>{}</w:p>",
                    line(t, false)
                ));
            }
            Block::Para(t) => body.push_str(&format!("<w:p>{}</w:p>", line(t, false))),
            Block::Quote(t) => body.push_str(&format!(
                "<w:p><w:pPr><w:pStyle w:val=\"Quote\"/></w:pPr>{}</w:p>",
                line(t, false)
            )),
            Block::Item {
                level,
                number,
                text,
            } => {
                if number.is_some() && !(counting && *number != Some(1)) && *level == 0 {
                    lists += 1; // counts from 1 again
                }
                let id = if number.is_some() { lists.max(2) } else { 1 };
                body.push_str(&format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"ListParagraph\"/><w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr></w:pPr>{}</w:p>",
                    line(text, false)
                ));
            }
            Block::Code(t) => {
                for l in t.lines() {
                    body.push_str(&format!(
                        "<w:p><w:pPr><w:pStyle w:val=\"Code\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                        x(l)
                    ));
                }
            }
            Block::Rule => body.push_str("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"BFBFBF\"/></w:pBdr></w:pPr></w:p>"),
            Block::Table(rows) => {
                let n = rows.first().map_or(1, Vec::len).max(1);
                let w = 9360 / n;
                body.push_str("<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:tblLayout w:type=\"autofit\"/></w:tblPr><w:tblGrid>");
                body.push_str(&format!("<w:gridCol w:w=\"{w}\"/>").repeat(n));
                body.push_str("</w:tblGrid>");
                for (k, r) in rows.iter().enumerate() {
                    body.push_str("<w:tr>");
                    if k == 0 {
                        body.push_str("<w:trPr><w:tblHeader/></w:trPr>");
                    }
                    for c in r {
                        let shade = if k == 0 {
                            "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"E7EEF7\"/>"
                        } else {
                            ""
                        };
                        let right = k > 0 && number(c).is_some();
                        body.push_str(&format!(
                            "<w:tc><w:tcPr><w:tcW w:w=\"{w}\" w:type=\"dxa\"/>{shade}</w:tcPr><w:p><w:pPr><w:spacing w:before=\"40\" w:after=\"40\"/>{}</w:pPr>{}</w:p></w:tc>",
                            if right { "<w:jc w:val=\"right\"/>" } else { "" },
                            line(c, k == 0)
                        ));
                    }
                    body.push_str("</w:tr>");
                }
                body.push_str("</w:tbl><w:p><w:pPr><w:spacing w:after=\"0\"/></w:pPr></w:p>");
            }
        }
        counting = matches!(block, Block::Item { .. });
    }
    let w = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
    let style = |id: &str, name: &str, ppr: &str, rpr: &str| {
        format!("<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr>{ppr}</w:pPr><w:rPr>{rpr}</w:rPr></w:style>")
    };
    let mut styles = format!("<w:styles {w}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Calibri\" w:cs=\"Calibri\"/><w:sz w:val=\"22\"/><w:lang w:val=\"id-ID\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"120\" w:line=\"276\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>");
    styles.push_str(&style(
        "Title",
        "Title",
        "<w:spacing w:after=\"200\"/>",
        "<w:b/><w:color w:val=\"1F3864\"/><w:sz w:val=\"36\"/>",
    ));
    for (n, size) in [(1, 30), (2, 26), (3, 23)] {
        styles.push_str(&style(
            &format!("Heading{n}"),
            &format!("heading {n}"),
            &format!("<w:keepNext/><w:spacing w:before=\"240\" w:after=\"80\"/><w:outlineLvl w:val=\"{}\"/>", n - 1),
            &format!("<w:b/><w:color w:val=\"1F3864\"/><w:sz w:val=\"{size}\"/>"),
        ));
    }
    styles.push_str(&style(
        "ListParagraph",
        "List Paragraph",
        "<w:spacing w:after=\"60\"/>",
        "",
    ));
    styles.push_str(&style(
        "Quote",
        "Quote",
        "<w:ind w:left=\"567\"/>",
        "<w:i/><w:color w:val=\"595959\"/>",
    ));
    styles.push_str(&style(
        "Code",
        "Code",
        "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F2F2F2\"/><w:spacing w:after=\"0\"/>",
        "<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:sz w:val=\"19\"/>",
    ));
    styles.push_str("<w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:tblPr><w:tblBorders>");
    for e in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        styles.push_str(&format!(
            "<w:{e} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/>"
        ));
    }
    styles.push_str("</w:tblBorders><w:tblCellMar><w:left w:w=\"108\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style></w:styles>");
    let mut num = format!("<w:numbering {w}>");
    for (id, bullets) in [(0, true), (1, false)] {
        num.push_str(&format!("<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>"));
        for l in 0..5 {
            let (fmt, text) = if bullets {
                ("bullet", ["•", "–", "•", "–", "•"][l].to_string())
            } else {
                ("decimal", format!("%{}.", l + 1))
            };
            num.push_str(&format!("<w:lvl w:ilvl=\"{l}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>", 720 + 360 * l));
        }
        num.push_str("</w:abstractNum>");
    }
    num.push_str("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>");
    for id in 2..=lists.max(2) {
        num.push_str(&format!("<w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"1\"/></w:lvlOverride></w:num>"));
    }
    num.push_str("</w:numbering>");
    let mut z = Pack::new();
    z.add("[Content_Types].xml", &format!("<Types xmlns=\"{TYPES}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/></Types>"))?;
    z.add(
        "_rels/.rels",
        &rels(&[(
            "rId1".into(),
            "officeDocument",
            "word/document.xml".into(),
            false,
        )]),
    )?;
    z.add("word/_rels/document.xml.rels", &rels(&links))?;
    z.add("word/styles.xml", &styles)?;
    z.add("word/numbering.xml", &num)?;
    z.add("word/document.xml", &format!("<w:document {w} xmlns:r=\"{REL}\"><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1273\" w:bottom=\"1440\" w:left=\"1273\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"))?;
    z.end()
}

/// a number as it is written here: 45.000.000 / 1.234,5 / Rp 12.500 / 17,5% > its value and how it is shown (style)
pub fn number(s: &str) -> Option<(f64, u8)> {
    let t = s.trim();
    let (t, neg) = match t.strip_prefix(['-', '−']) {
        Some(t) => (t.trim(), -1.0),
        None => (t, 1.0),
    };
    let (t, rp) = match t
        .strip_prefix("Rp")
        .or(t.strip_prefix("rp"))
        .or(t.strip_prefix("IDR"))
    {
        Some(t) => (t.trim_start_matches('.').trim(), true),
        None => (t, false),
    };
    let (t, pct) = match t.strip_suffix('%') {
        Some(t) => (t.trim(), true),
        None => (t, false),
    };
    let digits = t.chars().filter(|c| c.is_ascii_digit()).count();
    if digits == 0
        || digits > 15
        || !t.starts_with(|c: char| c.is_ascii_digit())
        || !t
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
    {
        return None;
    }
    // a phone number or a code
    if !rp && t.len() > 1 && t.starts_with('0') && !t[1..].starts_with(['.', ',']) {
        return None;
    }
    let (dots, commas) = (t.matches('.').count(), t.matches(',').count());
    let groups = |sep: char| {
        t.split(sep).skip(1).all(|g| g.len() == 3)
            && t.split(sep).next().is_some_and(|g| g.len() <= 3)
    };
    let value = match (dots, commas) {
        (0, 0) => t.to_string(),
        (_, 1) if dots > 0 && t.rfind(',') > t.rfind('.') => t.replace('.', "").replace(',', "."),
        (1, _) if commas > 0 && t.rfind('.') > t.rfind(',') => t.replace(',', ""),
        (_, 0) if groups('.') => t.replace('.', ""),
        (1, 0) => t.to_string(),
        (0, _) if commas > 1 && groups(',') || commas == 1 && groups(',') && rp => {
            t.replace(',', "")
        }
        (0, 1) => t.replace(',', "."),
        _ => return None,
    };
    let v: f64 = value.parse().ok()?;
    let whole = v.fract() == 0.0;
    Some((
        neg * if pct { v / 100.0 } else { v },
        match (pct, rp, whole) {
            (true, _, _) => 4,
            (_, true, _) => 3,
            (_, _, true) => 1,
            _ => 2,
        },
    ))
}

fn column(mut n: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            return s;
        }
        n = n / 26 - 1;
    }
}

fn xlsx(b: &[Block], name: &str) -> Result<Vec<u8>, String> {
    // every table is a sheet, named by the heading before it
    let mut sheets: Vec<(String, Vec<Vec<String>>)> = vec![];
    let mut title: Option<String> = None;
    for block in b {
        match block {
            Block::Head(_, t) => title = Some(plain(t)),
            Block::Table(rows) => {
                let t = title.take().unwrap_or_else(|| {
                    if sheets.is_empty() {
                        name.to_string()
                    } else {
                        format!("Lembar {}", sheets.len() + 1)
                    }
                });
                sheets.push((t, rows.clone()));
            }
            _ => {}
        }
    }
    if sheets.is_empty() {
        return Err("tidak ada tabel di isinya; tulis sebagai tabel Markdown".into());
    }
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let mut z = Pack::new();
    let mut types = format!("<Types xmlns=\"{TYPES}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>");
    let mut book = String::new();
    let mut parts = vec![(
        "rId100".to_string(),
        "styles",
        "styles.xml".to_string(),
        false,
    )];
    let mut used: Vec<String> = vec![];
    for (i, (title, rows)) in sheets.iter().enumerate() {
        let n = i + 1;
        let mut t: String = title
            .chars()
            .filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\' | '\''))
            .take(28)
            .collect();
        if t.trim().is_empty() || used.contains(&t.to_lowercase()) {
            t = format!("Lembar {n}");
        }
        used.push(t.to_lowercase());
        book.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>",
            x(t.trim())
        ));
        types.push_str(&format!("<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"));
        parts.push((
            format!("rId{n}"),
            "worksheet",
            format!("worksheets/sheet{n}.xml"),
            false,
        ));
        let cols = rows.first().map_or(1, Vec::len).max(1);
        let mut s = format!("<worksheet xmlns=\"{main}\"><sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews><cols>");
        // a formula shows like the numbers above it
        let mut shown = vec![0u8; cols];
        for c in 0..cols {
            let w = rows
                .iter()
                .map(|r| {
                    r[c].chars()
                        .count()
                        .min(if r[c].starts_with('=') { 14 } else { 60 })
                })
                .max()
                .unwrap_or(8);
            s.push_str(&format!(
                "<col min=\"{0}\" max=\"{0}\" width=\"{1}\" customWidth=\"1\"/>",
                c + 1,
                w.clamp(8, 60) + 3
            ));
        }
        s.push_str("</cols><sheetData>");
        for (k, r) in rows.iter().enumerate() {
            s.push_str(&format!("<row r=\"{}\">", k + 1));
            for (c, v) in r.iter().enumerate() {
                let at = format!("{}{}", column(c), k + 1);
                let v = plain_cell(v);
                if v.is_empty() {
                    continue;
                }
                if let Some(f) = v.strip_prefix('=').filter(|_| k > 0) {
                    s.push_str(&format!(
                        "<c r=\"{at}\" s=\"{}\"><f>{}</f></c>",
                        shown[c],
                        x(&commas(f))
                    ));
                } else if let Some((n, style)) = number(&v).filter(|_| k > 0) {
                    shown[c] = style;
                    s.push_str(&format!("<c r=\"{at}\" s=\"{style}\"><v>{n}</v></c>"));
                } else if let Some(d) = super::dates::day_of(&v).filter(|_| k > 0 && v.len() == 10)
                {
                    // Excel counts from 1899-12-30
                    s.push_str(&format!("<c r=\"{at}\" s=\"6\"><v>{}</v></c>", d + 25569));
                } else {
                    s.push_str(&format!("<c r=\"{at}\" t=\"inlineStr\" s=\"{}\"><is><t xml:space=\"preserve\">{}</t></is></c>", if k == 0 { 5 } else { 0 }, x(&v)));
                }
            }
            s.push_str("</row>");
        }
        s.push_str("</sheetData>");
        if rows.len() > 1 {
            s.push_str(&format!(
                "<autoFilter ref=\"A1:{}{}\"/>",
                column(cols - 1),
                rows.len()
            ));
        }
        s.push_str("</worksheet>");
        z.add(&format!("xl/worksheets/sheet{n}.xml"), &s)?;
    }
    types.push_str("</Types>");
    z.add("[Content_Types].xml", &types)?;
    z.add(
        "_rels/.rels",
        &rels(&[(
            "rId1".into(),
            "officeDocument",
            "xl/workbook.xml".into(),
            false,
        )]),
    )?;
    z.add("xl/_rels/workbook.xml.rels", &rels(&parts))?;
    z.add("xl/workbook.xml", &format!("<workbook xmlns=\"{main}\" xmlns:r=\"{REL}\"><sheets>{book}</sheets><calcPr calcId=\"191029\" fullCalcOnLoad=\"1\"/></workbook>"))?;
    z.add("xl/styles.xml", &format!("<styleSheet xmlns=\"{main}\"><numFmts count=\"2\"><numFmt numFmtId=\"164\" formatCode=\"&quot;Rp&quot;\\ #,##0\"/><numFmt numFmtId=\"165\" formatCode=\"dd/mm/yyyy\"/></numFmts><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><color rgb=\"FFFFFFFF\"/><name val=\"Calibri\"/></font></fonts><fills count=\"3\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill><fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF1F3864\"/></patternFill></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"7\"><xf numFmtId=\"0\"/><xf numFmtId=\"3\" applyNumberFormat=\"1\"/><xf numFmtId=\"4\" applyNumberFormat=\"1\"/><xf numFmtId=\"164\" applyNumberFormat=\"1\"/><xf numFmtId=\"10\" applyNumberFormat=\"1\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"2\" applyFont=\"1\" applyFill=\"1\"/><xf numFmtId=\"165\" applyNumberFormat=\"1\"/></cellXfs></styleSheet>"))?;
    z.end()
}

/// a cell without Markdown's marks; a formula stays as it is (its stars are times)
fn plain_cell(s: &str) -> String {
    if s.starts_with('=') {
        s.to_string()
    } else {
        plain(s).trim().to_string()
    }
}

fn pptx(b: &[Block]) -> Result<Vec<u8>, String> {
    // a slide begins with every heading of the first rank that is used
    let rank = b
        .iter()
        .filter_map(|b| match b {
            Block::Head(n, _) => Some(*n),
            _ => None,
        })
        .min()
        .unwrap_or(1);
    let ranks = b
        .iter()
        .filter(|b| matches!(b, Block::Head(n, _) if *n == rank))
        .count();
    // one title and everything else below it in "##": those are the slides
    let split = if ranks == 1
        && b.iter()
            .any(|b| matches!(b, Block::Head(n, _) if *n == rank + 1))
    {
        rank + 1
    } else {
        rank
    };
    let mut slides: Vec<(String, Vec<Block>)> = vec![];
    for block in b {
        match block {
            Block::Head(n, t) if *n <= split => slides.push((plain(t), vec![])),
            Block::Rule => {}
            other => match slides.last_mut() {
                Some(s) => s.1.push(other.clone()),
                None => slides.push((String::new(), vec![other.clone()])),
            },
        }
    }
    // more than fits goes on another slide
    let mut paged: Vec<(String, Vec<Block>)> = vec![];
    for (t, body) in slides {
        let (mut room, mut now) = (0.0, vec![]);
        for x in body {
            let lines = match &x {
                Block::Table(r) => r.len() as f64 * 1.1 + 1.0,
                Block::Item { text, .. } | Block::Para(text) | Block::Quote(text) => {
                    1.0 + (plain(text).chars().count() / 78) as f64
                }
                Block::Code(t) => t.lines().count() as f64,
                _ => 1.2,
            };
            if room + lines > 11.5 && !now.is_empty() {
                paged.push((t.clone(), std::mem::take(&mut now)));
                room = 0.0;
            }
            room += lines;
            now.push(x);
        }
        paged.push((t, now));
    }
    let a = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";
    let p = "xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
    let r = format!("xmlns:r=\"{REL}\"");
    let (w, h) = (12192000, 6858000);
    let group = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>";
    let text_runs = |s: &str, size: u32, color: &str, bold: bool| -> String {
        let mut o = String::new();
        for r in runs(s) {
            let props = format!(
                "lang=\"id-ID\" sz=\"{size}\"{}{}",
                if r.bold || bold { " b=\"1\"" } else { "" },
                if r.italic { " i=\"1\"" } else { "" }
            );
            for (i, part) in r.text.split('\n').enumerate() {
                if i > 0 {
                    o.push_str("<a:br/>");
                }
                o.push_str(&format!("<a:r><a:rPr {props}><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r>", x(part)));
            }
        }
        o
    };
    let shape = |id: u32,
                 name: &str,
                 ph: &str,
                 (sx, sy, sw, sh): (i64, i64, i64, i64),
                 fill: &str,
                 anchor: &str,
                 body: &str| {
        format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr/><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{sx}\" y=\"{sy}\"/><a:ext cx=\"{sw}\" cy=\"{sh}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>{fill}</p:spPr><p:txBody><a:bodyPr wrap=\"square\" anchor=\"{anchor}\"><a:normAutofit/></a:bodyPr><a:lstStyle/>{body}</p:txBody></p:sp>")
    };
    let solid = |c: &str| format!("<a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill>");
    let empty = "<a:p><a:endParaRPr lang=\"id-ID\"/></a:p>";
    let mut z = Pack::new();
    let mut types = format!("<Types xmlns=\"{TYPES}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/><Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/><Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/><Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>");
    let mut ids = String::new();
    let mut parts = vec![(
        "rId1".to_string(),
        "slideMaster",
        "slideMasters/slideMaster1.xml".to_string(),
        false,
    )];
    let all = paged.len();
    for (i, (title, body)) in paged.iter().enumerate() {
        let n = i + 1;
        let mut s = String::new();
        let first = i == 0
            && all > 1
            && body.len() <= 3
            && !body
                .iter()
                .any(|b| matches!(b, Block::Table(_) | Block::Item { .. }));
        if first {
            s.push_str(&shape(
                2,
                "Latar",
                "",
                (0, 0, w, h),
                &solid("1F3864"),
                "ctr",
                empty,
            ));
            s.push_str(&shape(
                3,
                "Garis",
                "",
                (914400, 4050000, 1400000, 57150),
                &solid("F2B233"),
                "ctr",
                empty,
            ));
            s.push_str(&shape(
                4,
                "Judul",
                "<p:ph type=\"title\"/>",
                (838200, 1700000, 10515600, 2200000),
                "",
                "b",
                &format!("<a:p>{}</a:p>", text_runs(title, 4400, "FFFFFF", true)),
            ));
            let sub: String = body
                .iter()
                .filter_map(|b| match b {
                    Block::Para(t) | Block::Head(_, t) | Block::Quote(t) => Some(t.clone()),
                    _ => None,
                })
                .map(|t| format!("<a:p>{}</a:p>", text_runs(&t, 2000, "D6DFEE", false)))
                .collect();
            if !sub.is_empty() {
                s.push_str(&shape(
                    5,
                    "Keterangan",
                    "",
                    (838200, 4250000, 10515600, 1400000),
                    "",
                    "t",
                    &sub,
                ));
            }
        } else {
            s.push_str(&shape(
                2,
                "Garis",
                "",
                (0, 0, 137160, h),
                &solid("1F3864"),
                "ctr",
                empty,
            ));
            s.push_str(&shape(
                3,
                "Judul",
                "<p:ph type=\"title\"/>",
                (609600, 365125, 10972800, 900000),
                "",
                "ctr",
                &format!("<a:p>{}</a:p>", text_runs(title, 3000, "1F3864", true)),
            ));
            let mut lines = String::new();
            let mut tables: Vec<&Vec<Vec<String>>> = vec![];
            for b in body {
                match b {
                    Block::Item {
                        level,
                        number,
                        text,
                    } => {
                        let (left, size) = (
                            342900 + 342900 * i64::from(*level),
                            if *level == 0 { 2000 } else { 1700 },
                        );
                        let bullet = if let Some(n) = number {
                            format!("<a:buFont typeface=\"+mj-lt\"/><a:buAutoNum type=\"arabicPeriod\" startAt=\"{}\"/>", (*n).max(1))
                        } else {
                            "<a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/>".to_string()
                        };
                        lines.push_str(&format!("<a:p><a:pPr marL=\"{left}\" indent=\"-342900\"><a:spcBef><a:spcPts val=\"700\"/></a:spcBef>{bullet}</a:pPr>{}</a:p>", text_runs(text, size, "262626", false)));
                    }
                    Block::Para(t) | Block::Quote(t) => lines.push_str(&format!("<a:p><a:pPr><a:spcBef><a:spcPts val=\"700\"/></a:spcBef><a:buNone/></a:pPr>{}</a:p>", text_runs(t, 2000, "262626", false))),
                    Block::Head(_, t) => lines.push_str(&format!("<a:p><a:pPr><a:spcBef><a:spcPts val=\"900\"/></a:spcBef><a:buNone/></a:pPr>{}</a:p>", text_runs(t, 2100, "1F3864", true))),
                    Block::Code(t) => {
                        for l in t.lines() {
                            lines.push_str(&format!("<a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"id-ID\" sz=\"1400\"><a:latin typeface=\"Consolas\"/></a:rPr><a:t>{}</a:t></a:r></a:p>", x(l)));
                        }
                    }
                    Block::Table(rows) => tables.push(rows),
                    Block::Rule => {}
                }
            }
            let (top, room) = (1400000i64, 4850000i64);
            let text_room = match (lines.is_empty(), tables.is_empty()) {
                (true, _) => 0,
                (false, true) => room,
                (false, false) => (lines.matches("<a:p>").count() as i64 * 430000).min(room / 2),
            };
            if !lines.is_empty() {
                s.push_str(&shape(
                    4,
                    "Isi",
                    "",
                    (609600, top, 10972800, text_room),
                    "",
                    "t",
                    &lines,
                ));
            }
            let mut y = top + text_room + 60000;
            for (k, rows) in tables.iter().enumerate() {
                let cols = rows.first().map_or(1, Vec::len).max(1) as i64;
                let (cw, rh) = (10972800 / cols, 400000i64);
                s.push_str(&format!("<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{}\" name=\"Tabel {}\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"{y}\"/><a:ext cx=\"{}\" cy=\"{}\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr firstRow=\"1\"/><a:tblGrid>", 20 + k, k + 1, cw * cols, rh * rows.len() as i64));
                s.push_str(&format!("<a:gridCol w=\"{cw}\"/>").repeat(cols as usize));
                s.push_str("</a:tblGrid>");
                for (j, row) in rows.iter().enumerate() {
                    s.push_str(&format!("<a:tr h=\"{rh}\">"));
                    for c in row {
                        let (fg, bg) = if j == 0 {
                            ("FFFFFF", "1F3864")
                        } else {
                            ("262626", if j % 2 == 1 { "F3F6FB" } else { "FFFFFF" })
                        };
                        let align = if j > 0 && number(c).is_some() {
                            "<a:pPr algn=\"r\"/>"
                        } else {
                            ""
                        };
                        let t = text_runs(c, 1500, fg, j == 0);
                        s.push_str(&format!("<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p>{align}{t}</a:p></a:txBody><a:tcPr anchor=\"ctr\">{}</a:tcPr></a:tc>", solid(bg)));
                    }
                    s.push_str("</a:tr>");
                }
                s.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
                y += rh * rows.len() as i64 + 150000;
            }
            s.push_str(&shape(
                9,
                "Nomor",
                "",
                (11200000, 6400000, 800000, 320000),
                "",
                "ctr",
                &format!(
                    "<a:p><a:pPr algn=\"r\"/>{}</a:p>",
                    text_runs(&n.to_string(), 1100, "8C8C8C", false)
                ),
            ));
        }
        z.add(&format!("ppt/slides/slide{n}.xml"), &format!("<p:sld {a} {p} {r}><p:cSld><p:spTree>{group}{s}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"))?;
        z.add(
            &format!("ppt/slides/_rels/slide{n}.xml.rels"),
            &rels(&[(
                "rId1".into(),
                "slideLayout",
                "../slideLayouts/slideLayout1.xml".into(),
                false,
            )]),
        )?;
        types.push_str(&format!("<Override PartName=\"/ppt/slides/slide{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"));
        ids.push_str(&format!(
            "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
            255 + n,
            n + 1
        ));
        parts.push((
            format!("rId{}", n + 1),
            "slide",
            format!("slides/slide{n}.xml"),
            false,
        ));
    }
    types.push_str("</Types>");
    z.add("[Content_Types].xml", &types)?;
    z.add(
        "_rels/.rels",
        &rels(&[(
            "rId1".into(),
            "officeDocument",
            "ppt/presentation.xml".into(),
            false,
        )]),
    )?;
    z.add("ppt/_rels/presentation.xml.rels", &rels(&parts))?;
    z.add("ppt/presentation.xml", &format!("<p:presentation {a} {p} {r}><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx=\"{w}\" cy=\"{h}\"/><p:notesSz cx=\"{h}\" cy=\"9144000\"/></p:presentation>"))?;
    let title_ph = shape(
        2,
        "Judul",
        "<p:ph type=\"title\"/>",
        (609600, 365125, 10972800, 900000),
        "",
        "ctr",
        "<a:p><a:r><a:rPr lang=\"id-ID\"/><a:t>Judul</a:t></a:r></a:p>",
    );
    z.add("ppt/slideMasters/slideMaster1.xml", &format!("<p:sldMaster {a} {p} {r}><p:cSld><p:bg><p:bgPr>{}<a:effectLst/></p:bgPr></p:bg><p:spTree>{group}{title_ph}</p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle><a:lvl1pPr algn=\"l\"><a:defRPr sz=\"3000\" b=\"1\"/></a:lvl1pPr></p:titleStyle><p:bodyStyle/><p:otherStyle/></p:txStyles></p:sldMaster>", solid("FFFFFF")))?;
    z.add(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        &rels(&[
            (
                "rId1".into(),
                "slideLayout",
                "../slideLayouts/slideLayout1.xml".into(),
                false,
            ),
            ("rId2".into(), "theme", "../theme/theme1.xml".into(), false),
        ]),
    )?;
    z.add("ppt/slideLayouts/slideLayout1.xml", &format!("<p:sldLayout {a} {p} {r} type=\"titleOnly\"><p:cSld name=\"Judul dan isi\"><p:spTree>{group}{title_ph}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"))?;
    z.add(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        &rels(&[(
            "rId1".into(),
            "slideMaster",
            "../slideMasters/slideMaster1.xml".into(),
            false,
        )]),
    )?;
    let mut colors = String::new();
    for (n, c) in [
        ("dk1", "262626"),
        ("lt1", "FFFFFF"),
        ("dk2", "1F3864"),
        ("lt2", "E7EEF7"),
        ("accent1", "1F3864"),
        ("accent2", "F2B233"),
        ("accent3", "2E8B8B"),
        ("accent4", "C0504D"),
        ("accent5", "6C8EBF"),
        ("accent6", "7F7F7F"),
        ("hlink", "0563C1"),
        ("folHlink", "954F72"),
    ] {
        colors.push_str(&format!("<a:{n}><a:srgbClr val=\"{c}\"/></a:{n}>"));
    }
    let font = "<a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/>";
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>".repeat(3);
    let ln =
        "<a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>".repeat(3);
    let fx = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    z.add("ppt/theme/theme1.xml", &format!("<a:theme {a} name=\"HomeSuite\"><a:themeElements><a:clrScheme name=\"HomeSuite\">{colors}</a:clrScheme><a:fontScheme name=\"HomeSuite\"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name=\"HomeSuite\"><a:fillStyleLst>{fill}</a:fillStyleLst><a:lnStyleLst>{ln}</a:lnStyleLst><a:effectStyleLst>{fx}</a:effectStyleLst><a:bgFillStyleLst>{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"))?;
    z.end()
}

// widths of Helvetica and Helvetica-Bold from the space to the tilde, in thousandths
const THIN: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
const FAT: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// letters as the fonts of every PDF reader know them (WinAnsi); others are written another way
fn ansi(s: &str) -> Vec<u8> {
    let mut o = vec![];
    for c in s.chars() {
        match c {
            ' '..='~' | '\u{a1}'..='\u{ff}' => o.push(c as u32 as u8),
            '\u{a0}' | '\t' => o.push(b' '),
            '–' => o.push(0x96),
            '—' => o.push(0x97),
            '‘' => o.push(0x91),
            '’' => o.push(0x92),
            '“' => o.push(0x93),
            '”' => o.push(0x94),
            '•' => o.push(0x95),
            '…' => o.push(0x85),
            '€' => o.push(0x80),
            '™' => o.push(0x99),
            '→' => o.extend(b"->"),
            '←' => o.extend(b"<-"),
            '≤' => o.extend(b"<="),
            '≥' => o.extend(b">="),
            '−' | '‑' => o.push(b'-'),
            '✓' | '✔' | '✅' => o.extend(b"[v]"),
            '☐' => o.extend(b"[ ]"),
            // pictures have no letter: left out, with what joins them
            c if (c as u32) >= 0x2600 && !c.is_alphanumeric() => {}
            '\u{200b}'..='\u{200f}' => {}
            _ => o.push(b'?'),
        }
    }
    o
}

struct Paper {
    pages: Vec<String>,
    y: f64,
    links: Vec<Vec<(f64, f64, f64, f64, String)>>,
}

const LEFT: f64 = 62.0;
const RIGHT: f64 = 533.0;
const TOP: f64 = 780.0;
const BOTTOM: f64 = 62.0;

fn wide(s: &[u8], font: u8, size: f64) -> f64 {
    let w: u32 = s
        .iter()
        .map(|c| match (font, *c) {
            (4, _) => 600,
            (2, 32..=126) => u32::from(FAT[*c as usize - 32]),
            (_, 32..=126) => u32::from(THIN[*c as usize - 32]),
            (_, 0x97 | 0x85) => 1000,
            (_, 0x91 | 0x92) => 222,
            (_, 0x95) => 350,
            _ => 556,
        })
        .sum();
    f64::from(w) * size / 1000.0
}

impl Paper {
    fn page(&mut self) {
        self.pages.push(String::new());
        self.links.push(vec![]);
        self.y = TOP;
    }

    fn need(&mut self, h: f64) {
        if self.y - h < BOTTOM {
            self.page();
        }
    }

    fn put(&mut self, x: f64, y: f64, s: &[u8], font: u8, size: f64, color: &str) {
        let mut t = String::new();
        for c in s {
            match c {
                b'(' | b')' | b'\\' => {
                    t.push('\\');
                    t.push(*c as char);
                }
                32..=126 => t.push(*c as char),
                c => t.push_str(&format!("\\{c:03o}")),
            }
        }
        self.pages.last_mut().unwrap().push_str(&format!(
            "BT /F{font} {size} Tf {color} rg {x:.2} {y:.2} Td ({t}) Tj ET\n"
        ));
    }

    /// words into lines of this width: each word with its font and link
    fn wrap(s: &str, bold: bool, size: f64, width: f64) -> Vec<Vec<(Vec<u8>, u8, Option<String>)>> {
        type W = (Vec<u8>, u8, Option<String>);
        let mut lines: Vec<Vec<W>> = vec![vec![]];
        let mut used = 0.0;
        let mut glued = false; // no space between this run and the one before it
        for r in runs(s) {
            let font = if r.code {
                4
            } else if r.bold || bold {
                2
            } else if r.italic {
                3
            } else {
                1
            };
            for (k, part) in r.text.split('\n').enumerate() {
                if k > 0 {
                    lines.push(vec![]);
                    used = 0.0;
                    glued = false;
                }
                let begins = part.starts_with(char::is_whitespace);
                for (j, word) in part.split_whitespace().enumerate() {
                    let mut b = ansi(word);
                    if b.is_empty() {
                        continue;
                    }
                    let space = if used == 0.0 || j == 0 && glued && !begins {
                        0.0
                    } else {
                        wide(b" ", 1, size)
                    };
                    let mut w = wide(&b, font, size);
                    if used + space + w > width && used > 0.0 {
                        lines.push(vec![]);
                        used = 0.0;
                    }
                    // a word longer than a line (an address) is broken
                    while w > width && b.len() > 1 {
                        let mut n = b.len();
                        while n > 1 && wide(&b[..n], font, size) > width {
                            n -= 1;
                        }
                        let rest = b.split_off(n);
                        lines.last_mut().unwrap().push((b, font, r.link.clone()));
                        lines.push(vec![]);
                        b = rest;
                        w = wide(&b, font, size);
                        used = 0.0;
                    }
                    let l = lines.last_mut().unwrap();
                    if used > 0.0 && space > 0.0 {
                        l.push((b" ".to_vec(), 1, None));
                        used += space;
                    }
                    used += w;
                    l.push((b, font, r.link.clone()));
                }
                glued = !part.ends_with(char::is_whitespace) && !part.is_empty();
            }
        }
        lines
    }

    fn flow(&mut self, s: &str, bold: bool, size: f64, x: f64, color: &str, lead: Option<&[u8]>) {
        let step = size * 1.42;
        for (i, l) in Paper::wrap(s, bold, size, RIGHT - x)
            .into_iter()
            .enumerate()
        {
            self.need(step);
            self.y -= step;
            if let (0, Some(b)) = (i, lead) {
                let y = self.y;
                self.put(x - 6.0 - wide(b, 1, size), y, b, 1, size, color);
            }
            let y = self.y;
            self.line(l, x, y, size, color);
        }
    }

    fn line(
        &mut self,
        l: Vec<(Vec<u8>, u8, Option<String>)>,
        mut x: f64,
        y: f64,
        size: f64,
        color: &str,
    ) {
        for (b, font, link) in l {
            let w = wide(&b, font, size);
            let c = if link.is_some() {
                "0.02 0.39 0.76"
            } else {
                color
            };
            self.put(x, y, &b, font, size, c);
            if let Some(u) = link.filter(|u| u.starts_with("http") || u.starts_with("mailto:")) {
                self.links
                    .last_mut()
                    .unwrap()
                    .push((x, y - 2.0, x + w, y + size, u));
            }
            x += w;
        }
    }

    fn table(&mut self, rows: &[Vec<String>]) {
        let n = rows.first().map_or(1, Vec::len).max(1);
        let size = if n > 6 { 8.0 } else { 9.5 };
        // as wide as their words ask for, shared out when that is too much
        let ask: Vec<f64> = (0..n)
            .map(|c| {
                rows.iter()
                    .map(|r| wide(&ansi(&plain(&r[c])), 2, size) + 12.0)
                    .fold(30.0, f64::max)
            })
            .collect();
        let (room, sum) = (RIGHT - LEFT, ask.iter().sum::<f64>());
        let widths: Vec<f64> = if sum <= room {
            ask.iter().map(|w| w * room / sum).collect()
        } else {
            let small: f64 = ask.iter().filter(|w| **w <= room / n as f64).sum();
            let large: f64 = sum - small;
            ask.iter()
                .map(|w| {
                    if *w <= room / n as f64 {
                        *w
                    } else {
                        w * (room - small) / large
                    }
                })
                .collect()
        };
        self.y -= 6.0;
        for (k, r) in rows.iter().enumerate() {
            let cells: Vec<_> = r
                .iter()
                .enumerate()
                .map(|(c, t)| Paper::wrap(t, k == 0, size, widths[c] - 10.0))
                .collect();
            let step = size * 1.35;
            let h = cells.iter().map(Vec::len).max().unwrap_or(1) as f64 * step + 7.0;
            self.need(h);
            let (y, mut x) = (self.y, LEFT);
            let p = self.pages.last_mut().unwrap();
            if k == 0 {
                p.push_str(&format!(
                    "0.91 0.93 0.97 rg {LEFT} {:.2} {room} {h:.2} re f\n",
                    y - h
                ));
            }
            for w in &widths {
                p.push_str(&format!(
                    "0.75 G 0.5 w {x:.2} {:.2} {w:.2} {h:.2} re S\n",
                    y - h
                ));
                x += w;
            }
            let mut x = LEFT;
            for (c, lines) in cells.into_iter().enumerate() {
                let right = k > 0 && number(&r[c]).is_some();
                for (j, l) in lines.into_iter().enumerate() {
                    let w: f64 = l.iter().map(|(b, f, _)| wide(b, *f, size)).sum();
                    let at = if right {
                        x + widths[c] - 5.0 - w
                    } else {
                        x + 5.0
                    };
                    self.line(
                        l,
                        at,
                        y - 3.0 - step * (j as f64 + 0.8),
                        size,
                        "0.1 0.1 0.1",
                    );
                }
                x += widths[c];
            }
            self.y -= h;
        }
        self.y -= 8.0;
    }
}

fn pdf(b: &[Block], title: &str) -> Vec<u8> {
    let mut p = Paper {
        pages: vec![],
        y: 0.0,
        links: vec![],
    };
    p.page();
    let dark = "0.12 0.22 0.39";
    let ink = "0.1 0.1 0.1";
    for (i, block) in b.iter().enumerate() {
        match block {
            Block::Head(n, t) => {
                let size = match (i, *n) {
                    (0, 1) => 20.0,
                    (_, 1) => 16.0,
                    (_, 2) => 13.5,
                    _ => 11.5,
                };
                if i > 0 {
                    p.y -= size * 0.55;
                }
                // not alone at the foot of a page
                p.need(size * 1.42 + 34.0);
                p.flow(&plain(t), true, size, LEFT, dark, None);
                p.y -= 4.0;
            }
            Block::Para(t) => {
                p.flow(t, false, 10.5, LEFT, ink, None);
                p.y -= 6.0;
            }
            Block::Quote(t) => {
                p.flow(t, false, 10.5, LEFT + 20.0, "0.35 0.35 0.35", None);
                p.y -= 6.0;
            }
            Block::Item {
                level,
                number,
                text,
            } => {
                let mark = match number {
                    Some(n) => format!("{n}.").into_bytes(),
                    None => vec![if *level % 2 == 0 { 0x95 } else { 0x96 }],
                };
                p.flow(
                    text,
                    false,
                    10.5,
                    LEFT + 20.0 + 16.0 * f64::from(*level),
                    ink,
                    Some(&mark),
                );
                p.y -= 2.0;
                if !matches!(b.get(i + 1), Some(Block::Item { .. })) {
                    p.y -= 4.0;
                }
            }
            Block::Code(t) => {
                for l in t.lines() {
                    p.need(12.5);
                    p.y -= 12.5;
                    let y = p.y;
                    p.pages.last_mut().unwrap().push_str(&format!(
                        "0.95 g {LEFT} {:.2} {} 12.5 re f\n",
                        y - 3.5,
                        RIGHT - LEFT
                    ));
                    let l: String = l.chars().take(92).collect();
                    p.put(LEFT + 4.0, y, &ansi(&l), 4, 8.5, ink);
                }
                p.y -= 8.0;
            }
            Block::Rule => {
                p.need(14.0);
                p.y -= 8.0;
                let y = p.y;
                p.pages.last_mut().unwrap().push_str(&format!(
                    "0.75 G 0.7 w {LEFT} {y:.2} m {RIGHT} {y:.2} l S\n"
                ));
                p.y -= 6.0;
            }
            Block::Table(rows) => p.table(rows),
        }
    }
    let all = p.pages.len();
    if all > 1 {
        for i in 0..all {
            let t = format!("{} / {all}", i + 1).into_bytes();
            let w = wide(&t, 1, 8.5);
            let keep = std::mem::take(&mut p.pages);
            p.pages = vec![keep[i].clone()];
            p.put(RIGHT - w, 34.0, &t, 1, 8.5, "0.45 0.45 0.45");
            let done = p.pages.remove(0);
            p.pages = keep;
            p.pages[i] = done;
        }
    }
    // the file: numbered things, and where each one begins
    let mut out: Vec<u8> = b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut at: Vec<usize> = vec![];
    let mut add = |out: &mut Vec<u8>, body: Vec<u8>| -> usize {
        at.push(out.len());
        let n = at.len();
        out.extend(format!("{n} 0 obj\n").bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
        n
    };
    // 1 catalog, 2 pages, 3-6 fonts, 7 what it is; then two or more for each page
    let first = 8;
    let mut kids = vec![];
    let mut next = first;
    let mut rest: Vec<Vec<u8>> = vec![];
    for (i, c) in p.pages.iter().enumerate() {
        let (page, stream) = (next, next + 1);
        next += 2;
        let mut notes = vec![];
        let mut annots: Vec<Vec<u8>> = vec![];
        for (x0, y0, x1, y1, u) in &p.links[i] {
            notes.push(format!("{next} 0 R"));
            next += 1;
            let u: String = u
                .chars()
                .filter(|c| c.is_ascii_graphic() && !matches!(c, '(' | ')' | '\\'))
                .collect();
            annots.push(format!("<</Type/Annot/Subtype/Link/Border[0 0 0]/Rect[{x0:.1} {y0:.1} {x1:.1} {y1:.1}]/A<</S/URI/URI({u})>>>>").into_bytes());
        }
        kids.push(format!("{page} 0 R"));
        rest.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Resources<</Font<</F1 3 0 R/F2 4 0 R/F3 5 0 R/F4 6 0 R>>>>/Contents {stream} 0 R/Annots[{}]>>", notes.join(" ")).into_bytes());
        let mut e = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
        let _ = e.write_all(c.as_bytes());
        let z = e.finish().unwrap_or_default();
        let mut s = format!("<</Length {}/Filter/FlateDecode>>stream\n", z.len()).into_bytes();
        s.extend(z);
        s.extend(b"\nendstream");
        rest.push(s);
        rest.extend(annots);
    }
    add(
        &mut out,
        b"<</Type/Catalog/Pages 2 0 R/Lang(id-ID)>>".to_vec(),
    );
    add(
        &mut out,
        format!("<</Type/Pages/Kids[{}]/Count {all}>>", kids.join(" ")).into_bytes(),
    );
    for f in [
        "Helvetica",
        "Helvetica-Bold",
        "Helvetica-Oblique",
        "Courier",
    ] {
        add(
            &mut out,
            format!("<</Type/Font/Subtype/Type1/BaseFont/{f}/Encoding/WinAnsiEncoding>>")
                .into_bytes(),
        );
    }
    let t: String = title
        .chars()
        .filter(|c| c.is_ascii() && !matches!(c, '(' | ')' | '\\'))
        .collect();
    add(
        &mut out,
        format!("<</Title({t})/Producer(HomeSuite)>>").into_bytes(),
    );
    for b in rest {
        add(&mut out, b);
    }
    let table = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
    for a in &at {
        out.extend(format!("{a:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<</Size {}/Root 1 0 R/Info 7 0 R>>\nstartxref\n{table}\n%%EOF\n",
            at.len() + 1
        )
        .bytes(),
    );
    out
}

/// A formula's arguments stand apart by commas in the file, also where a PC shows semicolons. What stands in quotes stays.
fn commas(f: &str) -> String {
    let mut quoted = false;
    f.chars()
        .map(|c| {
            quoted ^= c == '"';
            if c == ';' && !quoted {
                ','
            } else {
                c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_formula_keeps_its_words() {
        let f = r#"IF(A1>1;"a; b";"c""; d")&B2;3"#;
        assert_eq!(commas(f), r#"IF(A1>1,"a; b","c""; d")&B2,3"#);
    }

    const MD: &str = "# Proposal Kerja Sama\n\nKepada **Bu Ratna**, *PT Sentosa*.\nBaris kedua dengan `kode` dan [tautan](https://contoh.id/a?b=1&c=2).\n\n## Biaya\n\n| Hal | Jumlah | Harga |\n|---|---:|---|\n| Rancangan & riset | 2 | Rp 1.250.000 |\n| Pemasangan | 10 | Rp 45.000.000 |\n| Total | =SUM(B2:B3) | =SUM(C2:C3) |\n\n1. Satu\n2. Dua\n   - anak\n3. Tiga\n\n> Catatan penting\n\n---\n\n```\nlet x = 1 < 2;\n```\n";

    #[test]
    fn markdown_is_understood() {
        let b = blocks(MD);
        assert_eq!(b[0], Block::Head(1, "Proposal Kerja Sama".into()));
        assert!(
            matches!(&b[3], Block::Table(r) if r.len() == 4 && r[2][2] == "Rp 45.000.000"),
            "{b:?}"
        );
        assert!(b.contains(&Block::Item {
            level: 1,
            number: None,
            text: "anak".into()
        }));
        assert_eq!(b.last(), Some(&Block::Code("let x = 1 < 2;".into())));
        let r = runs("a **b** *c* nama_file_x 2 * 3 `d` https://x.id/y_z.");
        assert_eq!(
            r.iter()
                .map(|r| format!(
                    "{}{}{}",
                    r.text,
                    if r.bold { "!" } else { "" },
                    if r.italic { "/" } else { "" }
                ))
                .collect::<Vec<_>>(),
            [
                "a ",
                "b!",
                " ",
                "c/",
                " nama_file_x 2 * 3 ",
                "d",
                " ",
                "https://x.id/y_z",
                "."
            ]
        );
        assert_eq!(
            html("Halo **kamu** <b>"),
            "Halo <strong>kamu</strong> &lt;b&gt;"
        );
        assert_eq!(
            html("Ini:\n- a\n- b\n  - c\n\nHabis"),
            "<p>Ini:</p><ul><li>a</li><li>b</li><ul><li>c</li></ul></ul><p>Habis</p>"
        );
    }

    #[test]
    fn numbers_as_they_are_written_here() {
        for (s, want) in [
            ("45.000.000", Some((45_000_000.0, 1))),
            ("Rp 1.250.000", Some((1_250_000.0, 3))),
            ("1.234,5", Some((1234.5, 2))),
            ("1,234.5", Some((1234.5, 2))),
            ("12.5", Some((12.5, 2))),
            ("17,5%", Some((0.175, 4))),
            ("-3", Some((-3.0, 1))),
            ("0812345678", None),
            ("2 orang", None),
            ("", None),
        ] {
            assert_eq!(number(s), want, "{s}");
        }
        assert_eq!(
            (column(0), column(25), column(27)),
            ("A".into(), "Z".into(), "AB".into())
        );
    }

    #[test]
    fn what_is_made_can_be_read_again() {
        let dir = std::env::var("HS_DOCS").ok();
        for (kind, must) in [
            ("word", "Rancangan & riset"),
            ("excel", "Rancangan & riset"),
            ("ppt", "Rancangan & riset"),
            ("pdf", "Rancangan & riset"),
        ] {
            let (name, _, b) = make(kind, "Proposal: \"uji\"/1", MD).unwrap();
            assert!(name.starts_with("Proposal uji 1."), "{name}");
            if let Some(d) = &dir {
                std::fs::write(format!("{d}/{name}"), &b).unwrap();
            }
            let t = read(&name, &b, 100_000).unwrap();
            assert!(t.contains(must), "{kind}: {t}");
        }
        assert!(read("a.txt", "halo é".as_bytes(), 99).is_ok());
        assert!(read("a.bin", &[0, 1, 2, 3], 99).is_err());
        assert!(make("excel", "x", "tidak ada tabel").is_err());
        assert!(cut(&"a".repeat(500), 100).chars().count() < 150);
    }
}
