//! The email part's pages: where an account is connected, a mail as it was sent, and its files. The
//! chat's address passes /hs-email/ on to here; a page opens only by a link that was made here.
use std::sync::{Arc, OnceLock};

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use http_body_util::{BodyExt, Limited};
use hyper::{header, Method, StatusCode};
use percent_encoding::percent_decode_str;
use regex_lite::{Captures, Regex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

use super::imap::{Error, Imap};
use super::mail::{self, human, Address, Head, Part};
use super::matrix::enc;
use super::state::{self, Account};
use super::text::escape;
use super::{smtp, At, Job, Post, HERE};
use crate::web::{html, json, set, text, Ctx, Req, Resp};

/// a mail, or one part of it; the address of its page holds it, signed
#[derive(Serialize, Deserialize, Clone)]
pub struct Ref {
    #[serde(rename = "a")]
    pub account: String,
    #[serde(rename = "v")]
    pub validity: u64,
    #[serde(rename = "u")]
    pub uid: u32,
    #[serde(rename = "i")]
    pub id: String,
    #[serde(rename = "p", default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Part>,
}

impl Ref {
    fn at(&self) -> At {
        At {
            validity: self.validity,
            uid: self.uid,
            id: self.id.clone(),
        }
    }
}

/// HMAC-SHA256
fn sign(key: &[u8], what: &str) -> String {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |x: u8| k.map(|b| b ^ x);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(what)
        .finalize();
    let mac = Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize();
    B64.encode(&mac[..18])
}

fn path(key: &[u8], r: &Ref, name: &str) -> String {
    let p = B64.encode(serde_json::to_vec(r).unwrap_or_default());
    let kind = if r.part.is_some() { "berkas" } else { "surat" };
    let mac = sign(key, &p);
    let mut out = format!("/hs-email/{kind}/{p}.{mac}");
    if !name.is_empty() {
        out.push('/');
        out.push_str(&enc(name));
    }
    out
}

/// for a message in the chat
pub fn link(key: &[u8], r: &Ref, name: &str) -> String {
    format!("{HERE}{}", path(key, r, name))
}

fn opened(key: &[u8], s: &str) -> Option<Ref> {
    let (p, mac) = s.split('/').next()?.split_once('.')?;
    let want = sign(key, p);
    // the same time for every wrong answer
    let same = want.len() == mac.len()
        && want
            .bytes()
            .zip(mac.bytes())
            .fold(0, |n, (a, b)| n | (a ^ b))
            == 0;
    if !same {
        return None;
    }
    serde_json::from_slice(&B64.decode(p).ok()?).ok()
}

pub async fn answer(post: Arc<Post>, req: Req, _ctx: Ctx) -> Resp {
    let path = req.uri().path().to_string();
    if path.starts_with("/_matrix/") {
        return matrix(post, req, &path).await;
    }
    let Some(rest) = path.strip_prefix("/hs-email/") else {
        return text(StatusCode::NOT_FOUND, "not found");
    };
    let mut r = if rest == "health" {
        text(StatusCode::OK, "ok")
    } else if let Some(t) = rest.strip_prefix("masuk/") {
        let t = t.to_string();
        login(post, req, &t).await
    } else if let Some(s) = rest.strip_prefix("surat/") {
        original(post, &req, s).await
    } else if let Some(s) = rest.strip_prefix("berkas/") {
        file(post, s).await
    } else {
        text(StatusCode::NOT_FOUND, "not found")
    };
    set(&mut r, "x-content-type-options", "nosniff");
    set(&mut r, "referrer-policy", "no-referrer");
    r
}

/// the chat server's side: it hands over events here
async fn matrix(post: Arc<Post>, req: Req, path: &str) -> Resp {
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if given != Some(post.hs_token.as_str()) {
        return text(StatusCode::FORBIDDEN, "{\"errcode\":\"M_FORBIDDEN\"}");
    }
    if path.starts_with("/_matrix/app/v1/transactions/") && req.method() == Method::PUT {
        let Ok(b) = Limited::new(req.into_body(), 64 << 20).collect().await else {
            return text(StatusCode::BAD_REQUEST, "{}");
        };
        if let Ok(v) = serde_json::from_slice(&b.to_bytes()) {
            post.events(&v);
        }
        return json("{}");
    }
    if path == "/_matrix/app/v1/ping" {
        return json("{}");
    }
    let mut r = json("{\"errcode\":\"M_NOT_FOUND\"}");
    *r.status_mut() = StatusCode::NOT_FOUND;
    r
}

const STYLE: &str = "\
:root{color-scheme:light dark}*{box-sizing:border-box}\
body{margin:0;font:15px/1.45 system-ui,\"Segoe UI\",sans-serif;background:#f0f2f5;color:#111b21}\
a{color:#008069}small,.dim{color:#667781}\
@media(prefers-color-scheme:dark){body{background:#0b141a;color:#e9edef}a{color:#53bdeb}small,.dim{color:#8696a0}}";

fn page(status: StatusCode, title: &str, style: &str, body: &str) -> Resp {
    let mut r = html(
        status,
        format!(
            "<!doctype html><html lang=id><head><meta charset=utf-8>\
             <meta name=viewport content=\"width=device-width,initial-scale=1\"><title>{}</title>\
             <style>{STYLE}{style}</style></head><body>{body}</body></html>",
            escape(title)
        ),
    );
    set(&mut r, "cache-control", "no-store");
    set(
        &mut r,
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; frame-src 'self'; form-action 'self'; base-uri 'none'",
    );
    r
}

const CARD: &str = "\
body{min-height:100vh;display:flex;align-items:center;justify-content:center;padding:16px}\
main{background:#fff;padding:24px;border-radius:12px;width:min(460px,100%);box-shadow:0 1px 3px #0003}\
h1{font-size:20px;margin:0 0 12px}label{display:block;margin:12px 0 4px;font-weight:600}\
input,select{width:100%;padding:10px;border:1px solid #d1d7db;border-radius:8px;font:inherit;background:#fff;color:inherit}\
button{width:100%;margin-top:18px;padding:12px;border:0;border-radius:8px;background:#00a884;color:#fff;font:inherit;font-weight:600;cursor:pointer}\
ol,ul{padding-left:20px;margin:6px 0}details{margin-top:12px}summary{cursor:pointer;color:#008069}\
.err{background:#fde8e8;color:#9b1c1c;border-radius:8px;padding:10px 12px;margin-bottom:12px;white-space:pre-line}\
@media(prefers-color-scheme:dark){main{background:#202c33}input,select{background:#111b21;border-color:#2a3942}summary{color:#53bdeb}.err{background:#4a1d1d;color:#fecaca}}";

fn notice(status: StatusCode, title: &str, say: &str) -> Resp {
    page(
        status,
        title,
        CARD,
        &format!(
            "<main><h1>{}</h1><p>{}</p></main>",
            escape(title),
            escape(say)
        ),
    )
}

// ------------------------------------------------------------------------------------- connecting
#[derive(Default)]
struct Form {
    email: String,
    pass: String,
    name: String,
    days: u32,
    imap: String,
    smtp: String,
}

fn form_fields(b: &[u8]) -> Form {
    let s = String::from_utf8_lossy(b);
    let mut f = Form::default();
    for kv in s.split('&') {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let v = v.replace('+', " ");
        let v = percent_decode_str(&v)
            .decode_utf8_lossy()
            .trim()
            .to_string();
        match k {
            "email" => f.email = v.to_lowercase(),
            // Google shows it as "abcd efgh ijkl mnop"
            "sandi" => f.pass = v,
            "nama" => f.name = mail::one_line(&v),
            "lama" => f.days = v.parse().unwrap_or(3).min(60),
            "imap" => f.imap = v.to_lowercase(),
            "smtp" => f.smtp = v.to_lowercase(),
            _ => {}
        }
    }
    f
}

type Server = (String, u16);

/// the mail servers of an address: known ones by its domain, others as typed ("mail.x.id" or "mail.x.id:993")
fn servers(f: &Form) -> Option<(Server, Server)> {
    let typed = |s: &str, port: u16| -> Option<Server> {
        let (h, p) = match s.split_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (s, port),
        };
        (h.contains('.') || h == "localhost").then(|| (h.to_string(), p))
    };
    if !f.imap.is_empty() || !f.smtp.is_empty() {
        return Some((typed(&f.imap, 993)?, typed(&f.smtp, 465)?));
    }
    let d = f.email.rsplit('@').next().unwrap_or("");
    let known = |i: &str, s: &str| Some(((i.to_string(), 993), (s.to_string(), 465)));
    match d {
        "gmail.com" | "googlemail.com" => known("imap.gmail.com", "smtp.gmail.com"),
        "ymail.com" | "rocketmail.com" | "myyahoo.com" => {
            known("imap.mail.yahoo.com", "smtp.mail.yahoo.com")
        }
        d if d.starts_with("yahoo.") => known("imap.mail.yahoo.com", "smtp.mail.yahoo.com"),
        "zoho.com" | "zohomail.com" => known("imap.zoho.com", "smtp.zoho.com"),
        "yandex.com" | "yandex.ru" => known("imap.yandex.com", "smtp.yandex.com"),
        "aol.com" => known("imap.aol.com", "smtp.aol.com"),
        _ => None,
    }
}

