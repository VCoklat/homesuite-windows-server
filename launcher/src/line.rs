//! Where a device is, as far as its line to this PC goes: at home, on the same network, or somewhere else. Pictures
//! are made lighter for one that is away, and what is only fetched for later (the offline copy of Office, 70 MB)
//! waits for one that is at home.
//!
//! A phone often comes over Tailscale at home too. Tailscale knows then that it reaches the phone straight at an
//! address of this network, so it is asked (`tailscale status --json`), at most twice a minute.
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::{BodyExt, StreamBody};
use hyper::body::Frame;
use hyper::header::HeaderMap;
use hyper::{Method, Response};
use rand::RngCore;

use crate::util::hidden_command;
use crate::web::{empty, set, Handler};

const FRESH: Duration = Duration::from_secs(30);

fn tailscale(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]),
        IpAddr::V6(a) => a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// an address of a network at home: no way through the internet leads to it
fn private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local(),
        IpAddr::V6(a) => {
            a.is_loopback()
                || (a.segments()[0] & 0xfe00) == 0xfc00
                || (a.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// The device's own address: the connection's, or the one that this PC's own `tailscale serve` names.
fn device(remote: SocketAddr, h: &HeaderMap) -> IpAddr {
    let ip = remote.ip().to_canonical();
    if !ip.is_loopback() {
        return ip;
    }
    h.get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(',')
                .filter_map(|a| a.trim().parse::<IpAddr>().ok())
                .map(|a| a.to_canonical())
                .find(tailscale)
        })
        .unwrap_or(ip)
}

/// what Tailscale says about each of its devices: reached straight at an address of this network, or not
type Direct = HashMap<IpAddr, bool>;

fn read(status: &[u8]) -> Direct {
    let mut out = Direct::new();
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(status) else {
        return out;
    };
    for peer in v["Peer"].as_object().into_iter().flat_map(|m| m.values()) {
        // "CurAddr" is empty while a relay stands between, or while nothing is being sent
        let Ok(at) = peer["CurAddr"].as_str().unwrap_or("").parse::<SocketAddr>() else {
            continue;
        };
        for ip in peer["TailscaleIPs"].as_array().into_iter().flatten() {
            if let Some(ip) = ip.as_str().and_then(|s| s.parse::<IpAddr>().ok()) {
                out.insert(ip, private(&at.ip().to_canonical()));
            }
        }
    }
    out
}

fn ask_tailscale() -> Direct {
    let mut places = vec!["tailscale".to_string()];
    if cfg!(windows) {
        let base = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        places.insert(0, format!(r"{base}\Tailscale\tailscale.exe"));
    }
    for p in places {
        if let Ok(out) = hidden_command(&p).args(["status", "--json"]).output() {
            if out.status.success() {
                return read(&out.stdout);
            }
        }
    }
    Direct::new()
}

struct Known {
    at: Option<Instant>,
    asking: bool,
    direct: Direct,
}

fn known() -> &'static Mutex<Known> {
    static K: OnceLock<Mutex<Known>> = OnceLock::new();
    K.get_or_init(|| {
        Mutex::new(Known {
            at: None,
            asking: false,
            direct: Direct::new(),
        })
    })
}

/// Some(true) at home, Some(false) somewhere else, None when Tailscale cannot tell. Does not wait: what was learnt
/// last counts, and is renewed in the background.
fn at_home(ip: &IpAddr) -> Option<bool> {
    if !tailscale(ip) {
        return Some(private(ip));
    }
    let mut k = known().lock().unwrap();
    if !k.asking && k.at.map_or(true, |t| t.elapsed() > FRESH) {
        k.asking = true;
        std::thread::spawn(|| {
            let direct = ask_tailscale();
            let mut k = known().lock().unwrap();
            k.direct = direct;
            k.at = Some(Instant::now());
            k.asking = false;
        });
    }
    k.direct.get(ip).copied()
}

fn sparing(h: &HeaderMap) -> bool {
    h.get("save-data")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("on"))
        || h.get_all("cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .any(|c| c.trim() == "hs-hemat=1")
}

/// The device comes over Tailscale, and not from this network as far as is known.
/// One that asks to be spared counts as such wherever it is: a browser that saves data says so with "Save-Data: on",
/// Wrappli with a cookie (it knows a connection that is paid for by the megabyte, or slow).
pub fn away(remote: SocketAddr, h: &HeaderMap) -> bool {
    if sparing(h) {
        return true;
    }
    let ip = device(remote, h);
    tailscale(&ip) && at_home(&ip) != Some(true)
}

/// A piece that nothing between here and there can make smaller.
fn noise() -> Bytes {
    static N: OnceLock<Bytes> = OnceLock::new();
    N.get_or_init(|| {
        let mut b = vec![0u8; 64 << 10];
        rand::thread_rng().fill_bytes(&mut b);
        b.into()
    })
    .clone()
}

