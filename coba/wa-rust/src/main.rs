//! Links as one more device of WhatsApp, shows what comes in, sends what is typed, and tells how much memory it takes.
//! What it shows stays in this window: nothing of it is written to a file but the sign-in itself (whatsapp.db).
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::io::{AsyncBufReadExt, BufReader};
use whatsapp_rust::prelude::*;

static CAME: AtomicU64 = AtomicU64::new(0);

fn memory() -> String {
    use sysinfo::{ProcessesToUpdate, System, get_current_pid};
    let Ok(pid) = get_current_pid() else {
        return "?".into();
    };
    let mut s = System::new();
    s.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    s.process(pid)
        .map_or("?".into(), |p| format!("{} MB", p.memory() >> 20))
}

fn qr(code: &str) -> String {
    use qrcode::render::unicode::Dense1x2;
    match qrcode::QrCode::new(code) {
        Ok(q) => q
            .render::<Dense1x2>()
            .dark_color(Dense1x2::Light)
            .light_color(Dense1x2::Dark)
            .build(),
        Err(e) => e.to_string(),
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|a| a == "--uji") {
        println!("{}\nRAM {}", qr("uji"), memory());
        return Ok(());
    }
    let bot = Bot::builder()
        .with_backend(SqliteStore::open("whatsapp.db").await?)
        .on_qr_code(|code, _| async move {
            println!("\nWhatsApp di HP > Perangkat tertaut > Tautkan perangkat:\n{}", qr(&code));
        })
        .on_connected(|_| async { println!("Tersambung. Perintah: kirim <nomor 62...> <pesan> | ram | keluar") })
        .on_logged_out(|_| async { println!("Tautannya dilepas dari HP.") })
        .on_message(|ctx| async move {
            CAME.fetch_add(1, Ordering::Relaxed);
            let who = if ctx.info.source.is_from_me { "Anda".to_string() } else { ctx.info.push_name.to_string() };
            println!("{who}: {}", ctx.message.text_content().unwrap_or("[bukan teks]"));
        })
        .build()
        .await?;
    let client = bot.client();
    let mut handle = bot.spawn();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            _ = &mut handle => break,
            _ = tokio::signal::ctrl_c() => break,
            l = lines.next_line() => {
                let Ok(Some(l)) = l else { break };
                let l = l.trim();
                match l.split_once(' ') {
                    _ if l == "keluar" => break,
                    _ if l == "ram" => println!("RAM {}, {} pesan masuk", memory(), CAME.load(Ordering::Relaxed)),
                    Some(("kirim", rest)) => {
                        let Some((to, text)) = rest.trim().split_once(' ') else { println!("kirim <nomor> <pesan>"); continue };
                        let digits: String = to.chars().filter(char::is_ascii_digit).collect();
                        let Ok(jid) = format!("{digits}@s.whatsapp.net").parse::<Jid>() else { println!("nomornya salah"); continue };
                        match client.send_message(jid, wa::Message::text(text)).await {
                            Ok(_) => println!("terkirim"),
                            Err(e) => println!("gagal: {e}"),
                        }
                    }
                    _ if l.is_empty() => {}
                    _ => println!("kirim <nomor> <pesan> | ram | keluar"),
                }
            }
        }
    }
    handle.shutdown().await;
    Ok(())
}