fn form(token: &str, f: &Form, error: &str) -> Resp {
    let error = if error.is_empty() {
        String::new()
    } else {
        format!("<div class=err>{}</div>", escape(error))
    };
    let day = |n: u32, say: &str| {
        let on = if n == f.days { " selected" } else { "" };
        format!("<option value={n}{on}>{say}</option>")
    };
    let days = [
        day(0, "Tidak, mulai dari sekarang"),
        day(3, "3 hari terakhir"),
        day(7, "7 hari terakhir"),
        day(30, "30 hari terakhir (paling banyak 300 email)"),
    ]
    .concat();
    let more = if f.imap.is_empty() { "" } else { " open" };
    let body = format!(
        "<main><h1>Sambungkan email ke Chat</h1>{error}\
<form method=post action=\"/hs-email/masuk/{token}\" autocomplete=off>\
<label for=e>Alamat email</label>\
<input id=e name=email type=email required value=\"{}\" placeholder=\"nama@gmail.com\" autocapitalize=none>\
<label for=s>Sandi aplikasi</label>\
<input id=s name=sandi type=password required autocomplete=new-password>\
<small>Bukan kata sandi biasa Anda, melainkan sandi khusus yang dibuat di akun Google atau Yahoo:</small>\
<details><summary>Cara membuatnya di Gmail</summary><ol>\
<li>Nyalakan <b>Verifikasi 2 Langkah</b> di akun Google (wajib).</li>\
<li>Buka <a href=\"https://myaccount.google.com/apppasswords\" target=_blank rel=noreferrer>myaccount.google.com/apppasswords</a>.</li>\
<li>Isi nama <i>HomeSuite</i>, tekan Buat, lalu salin 16 hurufnya ke sini.</li></ol></details>\
<details><summary>Cara membuatnya di Yahoo</summary><ol>\
<li>Buka <a href=\"https://login.yahoo.com/account/security\" target=_blank rel=noreferrer>Keamanan Akun Yahoo</a>.</li>\
<li>Pilih <b>Buat sandi aplikasi</b> (Create app password), isi nama <i>HomeSuite</i>.</li>\
<li>Salin sandinya ke sini.</li></ol></details>\
<label for=n>Nama Anda di email yang dikirim</label>\
<input id=n name=nama value=\"{}\" placeholder=\"boleh kosong\">\
<label for=l>Ambil juga email lama?</label><select id=l name=lama>{days}</select>\
<details{more}><summary>Email lain (bukan Gmail/Yahoo)</summary>\
<label for=i>Server IMAP (SSL)</label><input id=i name=imap value=\"{}\" placeholder=\"imap.contoh.com:993\" autocapitalize=none>\
<label for=o>Server SMTP (SSL)</label><input id=o name=smtp value=\"{}\" placeholder=\"smtp.contoh.com:465\" autocapitalize=none></details>\
<button>Sambungkan</button></form>\
<p class=dim>Sandinya disimpan di PC HomeSuite Anda saja, dan hanya dipakai untuk mengambil dan mengirim email Anda.</p></main>",
        escape(&f.email),
        escape(&f.name),
        escape(&f.imap),
        escape(&f.smtp),
    );
    page(StatusCode::OK, "Sambungkan email", CARD, &body)
}

