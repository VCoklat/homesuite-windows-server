//! Signs in to Telegram as one more device, shows what comes in, sends what is typed, and tells how much memory it takes.
//! What it shows stays in this window: nothing of it is written to a file but the sign-in itself (telegram.session).
use std::{io::Write, sync::Arc};

use grammers_client::{Client, SignInError, update::Update};
use grammers_mtsender::{SenderPool, UpdatesConfiguration};
use grammers_session::storages::SqliteSession;
use tokio::io::{AsyncBufReadExt, BufReader, Lines, Stdin};

type Any = Box<dyn std::error::Error + Send + Sync>;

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

async fn ask(lines: &mut Lines<BufReader<Stdin>>, what: &str) -> Result<String, Any> {
    print!("{what}: ");
    std::io::stdout().flush()?;
    Ok(lines
        .next_line()
        .await?
        .ok_or("tidak ada masukan")?
        .trim()
        .into())
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Any> {
    if std::env::args().any(|a| a == "--uji") {
        println!("RAM {}", memory());
        return Ok(());
    }
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    println!(
        "api_id dan api_hash Anda sendiri ada di https://my.telegram.org > API development tools"
    );
    let id: i32 = ask(&mut lines, "api_id").await?.parse()?;
    let session = Arc::new(SqliteSession::open("telegram.session").await?);
    let SenderPool {
        runner,
        updates,
        handle,
    } = SenderPool::new(Arc::clone(&session), id);
    let client = Client::new(handle.clone());
    let pool = tokio::spawn(runner.run());
    if !client.is_authorized().await? {
        let hash = ask(&mut lines, "api_hash").await?;
        let phone = ask(&mut lines, "nomor telepon (+62...)").await?;
        let token = client.request_login_code(&phone, &hash).await?;
        let code = ask(&mut lines, "kode yang dikirim Telegram").await?;
        match client.sign_in(&token, &code).await {
            Ok(_) => {}
            Err(SignInError::PasswordRequired(p)) => {
                let w = ask(
                    &mut lines,
                    "kata sandi verifikasi dua langkah (terlihat di layar)",
                )
                .await?;
                client.check_password(p, w).await?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    println!("Masuk. Perintah: kirim <nama pengguna> <pesan> | ram | keluar");
    let mut updates = client
        .stream_updates(updates, UpdatesConfiguration { catch_up: false })
        .await?;
    let mut came = 0u64;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            u = updates.next() => if let Update::NewMessage(m) = u? {
                came += 1;
                let room = m.peer().and_then(|p| p.name()).unwrap_or("?").to_string();
                let who = if m.outgoing() { "Anda" } else { m.sender().and_then(|p| p.name()).unwrap_or("") };
                println!("[{room}] {who}: {}", if m.text().is_empty() { "[bukan teks]" } else { m.text() });
            },
            l = lines.next_line() => {
                let Some(l) = l? else { break };
                let l = l.trim();
                match l.split_once(' ') {
                    _ if l == "keluar" => break,
                    _ if l == "ram" => println!("RAM {}, {came} pesan", memory()),
                    Some(("kirim", rest)) => {
                        let Some((to, text)) = rest.trim().split_once(' ') else { println!("kirim <nama pengguna> <pesan>"); continue };
                        let sent = async {
                            let peer = client.resolve_username(to.trim_start_matches('@')).await?.ok_or("tidak ketemu")?;
                            let at = peer.to_ref().await?.ok_or("tidak bisa dikirimi")?;
                            client.send_message(at, text).await?;
                            Ok::<_, Any>(())
                        };
                        match sent.await {
                            Ok(()) => println!("terkirim"),
                            Err(e) => println!("gagal: {e}"),
                        }
                    }
                    _ if l.is_empty() => {}
                    _ => println!("kirim <nama pengguna> <pesan> | ram | keluar"),
                }
            }
        }
    }
    updates.sync_update_state().await?;
    handle.quit();
    let _ = pool.await;
    Ok(())
}
