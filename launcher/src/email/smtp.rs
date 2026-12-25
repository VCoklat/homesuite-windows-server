//! Sends one mail (SMTP over TLS, port 465 as Gmail and Yahoo offer it).
use std::time::Duration;

use base64::Engine;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::client::TlsStream;

use super::imap::Error;

struct Smtp(BufReader<TlsStream<TcpStream>>);

impl Smtp {
    async fn answer(&mut self) -> Result<(u16, String), Error> {
        let mut text = String::new();
        loop {
            let mut line = vec![];
            let n = timeout(
                Duration::from_secs(120),
                (&mut self.0).take(8192).read_until(b'\n', &mut line),
            )
            .await
            .map_err(|_| Error::Net("no answer from the mail server".into()))?
            .map_err(|e| Error::Net(e.to_string()))?;
            if n == 0 {
                return Err(Error::Net("the mail server closed the connection".into()));
            }
            let line = String::from_utf8_lossy(&line).trim_end().to_string();
            text.push_str(line.get(4..).unwrap_or(""));
            if line.as_bytes().get(3) != Some(&b'-') {
                let code = line.get(..3).and_then(|c| c.parse().ok()).unwrap_or(0);
                return Ok((code, format!("{code} {text}")));
            }
            text.push(' ');
        }
    }

    async fn put(&mut self, b: &[u8]) -> Result<(), Error> {
        let io = self.0.get_mut();
        timeout(Duration::from_secs(300), async {
            io.write_all(b).await?;
            io.flush().await
        })
        .await
        .map_err(|_| Error::Net("the mail server takes nothing".into()))?
        .map_err(|e| Error::Net(e.to_string()))
    }

    async fn cmd(&mut self, line: &str, want: u16) -> Result<(), Error> {
        self.put(format!("{line}\r\n").as_bytes()).await?;
        self.expect(want).await
    }

    async fn expect(&mut self, want: u16) -> Result<(), Error> {
        let (code, text) = self.answer().await?;
        if code / 100 == want / 100 {
            Ok(())
        } else if code / 100 == 4 || code == 0 {
            Err(Error::Net(text))
        } else {
            Err(Error::No(text))
        }
    }
}

/// a line that starts with a dot gets one more, so it cannot be taken for the end
fn dotted(mail: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(mail.len() + 64);
    let mut start = true;
    for &b in mail {
        if start && b == b'.' {
            out.push(b'.');
        }
        out.push(b);
        start = b == b'\n';
    }
    if !out.ends_with(b"\r\n") {
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    out
}

/// an address that can stand in a command
pub fn plain_address(a: &str) -> bool {
    let ok =
        |c: char| c.is_ascii_graphic() && !matches!(c, '<' | '>' | '(' | ')' | ',' | ';' | '"');
    a.len() < 255
        && a.chars().all(ok)
        && a.split_once('@')
            .is_some_and(|(l, d)| !l.is_empty() && d.contains('.') && !d.contains('@'))
}

pub async fn send(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    to: &[String],
    mail: &[u8],
) -> Result<(), Error> {
    let mut s = Smtp(BufReader::new(
        super::net::tls(host, port).await.map_err(Error::Net)?,
    ));
    s.expect(220).await?;
    s.cmd("EHLO homesuite", 250).await?;
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("\0{user}\0{pass}"));
    s.cmd(&format!("AUTH PLAIN {auth}"), 235).await?;
    s.cmd(&format!("MAIL FROM:<{user}>"), 250).await?;
    for a in to {
        s.cmd(&format!("RCPT TO:<{a}>"), 250).await?;
    }
    s.cmd("DATA", 354).await?;
    s.put(&dotted(mail)).await?;
    s.expect(250).await?;
    let _ = s.put(b"QUIT\r\n").await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_are_doubled() {
        assert_eq!(dotted(b".a\r\n..b\r\nc."), b"..a\r\n...b\r\nc.\r\n.\r\n");
        assert_eq!(dotted(b"a\r\n"), b"a\r\n.\r\n");
    }

    #[test]
    fn addresses() {
        assert!(plain_address("a.b+c@contoh.co.id"));
        for bad in [
            "a",
            "a@b",
            "a@b.c>\r\nRCPT TO:<x@y.z",
            "a b@c.d",
            "@c.d",
            "a@b@c.d",
        ] {
            assert!(!plain_address(bad), "{bad}");
        }
    }
}