/// what a refusal means, for people
fn explain(why: &str, host: &str) -> String {
    let w = why.to_lowercase();
    let tip = if w.contains("application-specific password") || w.contains("app password") {
        "Yang diminta adalah sandi aplikasi, bukan kata sandi akun Anda."
    } else if host.ends_with("gmail.com") {
        "Pakai sandi aplikasi 16 huruf dari akun Google (bukan kata sandi biasa), dan pastikan alamatnya benar."
    } else if host.contains("yahoo") {
        "Pakai sandi aplikasi dari Keamanan Akun Yahoo (bukan kata sandi biasa), dan pastikan alamatnya benar."
    } else {
        "Periksa alamat dan sandinya."
    };
    format!("Server email menolak: {why}\n{tip}")
}

async fn login(post: Arc<Post>, req: Req, token: &str) -> Resp {
    let owner = {
        let l = post.logins.lock().unwrap();
        l.get(token)
            .filter(|(_, until)| *until > std::time::Instant::now())
            .map(|(o, _)| o.clone())
    };
    let Some(owner) = owner else {
        return notice(
            StatusCode::GONE,
            "Halaman ini sudah tidak berlaku",
            "Kirim  login  lagi ke bot Email di Chat untuk mendapat halaman baru.",
        );
    };
    if req.method() != Method::POST {
        let f = Form {
            days: 3,
            ..Default::default()
        };
        return form(token, &f, "");
    }
    let Ok(b) = Limited::new(req.into_body(), 64 << 10).collect().await else {
        return notice(StatusCode::BAD_REQUEST, "Isian terlalu panjang", "");
    };
    let mut f = form_fields(&b.to_bytes());
    if !smtp::plain_address(&f.email) {
        return form(token, &f, "Alamat emailnya belum benar.");
    }
    let Some((imap, smtp)) = servers(&f) else {
        if f.imap.is_empty() {
            f.imap = format!("imap.{}", f.email.rsplit('@').next().unwrap_or(""));
            f.smtp = f.imap.replacen("imap.", "smtp.", 1);
            return form(token, &f, "Server email ini belum dikenal. Periksa alamat server di bagian bawah, lalu coba lagi.");
        }
        return form(
            token,
            &f,
            "Isi server IMAP dan SMTP, misalnya imap.contoh.com dan smtp.contoh.com.",
        );
    };
    if imap.0.ends_with(".gmail.com") || imap.0.ends_with(".yahoo.com") {
        f.pass.retain(|c| !c.is_whitespace());
    }
    match Imap::connect(&imap.0, imap.1, &f.email, &f.pass).await {
        Ok(mut i) => i.logout().await,
        Err(Error::No(why)) => return form(token, &f, &explain(&why, &imap.0)),
        Err(Error::Net(why)) => {
            let say = format!("Server email tidak terjangkau: {why}\nPeriksa internet PC HomeSuite, lalu coba lagi.");
            return form(token, &f, &say);
        }
    }
    let Some(secret) = state::lock(&f.pass) else {
        return form(
            token,
            &f,
            "Sandinya tidak bisa disimpan dengan aman di PC ini.",
        );
    };
    post.logins.lock().unwrap().remove(token);
    let id = B64.encode(&Sha256::digest(format!("{owner} {}", f.email))[..6]);
    let id = id.replace(['-', '_'], "x");
    let new = post.with(|s| {
        let a = s.accounts.entry(id.clone()).or_insert_with(|| Account {
            id: id.clone(),
            owner: owner.clone(),
            days: Some(f.days),
            ..Default::default()
        });
        let new = a.email.is_empty();
        a.email = f.email.clone();
        a.secret = secret;
        a.imap = imap;
        a.smtp = smtp;
        a.refused = None;
        if new || !f.name.is_empty() {
            a.name = f.name.clone();
        }
        new
    });
    post.save();
    post.start(&id);
    let say = if new {
        format!(
            "✅ {} tersambung. Email yang masuk muncul di daftar Email, satu chat per pengirim. Balas dengan menulis di chatnya.",
            f.email
        )
    } else {
        format!("✅ {} tersambung lagi.", f.email)
    };
    post.say(&owner, &say, None).await;
    notice(
        StatusCode::OK,
        "Email tersambung",
        &format!("{} sudah tersambung. Kembali ke Chat dan buka daftar Email. Halaman ini boleh ditutup.", f.email),
    )
}