/// `/hs-line`, for a service worker that has something to fetch for later: `?near` tells, in x-hs-near, whether the
/// device is at home ("here": it is this PC); `?kb=128` sends that much to try the line with.
pub fn with_line(inner: Handler) -> Handler {
    std::sync::Arc::new(move |req, ctx| {
        if req.uri().path() != "/hs-line" || req.method() != Method::GET {
            return inner(req, ctx);
        }
        Box::pin(async move {
            let mut r = if req.uri().query() == Some("near") {
                let ip = device(ctx.remote, req.headers());
                let mut near = at_home(&ip);
                // Tailscale was not asked yet, or a while ago: its answer takes a moment
                for _ in 0..15 {
                    if !known().lock().unwrap().asking {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    near = at_home(&ip);
                }
                let mut r = Response::new(empty());
                set(
                    &mut r,
                    "x-hs-near",
                    match near {
                        _ if ip.to_canonical().is_loopback() => "here",
                        Some(true) => "yes",
                        Some(false) => "no",
                        None => "unknown",
                    },
                );
                r
            } else {
                let kb = req
                    .uri()
                    .query()
                    .and_then(|q| q.strip_prefix("kb="))
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(128)
                    .clamp(64, 4096);
                let pieces = futures_util::stream::iter(0..kb / 64)
                    .map(|_| Ok::<_, std::io::Error>(Frame::data(noise())));
                Response::new(BodyExt::boxed(StreamBody::new(pieces)))
            };
            set(&mut r, "content-type", "application/octet-stream");
            set(&mut r, "cache-control", "no-store");
            r
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::header::HeaderValue;

    #[test]
    fn who_asks_to_be_spared() {
        let home: SocketAddr = "192.168.1.7:5".parse().unwrap();
        let with = |k: &'static str, v: &'static str| {
            let mut h = HeaderMap::new();
            h.insert(k, v.parse().unwrap());
            away(home, &h)
        };
        assert!(with("save-data", "on") && with("cookie", "a=b; hs-hemat=1"));
        assert!(
            !with("save-data", "off")
                && !with("cookie", "hs-hemat=0")
                && !with("cookie", "x-hs-hemat=1")
        );
    }

    #[test]
    fn who_is_away() {
        let h = HeaderMap::new();
        let at = |s: &str| away(SocketAddr::new(s.parse().unwrap(), 5), &h);
        assert!(at("100.64.0.1") && at("100.101.2.3") && at("100.127.255.254"));
        assert!(at("::ffff:100.101.2.3") && at("fd7a:115c:a1e0::5"));
        assert!(!at("100.63.0.1") && !at("100.128.0.1") && !at("192.168.1.7") && !at("127.0.0.1"));
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", HeaderValue::from_static("100.90.1.2"));
        assert!(away("127.0.0.1:5".parse().unwrap(), &h));
        // only this PC's own tailscale is believed
        assert!(!away("192.168.1.7:5".parse().unwrap(), &h));
    }

    #[test]
    fn what_tailscale_tells() {
        let d = read(
            br#"{"Self":{"TailscaleIPs":["100.70.0.1"]},"Peer":{
            "a":{"TailscaleIPs":["100.70.0.2","fd7a:115c:a1e0::2"],"CurAddr":"192.168.1.23:41641","Relay":"sin"},
            "b":{"TailscaleIPs":["100.70.0.3"],"CurAddr":"114.10.20.30:3021","Relay":"sin"},
            "c":{"TailscaleIPs":["100.70.0.4"],"CurAddr":"","Relay":"sin"},
            "d":{"TailscaleIPs":["100.70.0.5"],"CurAddr":"[fd00:1::9]:41641"},
            "e":{"TailscaleIPs":null}}}"#,
        );
        let at = |s: &str| d.get(&s.parse::<IpAddr>().unwrap()).copied();
        assert_eq!(at("100.70.0.2"), Some(true));
        assert_eq!(at("fd7a:115c:a1e0::2"), Some(true));
        assert_eq!(at("100.70.0.3"), Some(false));
        assert_eq!(at("100.70.0.4"), None);
        assert_eq!(at("100.70.0.5"), Some(true));
        assert!(read(b"not json").is_empty() && read(br#"{"Peer":null}"#).is_empty());
    }

    #[test]
    fn networks_at_home() {
        let p = |s: &str| private(&s.parse().unwrap());
        assert!(
            p("192.168.1.2")
                && p("10.0.0.9")
                && p("172.20.1.1")
                && p("fe80::1")
                && p("fd12::3")
                && p("::1")
        );
        assert!(!p("100.70.0.2") && !p("8.8.8.8") && !p("2404:c0::1") && !p("172.32.0.1"));
    }
}
