use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use p256::ecdsa::{
    Signature, SigningKey, VerifyingKey,
    signature::hazmat::{PrehashSigner, PrehashVerifier},
};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::pkcs8::{DecodePublicKey, EncodePublicKey};
use rand::{RngExt, rng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PAIRING_WINDOW_SECS: u64 = 5 * 60;
pub const PAIRING_MAX_WRONG: u8 = 5;
pub const NONCE_TTL_SECS: u64 = 30;
pub const LOCKOUT_WINDOW_SECS: u64 = 60;
pub const LOCKOUT_SECS: u64 = 15 * 60;
pub const LOCKOUT_MAX_FAILURES: usize = 5;
pub const LOCKOUT_MAX_KEYS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingResult {
    Ok,
    Wrong,
    Closed,
    Expired,
}

pub struct PairingWindow {
    code: String,
    expires_at: Instant,
    attempts_left: u8,
    active: bool,
}

impl PairingWindow {
    pub fn new(now: Instant) -> Self {
        let code = format!("{:06}", rng().random_range(0..1_000_000));
        Self::with_code(code, now)
    }

    pub fn with_code(code: impl Into<String>, now: Instant) -> Self {
        Self {
            code: code.into(),
            expires_at: now + Duration::from_secs(PAIRING_WINDOW_SECS),
            attempts_left: PAIRING_MAX_WRONG,
            active: true,
        }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn active(&self, now: Instant) -> bool {
        self.active && now < self.expires_at
    }

    pub fn expires_in(&self, now: Instant) -> Option<u64> {
        (self.active && now < self.expires_at)
            .then(|| self.expires_at.saturating_duration_since(now).as_secs())
    }

    pub fn cancel(&mut self) {
        self.active = false;
    }

    pub fn verify(&mut self, candidate: &str, now: Instant) -> PairingResult {
        if !self.active {
            return PairingResult::Closed;
        }
        if now >= self.expires_at {
            self.active = false;
            return PairingResult::Expired;
        }
        if constant_time_eq(self.code.as_bytes(), candidate.as_bytes()) {
            self.active = false;
            return PairingResult::Ok;
        }
        self.attempts_left = self.attempts_left.saturating_sub(1);
        if self.attempts_left == 0 {
            self.active = false;
        }
        PairingResult::Wrong
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (left, right) in a.iter().zip(b) {
        diff |= left ^ right;
    }
    diff == 0
}

pub fn generate_device_id() -> String {
    let mut bytes = [0u8; 16];
    rng().fill(&mut bytes);
    hex(&bytes)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub device_id: String,
    pub device_name: String,
    pub public_key: Vec<u8>,
    pub added_at: u64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Allowlist {
    devices: Vec<DeviceRecord>,
}

impl Allowlist {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&text)?)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_atomic(path, serde_json::to_vec_pretty(self)?.as_slice(), 0o600)
    }

    pub fn add(&mut self, device_name: &str, public_key: Vec<u8>, now: u64) -> DeviceRecord {
        self.devices.retain(|device| device.public_key != public_key);
        let record = DeviceRecord {
            device_id: generate_device_id(),
            device_name: device_name.to_owned(),
            public_key,
            added_at: now,
        };
        self.devices.push(record.clone());
        record
    }

    pub fn remove(&mut self, device_id: &str) -> bool {
        let before = self.devices.len();
        self.devices.retain(|device| device.device_id != device_id);
        self.devices.len() != before
    }

    pub fn find(&self, device_id: &str) -> Option<&DeviceRecord> {
        self.devices
            .iter()
            .find(|device| device.device_id == device_id)
    }

    pub fn devices(&self) -> &[DeviceRecord] {
        &self.devices
    }

    pub fn len(&self) -> usize {
        self.devices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }
}

pub fn public_key_fingerprint(spki_der: &[u8]) -> String {
    hex(&Sha256::digest(spki_der))
}

pub fn ip_key(ip: &str) -> String {
    format!("ip:{ip}")
}

pub struct NonceStore {
    nonce: Option<(String, Instant)>,
}

impl Default for NonceStore {
    fn default() -> Self {
        Self::new()
    }
}

impl NonceStore {
    pub fn new() -> Self {
        Self { nonce: None }
    }

    pub fn issue(&mut self, now: Instant) -> String {
        let mut bytes = [0u8; 32];
        rng().fill(&mut bytes);
        let nonce = URL_SAFE_NO_PAD.encode(bytes);
        self.nonce = Some((nonce.clone(), now + Duration::from_secs(NONCE_TTL_SECS)));
        nonce
    }

    pub fn consume(&mut self, candidate: &str, now: Instant) -> bool {
        let Some((nonce, expires_at)) = self.nonce.as_ref() else {
            return false;
        };
        let valid = now <= *expires_at && constant_time_eq(nonce.as_bytes(), candidate.as_bytes());
        if valid {
            self.nonce = None;
        }
        valid
    }
}

pub fn auth_digest(nonce: &str) -> [u8; 32] {
    let mut data = Vec::with_capacity(13 + nonce.len());
    data.extend_from_slice(b"pipit-auth-v1");
    data.extend_from_slice(nonce.as_bytes());
    Sha256::digest(&data).into()
}

pub fn valid_public_key(spki_der: &[u8]) -> bool {
    p256::PublicKey::from_public_key_der(spki_der).is_ok()
}

pub fn verify_proof(nonce: &str, spki_der: &[u8], signature_der: &[u8]) -> bool {
    let Ok(signature) = Signature::from_der(signature_der) else {
        return false;
    };
    let Ok(public_key) = p256::PublicKey::from_public_key_der(spki_der) else {
        return false;
    };
    let Ok(verifying_key) =
        VerifyingKey::from_sec1_bytes(public_key.to_sec1_point(false).as_bytes())
    else {
        return false;
    };
    verifying_key
        .verify_prehash(&auth_digest(nonce), &signature)
        .is_ok()
}

pub fn sign_proof(signing_key: &SigningKey, nonce: &str) -> Result<Vec<u8>> {
    let signature: Signature = signing_key
        .sign_prehash(&auth_digest(nonce))
        .map_err(|_| anyhow!("sign auth proof"))?;
    Ok(signature.to_der().as_bytes().to_vec())
}

pub fn public_key_der(signing_key: &SigningKey) -> Result<Vec<u8>> {
    Ok(signing_key
        .verifying_key()
        .to_public_key_der()
        .map_err(|_| anyhow!("encode public key"))?
        .as_bytes()
        .to_vec())
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct LockEntry {
    failures: Vec<u64>,
    locked_until: Option<u64>,
    last_failure: u64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Lockout {
    entries: BTreeMap<String, LockEntry>,
}

impl Lockout {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&text)?)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_atomic(path, serde_json::to_vec_pretty(self)?.as_slice(), 0o600)
    }

    pub fn check(&self, key: &str, now: u64) -> Result<(), u64> {
        match self.entries.get(key).and_then(|entry| entry.locked_until) {
            Some(until) if until > now => Err(until - now),
            _ => Ok(()),
        }
    }

    pub fn record_failure(&mut self, key: &str, now: u64) -> Result<(), u64> {
        let entry = self.entries.entry(key.to_owned()).or_default();
        entry
            .failures
            .retain(|time| now.saturating_sub(*time) < LOCKOUT_WINDOW_SECS);
        entry.failures.push(now);
        entry.last_failure = now;
        if entry.failures.len() >= LOCKOUT_MAX_FAILURES {
            entry.locked_until = Some(now + LOCKOUT_SECS);
        }
        let mut locked_for = entry
            .locked_until
            .filter(|until| *until > now)
            .map(|until| until - now);
        self.cap_keys();
        if locked_for.is_none() {
            locked_for = self
                .entries
                .get(key)
                .and_then(|entry| entry.locked_until)
                .filter(|until| *until > now)
                .map(|until| until - now);
        }
        match locked_for {
            Some(retry) => Err(retry),
            None => Ok(()),
        }
    }

    pub fn record_success(&mut self, key: &str) {
        self.entries.remove(key);
    }

    fn cap_keys(&mut self) {
        while self.entries.len() > LOCKOUT_MAX_KEYS {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_failure)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    self.entries.remove(&key);
                }
                None => break,
            }
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
    }
    let tmp = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(mode)
        .open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    const TABLE: &[u8; 16] = b"0123456789abcdef";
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
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(name: &str) -> std::path::PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "pipit-auth-{name}-{}-{stamp}.json",
            std::process::id()
        ))
    }

    #[test]
    fn pairing_code_is_single_use_and_cancels_after_five_wrong() {
        let now = Instant::now();
        let mut window = PairingWindow::new(now);
        let code = window.code().to_owned();
        assert_eq!(window.verify("000000", now), PairingResult::Wrong);
        assert_eq!(window.verify(&code, now), PairingResult::Ok);
        assert_eq!(window.verify(&code, now), PairingResult::Closed);

        let mut window = PairingWindow::new(now);
        for _ in 0..PAIRING_MAX_WRONG {
            assert_eq!(window.verify("000000", now), PairingResult::Wrong);
        }
        let code = window.code().to_owned();
        assert_eq!(window.verify(&code, now), PairingResult::Closed);
    }

    #[test]
    fn pairing_code_expires() {
        let now = Instant::now();
        let mut window = PairingWindow::new(now);
        assert_eq!(window.expires_in(now), Some(PAIRING_WINDOW_SECS));
        let later = now + Duration::from_secs(PAIRING_WINDOW_SECS + 1);
        assert_eq!(window.expires_in(later), None);
        assert_eq!(window.verify("000000", later), PairingResult::Expired);
    }

    #[test]
    fn nonce_expires_after_ttl() {
        let now = Instant::now();
        let mut store = NonceStore::new();
        let nonce = store.issue(now);
        let later = now + Duration::from_secs(NONCE_TTL_SECS + 1);
        assert!(!store.consume(&nonce, later));
    }

    #[test]
    fn proof_verifies_and_replay_fails() {
        let signing_key = SigningKey::from_bytes(&[7u8; 32].into()).unwrap();
        let public_key = public_key_der(&signing_key).unwrap();
        let mut nonces = NonceStore::new();
        let now = Instant::now();
        let nonce = nonces.issue(now);
        let signature = sign_proof(&signing_key, &nonce).unwrap();
        assert!(verify_proof(&nonce, &public_key, &signature));
        assert!(nonces.consume(&nonce, now));
        assert!(!nonces.consume(&nonce, now));
        assert!(!verify_proof("other", &public_key, &signature));
        assert!(!verify_proof(&nonce, &public_key, b"bad"));
    }

    #[test]
    fn allowlist_round_trips_and_sets_mode() {
        let path = temp_path("allowlist");
        let mut allowlist = Allowlist::default();
        let record = allowlist.add("iQOO 13", vec![1, 2, 3], 100);
        assert_eq!(allowlist.len(), 1);
        assert!(allowlist.find(&record.device_id).is_some());
        allowlist.save(&path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let mut loaded = Allowlist::load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(loaded.remove(&record.device_id));
        assert!(loaded.is_empty());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn pairing_with_same_key_replaces_old_record() {
        let mut allowlist = Allowlist::default();
        let first = allowlist.add("Phone", vec![1, 2, 3], 100);
        let second = allowlist.add("Phone", vec![1, 2, 3], 200);
        assert_eq!(allowlist.len(), 1);
        assert!(allowlist.find(&first.device_id).is_none());
        assert!(allowlist.find(&second.device_id).is_some());
    }

    #[test]
    fn lockout_persists_and_clears() {
        let path = temp_path("lockout");
        let mut lockout = Lockout::default();
        for _ in 0..LOCKOUT_MAX_FAILURES - 1 {
            assert!(lockout.record_failure("device:abc", 1_000).is_ok());
        }
        assert!(lockout.record_failure("device:abc", 1_000).is_err());
        assert!(lockout.check("device:abc", 1_100).is_err());
        lockout.save(&path).unwrap();
        let loaded = Lockout::load(&path).unwrap();
        assert!(loaded.check("device:abc", 1_100).is_err());
        assert!(loaded.check("device:abc", 1_000 + LOCKOUT_SECS + 1).is_ok());
        let mut lockout = loaded;
        lockout.record_success("device:abc");
        assert!(lockout.check("device:abc", 1_100).is_ok());
        let _ = fs::remove_file(&path);
    }
}