// ------------------------------------------------------------------------------------- a mail
fn people(l: &[Address]) -> String {
    let mut s: Vec<String> = l
        .iter()
        .take(30)
        .map(|(n, a)| {
            if n.is_empty() {
                escape(a)
            } else {
                format!("{} <span class=dim>&lt;{}&gt;</span>", escape(n), escape(a))
            }
        })
        .collect();
    if l.len() > 30 {
        s.push(format!("dan {} lainnya", l.len() - 30));
    }
    s.join(", ")
}

async fn ask<T>(
    post: &Post,
    account: &str,
    job: impl FnOnce(oneshot::Sender<Result<T, String>>) -> Job,
) -> Result<T, String> {
    let (tx, rx) = oneshot::channel();
    post.job(account, job(tx));
    match tokio::time::timeout(std::time::Duration::from_secs(120), rx).await {
        Ok(Ok(r)) => r,
        _ => Err("Server email tidak menjawab. Coba lagi sebentar lagi.".into()),
    }
}

/// a mail that is being looked at
pub struct Mail {
    head: Head,
    files: Vec<Part>,
    /// its text as HTML, ready for the frame
    body: String,
    /// it has pictures that are fetched from somewhere else
    pictures: bool,
}

/// the largest text shown (a mail program would cut it long before)
const MOST: usize = 4 << 20;

