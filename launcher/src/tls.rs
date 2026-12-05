//! The local certificate authority (data/caddy/pki/authorities/local/root.crt, the same file and key
//! earlier versions made with Caddy, so devices that trust it keep trusting it) and the certificates
//! it signs, made on the fly for whatever name or address a device uses.
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, DnValue,
    ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose, SanType, PKCS_ECDSA_P256_SHA256,
};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

use crate::say;

pub struct Ca {
    cert: rcgen::Certificate,
    key: KeyPair,
    pub root_pem_path: PathBuf,
}

pub fn ca_dir(data: &Path) -> PathBuf {
    data.join("caddy")
        .join("pki")
        .join("authorities")
        .join("local")
}

impl Ca {
    pub fn load_or_create(data: &Path) -> Result<Ca, String> {
        let dir = ca_dir(data);
        let crt = dir.join("root.crt");
        let keyf = dir.join("root.key");
        if crt.exists() && keyf.exists() {
            let cert_pem = fs::read_to_string(&crt).map_err(|e| e.to_string())?;
            let key_pem = fs::read_to_string(&keyf).map_err(|e| e.to_string())?;
            let key = load_key(&key_pem)?;
            let params = CertificateParams::from_ca_cert_pem(&cert_pem)
                .map_err(|e| format!("root.crt: {e}"))?;
            // the same subject and key: what this signs chains to the root.crt the devices trust
            let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
            return Ok(Ca {
                cert,
                key,
                root_pem_path: crt,
            });
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|e| e.to_string())?;
        let mut p = CertificateParams::default();
        let mut dn = DistinguishedName::new();
        dn.push(
            DnType::CommonName,
            DnValue::PrintableString("HomeSuite Local Root".try_into().unwrap()),
        );
        p.distinguished_name = dn;
        p.is_ca = IsCa::Ca(BasicConstraints::Constrained(1));
        p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let now = time_now();
        p.not_before = now - std::time::Duration::from_secs(86400);
        p.not_after = now + std::time::Duration::from_secs(3650 * 86400);
        let cert = p.self_signed(&key).map_err(|e| e.to_string())?;
        fs::write(&crt, cert.pem()).map_err(|e| e.to_string())?;
        fs::write(&keyf, key.serialize_pem()).map_err(|e| e.to_string())?;
        say!(
            "launcher",
            "made a new local certificate authority: {}",
            crt.display()
        );
        Ok(Ca {
            cert,
            key,
            root_pem_path: crt,
        })
    }

    /// a server certificate for these names and addresses
    pub fn issue(&self, names: &[String]) -> Result<CertifiedKey, String> {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|e| e.to_string())?;
        let mut p = CertificateParams::default();
        let mut dn = DistinguishedName::new();
        dn.push(
            DnType::CommonName,
            names.first().cloned().unwrap_or_else(|| "localhost".into()),
        );
        p.distinguished_name = dn;
        p.subject_alt_names = names
            .iter()
            .filter_map(|n| match n.parse::<std::net::IpAddr>() {
                Ok(ip) => Some(SanType::IpAddress(ip)),
                Err(_) => n.clone().try_into().ok().map(SanType::DnsName),
            })
            .collect();
        p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        p.use_authority_key_identifier_extension = true;
        let now = time_now();
        p.not_before = now - std::time::Duration::from_secs(86400);
        // Apple accepts at most 825 days from a root a person installed
        p.not_after = now + std::time::Duration::from_secs(397 * 86400);
        let cert = p
            .signed_by(&key, &self.cert, &self.key)
            .map_err(|e| e.to_string())?;
        let der_key = rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into());
        let signer =
            rustls::crypto::ring::sign::any_supported_type(&der_key).map_err(|e| e.to_string())?;
        Ok(CertifiedKey::new(vec![cert.der().clone()], signer))
    }
}

fn time_now() -> time::OffsetDateTime {
    time::OffsetDateTime::now_utc()
}

/// root.key as Caddy wrote it (SEC1 "EC PRIVATE KEY") or as this program does (PKCS#8)
fn load_key(pem: &str) -> Result<KeyPair, String> {
    if pem.contains("BEGIN PRIVATE KEY") {
        return KeyPair::from_pem(pem).map_err(|e| format!("root.key: {e}"));
    }
    let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    use base64::Engine;
    let sec1 = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("root.key: {e}"))?;
    let pkcs8 = sec1_p256_to_pkcs8(&sec1).ok_or("root.key: not a P-256 EC key")?;
    KeyPair::try_from(pkcs8.as_slice()).map_err(|e| format!("root.key: {e}"))
}

