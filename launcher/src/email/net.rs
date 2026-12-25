//! TLS to the mail servers, with the certificates Windows trusts and Mozilla's list.
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::client::TlsStream;

fn config() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        Arc::new(
            rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    })
    .clone()
}

pub async fn tls(host: &str, port: u16) -> Result<TlsStream<TcpStream>, String> {
    let name = ServerName::try_from(host.to_string()).map_err(|_| format!("{host}: bad name"))?;
    let mut addrs: Vec<_> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| format!("{host}: {e}"))?
        .collect();
    // IPv4 first: many home networks announce an IPv6 that leads nowhere
    addrs.sort_by_key(|a| a.is_ipv6());
    let mut why = format!("{host}: no address");
    for a in addrs.into_iter().take(4) {
        match timeout(Duration::from_secs(10), TcpStream::connect(a)).await {
            Ok(Ok(s)) => {
                let _ = s.set_nodelay(true);
                let tls = tokio_rustls::TlsConnector::from(config()).connect(name, s);
                return timeout(Duration::from_secs(20), tls)
                    .await
                    .map_err(|_| format!("{host}: no TLS answer"))?
                    .map_err(|e| format!("{host}: {e}"));
            }
            Ok(Err(e)) => why = format!("{host}: {e}"),
            Err(_) => why = format!("{host}: no answer"),
        }
    }
    Err(why)
}
