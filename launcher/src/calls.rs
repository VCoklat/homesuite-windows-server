//! The sound of calls. The WhatsApp bridge makes them (build/whatsapp), the chat page speaks and listens over WebRTC.
//! Its packets come to one UDP port of this program, which the firewall knows already, and go on to the bridge here
//! on this PC. The bridge knows who may speak: each connection has a password of its own and is encrypted. Here, only
//! what looks like the beginning of one opens a way. Where UDP does not get through (some networks, or a firewall
//! rule for TCP alone), the browser sends the same packets over TCP to the chat's own port.
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpStream, UdpSocket};

use crate::util::{self, now_secs};

/// a way is closed when nothing came through it for so long
const IDLE: u64 = 60;
const MOST: usize = 64;

struct Way {
    inside: Arc<UdpSocket>,
    used: Arc<AtomicU64>,
}

type Ways = Arc<Mutex<HashMap<SocketAddr, Way>>>;

/// a STUN binding request: what a browser sends first
fn begins(p: &[u8]) -> bool {
    p.len() >= 20 && p[..2] == [0, 1] && p[4..8] == [0x21, 0x12, 0xa4, 0x42]
}

pub async fn relay(outside: SocketAddr, inside: u16) -> io::Result<()> {
    let out = Arc::new(UdpSocket::bind(outside).await?);
    let ways: Ways = Default::default();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 2048];
        loop {
            // (Windows reports here that somebody we answered is gone)
            let Ok((n, from)) = out.recv_from(&mut buf).await else {
                tokio::time::sleep(Duration::from_millis(5)).await;
                continue;
            };
            let known = ways.lock().unwrap().get(&from).map(|w| {
                w.used.store(now_secs(), Ordering::Relaxed);
                w.inside.clone()
            });
            let way = match known {
                Some(w) => w,
                None if begins(&buf[..n]) => match open(&ways, &out, from, inside).await {
                    Some(w) => w,
                    None => continue,
                },
                None => continue,
            };
            let _ = way.send(&buf[..n]).await;
        }
    });
    Ok(())
}

/// sound that comes over the page's own port
pub async fn pass_on(mut from: TcpStream, inside: u16) {
    if let Ok(mut to) = TcpStream::connect((Ipv4Addr::LOCALHOST, inside)).await {
        let _ = to.set_nodelay(true);
        let _ = tokio::io::copy_bidirectional(&mut from, &mut to).await;
    }
}

async fn open(
    ways: &Ways,
    out: &Arc<UdpSocket>,
    from: SocketAddr,
    inside: u16,
) -> Option<Arc<UdpSocket>> {
    if ways.lock().unwrap().len() >= MOST {
        return None;
    }
    let s = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.ok()?);
    s.connect((Ipv4Addr::LOCALHOST, inside)).await.ok()?;
    let used = Arc::new(AtomicU64::new(now_secs()));
    ways.lock().unwrap().insert(
        from,
        Way {
            inside: s.clone(),
            used: used.clone(),
        },
    );
    let (ways, out, way) = (ways.clone(), out.clone(), s.clone());
    tokio::spawn(async move {
        let mut buf = vec![0u8; 2048];
        loop {
            match tokio::time::timeout(Duration::from_secs(IDLE / 4), way.recv(&mut buf)).await {
                Ok(Ok(n)) => {
                    used.store(now_secs(), Ordering::Relaxed);
                    let _ = out.send_to(&buf[..n], from).await;
                }
                Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(50)).await,
                Err(_) => {}
            }
            if now_secs().saturating_sub(used.load(Ordering::Relaxed)) > IDLE {
                ways.lock().unwrap().remove(&from);
                return;
            }
        }
    });
    Some(s)
}

/// the addresses under which a page can reach this PC, the one it used first
pub async fn ways_here(used: SocketAddr) -> String {
    let all = tokio::task::spawn_blocking(util::local_addresses)
        .await
        .unwrap_or_default();
    order(used.ip(), &all)
}

fn order(used: IpAddr, all: &[String]) -> String {
    let mut ways: Vec<String> = vec![];
    if !used.is_loopback() && !used.is_unspecified() {
        ways.push(used.to_canonical().to_string());
    }
    let (here, others): (Vec<&String>, Vec<&String>) = all
        .iter()
        .filter(|a| util::is_ipv4(a))
        .partition(|a| *a == "127.0.0.1");
    for a in others.into_iter().chain(here) {
        if !ways.contains(a) {
            ways.push(a.clone());
        }
    }
    ways.retain(|a| util::is_ipv4(a));
    ways.truncate(8);
    ways.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_that_was_used_comes_first() {
        let all: Vec<String> = [
            "localhost",
            "127.0.0.1",
            "pc",
            "192.168.1.5",
            "100.101.102.103",
        ]
        .map(String::from)
        .to_vec();
        let o = |a: &str| order(a.parse().unwrap(), &all);
        assert_eq!(
            o("100.101.102.103"),
            "100.101.102.103,192.168.1.5,127.0.0.1"
        );
        assert_eq!(o("127.0.0.1"), "192.168.1.5,100.101.102.103,127.0.0.1");
        assert_eq!(
            o("::ffff:192.168.1.5"),
            "192.168.1.5,100.101.102.103,127.0.0.1"
        );
    }

    #[tokio::test]
    async fn packets_go_through_and_back() {
        let bridge = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let free = UdpSocket::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap();
        relay(free, bridge.local_addr().unwrap().port())
            .await
            .unwrap();
        let start = |id: u8| {
            let mut p = vec![0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42];
            p.extend([id; 12]);
            p
        };
        let (a, b) = (
            UdpSocket::bind("127.0.0.1:0").await.unwrap(),
            UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        );
        let mut buf = [0u8; 100];
        // a stranger's packet opens nothing
        a.send_to(b"halo", free).await.unwrap();
        a.send_to(&start(1), free).await.unwrap();
        let (n, from_a) = bridge.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &start(1)[..]);
        b.send_to(&start(2), free).await.unwrap();
        let (n, from_b) = bridge.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &start(2)[..]);
        assert_ne!(from_a, from_b);
        bridge.send_to(b"untuk a", from_a).await.unwrap();
        bridge.send_to(b"untuk b", from_b).await.unwrap();
        let (n, back) = a.recv_from(&mut buf).await.unwrap();
        assert_eq!((&buf[..n], back), (&b"untuk a"[..], free));
        let (n, _) = b.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"untuk b");
        a.send_to(b"lagi", free).await.unwrap();
        let (n, again) = bridge.recv_from(&mut buf).await.unwrap();
        assert_eq!((&buf[..n], again), (&b"lagi"[..], from_a));
    }
}