async fn read(post: &Post, r: &Ref) -> Result<Arc<Mail>, String> {
    let key = format!("{} {} {} {}", r.account, r.validity, r.uid, r.id);
    let kept = {
        let l = post.open.lock().unwrap();
        l.iter().find(|(k, _)| *k == key).map(|(_, m)| m.clone())
    };
    if let Some(m) = kept {
        return Ok(m);
    }
    let (head, content) = ask(post, &r.account, |tx| Job::Open(r.at(), tx)).await?;
    let mut body = String::new();
    let mut pictures = false;
    for p in content.body() {
        let raw = ask(post, &r.account, |tx| {
            Job::Part(r.at(), p.section.clone(), MOST, tx)
        })
        .await?;
        let t = mail::text_of(p, &raw);
        if p.mime == "text/html" {
            pictures |= from_outside(&t);
            let t = with_pictures(&t, |cid| {
                let p = content.inline.iter().chain(&content.files);
                p.into_iter()
                    .find(|p| p.cid == cid)
                    .map(|p| link_to(post, r, p))
            });
            body.push_str(&fluid(&t));
        } else {
            body.push_str(&format!("<div class=hs-plain>{}</div>", linked(&t)));
        }
    }
    let m = Arc::new(Mail {
        head,
        files: content.files,
        body,
        pictures,
    });
    let mut kept = post.open.lock().unwrap();
    kept.push_front((key, m.clone()));
    kept.truncate(4);
    Ok(m)
}

fn link_to(post: &Post, r: &Ref, p: &Part) -> String {
    let r = Ref {
        part: Some(p.clone()),
        ..r.clone()
    };
    let name = if p.name.is_empty() { "gambar" } else { &p.name };
    path(&post.key, &r, name)
}

