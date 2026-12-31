use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Cursor;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use rcgen::{CertificateParams, KeyPair, PKCS_ECDSA_P256_SHA256, SanType, date_time_ymd};
use sha2::{Digest, Sha256};

pub const CERT_FILE: &str = "cert.pem";
pub const KEY_FILE: &str = "key.pem";

#[derive(Clone, Debug)]
pub struct Identity {
    cert_pem: String,
    key_pem: String,
    fingerprint: [u8; 32],
}

impl Identity {
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }

    pub fn fingerprint_hex(&self) -> String {
        hex(&self.fingerprint)
    }

    pub fn display_prefix(&self) -> String {
        let text = &self.fingerprint_hex()[..16];
        format!(
            "{}-{}-{}-{}",
            &text[0..4],
            &text[4..8],
            &text[8..12],
            &text[12..16]
        )
    }

    pub fn server_config(&self) -> Result<rustls::ServerConfig> {
        let mut cert_reader = Cursor::new(self.cert_pem.as_bytes());
        let certs: Vec<_> = rustls_pemfile::certs(&mut cert_reader)
            .collect::<Result<Vec<_>, _>>()
            .context("parse certificate PEM")?;
        let cert = certs
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("certificate PEM has no certificate"))?;
        let mut key_reader = Cursor::new(self.key_pem.as_bytes());
        let key = rustls_pemfile::private_key(&mut key_reader)
            .context("parse private key PEM")?
            .ok_or_else(|| anyhow!("private key PEM is empty"))?;
        let config = rustls::ServerConfig::builder_with_provider(
            rustls::crypto::aws_lc_rs::default_provider().into(),
        )
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("enable TLS 1.3")?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .context("build TLS server config")?;
        Ok(config)
    }
}

pub fn load_or_create(dir: &Path, dns_names: &[&str], ips: &[IpAddr]) -> Result<Identity> {
    let cert_path = dir.join(CERT_FILE);
    let key_path = dir.join(KEY_FILE);
    if cert_path.exists() && key_path.exists() {
        return load(dir);
    }
    generate_and_store(dir, dns_names, ips)
}

pub fn load(dir: &Path) -> Result<Identity> {
    let cert_path = dir.join(CERT_FILE);
    let key_path = dir.join(KEY_FILE);
    let cert_pem =
        fs::read_to_string(&cert_path).with_context(|| format!("read {}", cert_path.display()))?;
    let key_pem =
        fs::read_to_string(&key_path).with_context(|| format!("read {}", key_path.display()))?;
    let fingerprint = fingerprint_from_pem(&cert_pem)?;
    Ok(Identity {
        cert_pem,
        key_pem,
        fingerprint,
    })
}

pub fn regenerate(dir: &Path, dns_names: &[&str], ips: &[IpAddr]) -> Result<Identity> {
    generate_and_store(dir, dns_names, ips)
}

fn generate_and_store(dir: &Path, dns_names: &[&str], ips: &[IpAddr]) -> Result<Identity> {
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;

    let mut params = CertificateParams::new(Vec::<String>::new())?;
    params.not_before = date_time_ymd(2026, 1, 1);
    params.not_after = date_time_ymd(2036, 1, 1);
    params.subject_alt_names = dns_names
        .iter()
        .copied()
        .chain(std::iter::once("localhost"))
        .map(|name| {
            let dns: rcgen::string::Ia5String = name
                .try_into()
                .with_context(|| format!("invalid DNS SAN {name}"))?;
            Ok(SanType::DnsName(dns))
        })
        .collect::<Result<Vec<_>>>()?;
    for ip in ips {
        params.subject_alt_names.push(SanType::IpAddress(*ip));
    }
    if !params
        .subject_alt_names
        .iter()
        .any(|san| matches!(san, SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST))))
    {
        params
            .subject_alt_names
            .push(SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    }
    if !params
        .subject_alt_names
        .iter()
        .any(|san| matches!(san, SanType::IpAddress(IpAddr::V6(Ipv6Addr::LOCALHOST))))
    {
        params
            .subject_alt_names
            .push(SanType::IpAddress(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    }

    let key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
    let cert = params.self_signed(&key_pair)?;
    let cert_pem = cert.pem();
    let key_pem = key_pair.serialize_pem();
    let fingerprint = Sha256::digest(cert.der().as_ref()).into();

    write_atomic(&dir.join(CERT_FILE), cert_pem.as_bytes(), 0o600)?;
    write_atomic(&dir.join(KEY_FILE), key_pem.as_bytes(), 0o600)?;
    Ok(Identity {
        cert_pem,
        key_pem,
        fingerprint,
    })
}

fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(mode)
        .open(&tmp)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.sync_all()?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn fingerprint_from_pem(cert_pem: &str) -> Result<[u8; 32]> {
    let mut reader = Cursor::new(cert_pem.as_bytes());
    let cert = rustls_pemfile::certs(&mut reader)
        .next()
        .transpose()?
        .ok_or_else(|| anyhow!("certificate PEM has no certificate"))?;
    Ok(Sha256::digest(cert.as_ref()).into())
}

#[derive(Debug)]
struct PinnedVerifier {
    fingerprint: [u8; 32],
}

impl rustls::client::danger::ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let digest: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if digest == self.fingerprint {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("certificate pin mismatch".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is disabled".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let provider = rustls::crypto::aws_lc_rs::default_provider();
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::aws_lc_rs::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

impl fmt::Display for PinnedVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PinnedVerifier")
    }
}

pub fn pinned_client_config(fingerprint_hex: &str) -> Result<rustls::ClientConfig> {
    let bytes = decode_hex(fingerprint_hex)?;
    let fingerprint: [u8; 32] = bytes
        .try_into()
        .map_err(|_| anyhow!("fingerprint must be 32 bytes"))?;
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(provider.into())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("enable TLS 1.3")?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedVerifier { fingerprint }))
        .with_no_client_auth();
    Ok(config)
}

fn decode_hex(text: &str) -> Result<Vec<u8>> {
    let clean: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if clean.len() % 2 != 0 {
        return Err(anyhow!("hex string has odd length"));
    }
    (0..clean.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&clean[index..index + 2], 16)
                .map_err(|_| anyhow!("invalid hex fingerprint"))
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    const TABLE: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(TABLE[(byte >> 4) as usize] as char);
        out.push(TABLE[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("pipit-tls-{name}-{}-{stamp}", std::process::id()))
    }

    #[test]
    fn generates_reloads_and_regenerates() {
        let dir = temp_dir("basic");
        let ip = IpAddr::V4(Ipv4Addr::new(100, 64, 1, 2));
        let first = load_or_create(&dir, &["pipit.example"], &[ip]).unwrap();
        assert_eq!(first.fingerprint().len(), 32);
        assert_eq!(first.display_prefix().len(), 19);
        assert!(first.server_config().is_ok());

        let again = load(&dir).unwrap();
        assert_eq!(again.fingerprint_hex(), first.fingerprint_hex());

        let next = regenerate(&dir, &["pipit.example"], &[ip]).unwrap();
        assert_ne!(next.fingerprint_hex(), first.fingerprint_hex());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stores_private_state_with_restricted_permissions() {
        let dir = temp_dir("perms");
        let identity = load_or_create(&dir, &["localhost"], &[]).unwrap();
        assert!(!identity.fingerprint_hex().is_empty());
        let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        let cert_mode = fs::metadata(dir.join(CERT_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let key_mode = fs::metadata(dir.join(KEY_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(cert_mode, 0o600);
        assert_eq!(key_mode, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }
}