fn der_len(n: usize) -> Vec<u8> {
    if n < 0x80 {
        vec![n as u8]
    } else if n < 0x100 {
        vec![0x81, n as u8]
    } else {
        vec![0x82, (n >> 8) as u8, n as u8]
    }
}

fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    v.extend(der_len(body.len()));
    v.extend_from_slice(body);
    v
}

/// reads one DER element at `i`: (tag, body, next index)
fn der_read(b: &[u8], i: usize) -> Option<(u8, &[u8], usize)> {
    let tag = *b.get(i)?;
    let l0 = *b.get(i + 1)? as usize;
    let (len, start) = if l0 < 0x80 {
        (l0, i + 2)
    } else {
        let n = l0 & 0x7f;
        let mut len = 0usize;
        for k in 0..n {
            len = len << 8 | *b.get(i + 2 + k)? as usize;
        }
        (len, i + 2 + n)
    };
    Some((tag, b.get(start..start + len)?, start + len))
}

/// SEC1 ECPrivateKey (with curve parameters) to a PKCS#8 PrivateKeyInfo that ring reads
fn sec1_p256_to_pkcs8(sec1: &[u8]) -> Option<Vec<u8>> {
    let (t, seq, _) = der_read(sec1, 0)?;
    if t != 0x30 {
        return None;
    }
    let (_, _ver, i) = der_read(seq, 0)?;
    let (t, priv_key, mut i) = der_read(seq, i)?;
    if t != 0x04 {
        return None;
    }
    let mut public = None;
    while i < seq.len() {
        let (t, body, n) = der_read(seq, i)?;
        if t == 0xa1 {
            public = Some(body.to_vec());
        }
        i = n;
    }
    let mut inner = der(0x02, &[1]);
    inner.extend(der(0x04, priv_key));
    if let Some(p) = public {
        inner.extend(der(0xa1, &p));
    }
    let ec_priv = der(0x30, &inner);
    let alg = der(
        0x30,
        &[
            der(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01]),
            der(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]),
        ]
        .concat(),
    );
    let mut body = der(0x02, &[0]);
    body.extend(alg);
    body.extend(der(0x04, &ec_priv));
    Some(der(0x30, &body))
}

/// picks (or makes) the certificate for each connection: the name the device asked for, or for a bare
/// address, one certificate with every address of this PC
pub struct Resolver {
    ca: Ca,
    default_names: Vec<String>,
    default: Arc<CertifiedKey>,
    cache: Mutex<HashMap<String, Arc<CertifiedKey>>>,
}

impl std::fmt::Debug for Resolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Resolver")
    }
}

impl Resolver {
    pub fn new(ca: Ca, names: Vec<String>) -> Result<Resolver, String> {
        let default = Arc::new(ca.issue(&names)?);
        Ok(Resolver {
            ca,
            default_names: names,
            default,
            cache: Mutex::new(HashMap::new()),
        })
    }
}

impl ResolvesServerCert for Resolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let Some(name) = hello.server_name().map(|s| s.to_ascii_lowercase()) else {
            return Some(self.default.clone());
        };
        if self.default_names.iter().any(|n| *n == name) {
            return Some(self.default.clone());
        }
        let mut cache = self.cache.lock().unwrap();
        if let Some(c) = cache.get(&name) {
            return Some(c.clone());
        }
        if cache.len() > 200
            || name.len() > 253
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return Some(self.default.clone());
        }
        let mut names = vec![name.clone()];
        names.extend(self.default_names.iter().cloned());
        match self.ca.issue(&names) {
            Ok(c) => {
                let c = Arc::new(c);
                cache.insert(name, c.clone());
                Some(c)
            }
            Err(_) => Some(self.default.clone()),
        }
    }
}

#[allow(deprecated)]
pub fn server_config(resolver: Arc<Resolver>) -> Arc<rustls::ServerConfig> {
    let mut c = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_cert_resolver(resolver);
    c.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Arc::new(c)
}