/// a mail as it was sent: a page of ours with its header, and the mail itself in a frame that can
/// run nothing and, until asked, fetches nothing from outside
async fn original(post: Arc<Post>, req: &Req, s: &str) -> Resp {
    let Some(r) = opened(&post.key, s) else {
        return notice(StatusCode::NOT_FOUND, "Tautan ini tidak dikenal", "");
    };
    let query = req.uri().query().unwrap_or("").to_string();
    let has = |k: &str| query.split('&').any(|q| q == k);
    let m = match read(&post, &r).await {
        Ok(m) => m,
        Err(e) => return notice(StatusCode::BAD_GATEWAY, "Email tidak bisa dibuka", &e),
    };
    let here = path(&post.key, &r, "");
    let pictures = has("gambar");
    if has("isi") {
        let mut b = html(
            StatusCode::OK,
            format!(
                "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\">\
                 <base target=_blank><style>:root{{color-scheme:light}}body{{margin:8px;background:#fff;color:#111;font:15px/1.45 system-ui,sans-serif;overflow-wrap:break-word}}\
                 img{{max-width:100%}}.hs-plain{{white-space:pre-wrap}}\
                 @media(max-width:660px){{[hs-wide]{{width:100%!important;min-width:0!important;max-width:100%!important;box-sizing:border-box}}img{{height:auto!important}}}}</style>{}",
                m.body
            ),
        );
        let src = if pictures { "* data:" } else { "'self' data:" };
        set(
            &mut b,
            "content-security-policy",
            &format!(
                "default-src 'none'; style-src 'unsafe-inline'; img-src {src}; font-src {src}; form-action 'none'; \
                 sandbox allow-popups allow-popups-to-escape-sandbox"
            ),
        );
        set(&mut b, "cache-control", "private, max-age=604800");
        return b;
    }
    let files: String = m
        .files
        .iter()
        .map(|p| {
            format!(
                "<a class=file href=\"{}\" target=_blank>📎 {} <small>{}</small></a>",
                escape(&link_to(&post, &r, p)),
                escape(&p.name),
                human(p)
            )
        })
        .collect();
    let show = if m.pictures && !pictures {
        format!("<a class=file href=\"{here}?gambar\">🖼 Tampilkan gambar dari internet</a>")
    } else {
        String::new()
    };
    let row = |k: &str, v: String| {
        if v.is_empty() {
            v
        } else {
            format!("<div><span class=dim>{k}</span> {v}</div>")
        }
    };
    let head = &m.head;
    let subject = if head.subject.is_empty() {
        "(tanpa subjek)"
    } else {
        &head.subject
    };
    let body = format!(
        "<header><h1>{}</h1>{}{}{}{}<div>{files}{show}</div></header>\
         <iframe sandbox=\"allow-popups allow-popups-to-escape-sandbox\" referrerpolicy=no-referrer src=\"{here}?isi{}\"></iframe>",
        escape(subject),
        row("Dari", people(std::slice::from_ref(&head.from))),
        row("Kepada", people(&head.to)),
        row("Cc", people(&head.cc)),
        row("Tanggal", local_date(head.date)),
        if pictures { "&amp;gambar" } else { "" },
    );
    page(
        StatusCode::OK,
        subject,
        "body{display:flex;flex-direction:column;height:100vh;height:100dvh}header{padding:10px 14px;max-height:45vh;overflow:auto;font-size:14px;overflow-wrap:anywhere}\
         h1{font-size:17px;margin:0 0 6px}iframe{flex:1;border:0;width:100%;background:#fff}\
         .file{display:inline-block;margin:8px 8px 0 0;padding:8px 14px;border-radius:18px;background:#00a88422;text-decoration:none}\
         @media(pointer:coarse){.file{padding:11px 16px;border-radius:22px}}",
        &body,
    )
}

fn re(cell: &'static OnceLock<Regex>, s: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(s).unwrap())
}

/// true when it has pictures that would be fetched from somewhere else
fn from_outside(html: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r#"(?i)(?:src|srcset|background)\s*=\s*["']?\s*(?:https?:)?//|url\(\s*["']?\s*(?:https?:)?//"#,
    )
    .is_match(html)
}

/// marks what has a fixed width (shops write their mails 600 pixels wide), so that a phone can show it
/// as wide as it is itself
fn fluid(html: &str) -> String {
    static TAG: OnceLock<Regex> = OnceLock::new();
    static WIDTH: OnceLock<Regex> = OnceLock::new();
    let width = re(
        &WIDTH,
        r#"(?i)[\s"']width\s*=\s*["']?\s*(\d+)\s*(?:px)?\s*(?:["'\s/>]|$)|[;"'\s](?:min-)?width\s*:\s*(\d+)(?:\.\d+)?px"#,
    );
    re(
        &TAG,
        r"(?i)<(table|td|th|div|img|p|center|section|span)(\s[^>]*)>",
    )
    .replace_all(html, |c: &Captures| {
        let wide = width.captures_iter(&c[2]).any(|w| {
            w.get(1)
                .or(w.get(2))
                .and_then(|n| n.as_str().parse::<u32>().ok())
                .is_some_and(|n| n >= 320)
        });
        if wide {
            format!("<{} hs-wide{}>", &c[1], &c[2])
        } else {
            c[0].to_string()
        }
    })
    .into_owned()
}

/// the pictures a mail carries itself, from here (cid:...)
fn with_pictures(html: &str, find: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("cid:") {
        let quote = rest[..i].chars().next_back();
        let from = i + 4;
        let end = rest[from..]
            .find(['"', '\'', ')', ' ', '>'])
            .map(|n| from + n)
            .unwrap_or(rest.len());
        let cid = percent_decode_str(&rest[from..end]).decode_utf8_lossy();
        match find(&cid).filter(|_| matches!(quote, Some('"' | '\'' | '=' | '('))) {
            Some(url) => {
                out.push_str(&rest[..i]);
                out.push_str(&url);
            }
            None => out.push_str(&rest[..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// plain text with its web addresses as links
fn linked(s: &str) -> String {
    let mut out = String::new();
    for (i, w) in s.split_inclusive(char::is_whitespace).enumerate() {
        let _ = i;
        let word = w.trim_end();
        let bare = word.trim_start_matches(['<', '(', '"', '\'']);
        let url = bare.trim_end_matches(['>', ')', '"', '\'', '.', ',', ';', '!']);
        if url.starts_with("https://") || url.starts_with("http://") {
            let at = word.len() - bare.len();
            out.push_str(&escape(&word[..at]));
            out.push_str(&format!("<a href=\"{0}\">{0}</a>", escape(url)));
            out.push_str(&escape(&w[at + url.len()..]));
        } else {
            out.push_str(&escape(w));
        }
    }
    out
}

/// kinds of files a browser may show by itself; every other is saved
fn shown(mime: &str) -> bool {
    matches!(
        mime,
        "image/jpeg"
            | "image/png"
            | "image/gif"
            | "image/webp"
            | "image/avif"
            | "image/bmp"
            | "application/pdf"
            | "text/plain"
            | "video/mp4"
            | "audio/mpeg"
            | "audio/mp4"
            | "audio/ogg"
    )
}

/// "application/octet-stream" says nothing: the name does
fn kind(p: &Part) -> String {
    if !matches!(
        p.mime.as_str(),
        "application/octet-stream"
            | "application/x-download"
            | "application/force-download"
            | "application/download"
    ) {
        return p.mime.clone();
    }
    let m = crate::web::mime(std::path::Path::new(&p.name));
    m.split(';').next().unwrap_or(m).to_string()
}

async fn file(post: Arc<Post>, s: &str) -> Resp {
    let Some((r, p)) = opened(&post.key, s).and_then(|r| r.part.clone().map(|p| (r, p))) else {
        return notice(StatusCode::NOT_FOUND, "Tautan ini tidak dikenal", "");
    };
    let raw = ask(&post, &r.account, |tx| {
        Job::Part(r.at(), p.section.clone(), 80 << 20, tx)
    })
    .await;
    let raw = match raw {
        Ok(b) => b,
        Err(e) => return notice(StatusCode::BAD_GATEWAY, "Berkas tidak bisa dibuka", &e),
    };
    let mime = kind(&p);
    let show = shown(&mime);
    let b = mail::file_of(&p, raw);
    let mut resp = hyper::Response::new(crate::web::full(b));
    let clean = mime.chars().all(|c| c.is_ascii_graphic() && c != ';');
    set(
        &mut resp,
        "content-type",
        match mime.as_str() {
            "text/plain" => "text/plain; charset=utf-8",
            m if clean => m,
            _ => "application/octet-stream",
        },
    );
    let how = if show { "inline" } else { "attachment" };
    set(
        &mut resp,
        "content-disposition",
        &format!("{how}; filename*=UTF-8''{}", enc(&p.name)),
    );
    if mime != "application/pdf" {
        // Chrome shows no PDF in a sandbox
        set(
            &mut resp,
            "content-security-policy",
            "default-src 'none'; media-src 'self'; style-src 'unsafe-inline'; sandbox",
        );
    }
    // a part of a mail never changes
    set(
        &mut resp,
        "cache-control",
        "private, max-age=604800, immutable",
    );
    resp
}

/// "Kam, 24 Des 2026 10.00", in this PC's time
fn local_date(secs: i64) -> String {
    if secs <= 0 {
        return String::new();
    }
    let t = secs + crate::util::local_offset() * 60;
    let days = t.div_euclid(86_400);
    let d = crate::util::date_of(days);
    let s = t.rem_euclid(86_400);
    const DAYS: [&str; 7] = ["Kam", "Jum", "Sab", "Min", "Sen", "Sel", "Rab"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
    ];
    format!(
        "{}, {} {} {} {:02}.{:02}",
        DAYS[days.rem_euclid(7) as usize],
        d[8..].trim_start_matches('0'),
        MONTHS[d[5..7].parse::<usize>().unwrap_or(1) - 1],
        &d[..4],
        s / 3600,
        s / 60 % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_open_only_as_made() {
        let r = Ref {
            account: "a".into(),
            validity: 7,
            uid: 9,
            id: "x@y".into(),
            part: None,
        };
        let p = path(b"kunci", &r, "");
        let s = p.strip_prefix("/hs-email/surat/").unwrap();
        assert_eq!(opened(b"kunci", s).unwrap().uid, 9);
        assert!(opened(b"lain", s).is_none());
        let bad = format!("A{}", &s[1..]);
        assert!(opened(b"kunci", &bad).is_none());
        for x in ["", ".", "a.b", "/"] {
            assert!(opened(b"kunci", x).is_none());
        }
        let part = Part {
            section: "2".into(),
            mime: "application/pdf".into(),
            name: "Tagihan Mei.pdf".into(),
            ..Default::default()
        };
        let p = path(
            b"kunci",
            &Ref {
                part: Some(part.clone()),
                ..r
            },
            &part.name,
        );
        assert!(p.starts_with("/hs-email/berkas/") && p.ends_with("/Tagihan%20Mei%2Epdf"));
        let back = opened(b"kunci", p.strip_prefix("/hs-email/berkas/").unwrap()).unwrap();
        assert_eq!(back.part.unwrap(), part);
    }

    #[test]
    fn hmac() {
        // RFC 4231, case 2
        let mac = sign(b"Jefe", "what do ya want for nothing?");
        let want = [
            0x5b, 0xdc, 0xc1, 0x46, 0xbf, 0x60, 0x75, 0x4e, 0x6a, 0x04, 0x24, 0x26, 0x08, 0x95,
            0x75, 0xc7, 0x5a, 0x00,
        ];
        assert_eq!(mac, B64.encode(want));
    }

    #[test]
    fn forms_and_servers() {
        let f = form_fields(b"email=Dedy%40Gmail.com&sandi=abcd+efgh&nama=Dedy++V&lama=7&x=1");
        assert_eq!(
            (f.email.as_str(), f.pass.as_str(), f.name.as_str(), f.days),
            ("dedy@gmail.com", "abcd efgh", "Dedy V", 7)
        );
        let on = |e: &str, i: &str, s: &str| {
            servers(&Form {
                email: e.into(),
                imap: i.into(),
                smtp: s.into(),
                ..Default::default()
            })
        };
        assert_eq!(
            on("a@yahoo.co.id", "", "").unwrap().0 .0,
            "imap.mail.yahoo.com"
        );
        assert_eq!(
            on("a@kantor.id", "m.kantor.id", "m.kantor.id:4650")
                .unwrap()
                .1,
            ("m.kantor.id".into(), 4650)
        );
        assert!(on("a@kantor.id", "", "").is_none());
        assert!(on("a@kantor.id", "m.kantor.id", "").is_none());
    }

    #[test]
    fn small_things() {
        let find = |c: &str| (c == "logo@x").then(|| "/hs/1".to_string());
        assert_eq!(
            with_pictures("<img src=\"cid:logo%40x\"><i style='background:url(cid:logo@x)'>acid: cid:tidak <img src='cid:lain'>", find),
            "<img src=\"/hs/1\"><i style='background:url(/hs/1)'>acid: cid:tidak <img src='cid:lain'>"
        );
        assert_eq!(
            linked("Lihat (https://x.id/a?b=1&c=2), ya\n<b>"),
            "Lihat (<a href=\"https://x.id/a?b=1&amp;c=2\">https://x.id/a?b=1&amp;c=2</a>), ya\n&lt;b&gt;"
        );
        assert_eq!(
            fluid(
                r#"<table width="600"><td width=270><div style="max-width:600px; WIDTH: 640px"><img src=a width='600' /><p style="max-width:700px"><td width="100%"><table>"#
            ),
            r#"<table hs-wide width="600"><td width=270><div hs-wide style="max-width:600px; WIDTH: 640px"><img hs-wide src=a width='600' /><p style="max-width:700px"><td width="100%"><table>"#
        );
        assert!(
            from_outside("<img alt=x src = 'https://x.id/a.gif'>")
                && from_outside("<td background=//x.id/b.png>")
        );
        assert!(from_outside(
            "<i style=\"background:url( 'http://x.id/a')\">"
        ));
        assert!(!from_outside(
            "<a href=\"https://x.id\">https://x.id</a><img src=\"cid:a\">"
        ));
        assert_eq!(local_date(0), "");
        let t = 1_798_081_200 - crate::util::local_offset() * 60;
        assert_eq!(local_date(t), "Kam, 24 Des 2026 03.00");
    }
}
