//! Persistent state under `%APPDATA%\Hop`.
//!
//! * `config.json` – rules and the preferred device (not secret).
//! * `identity.dat` – this PC's private key and paired phones, encrypted
//!   with DPAPI so only this Windows user can read it.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
use windows::core::PCWSTR;

use crate::link::crypto::{KeyPair, random};
use crate::link::proto::Rules;
use crate::link::{b64, unb64};

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub rules: Rules,
    pub preferred_id: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PairedPhone {
    pub device_id: String,
    pub name: String,
    #[serde(rename = "pub")]
    pub public: String,
    pub paired_at: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdentityFile {
    desk_id: String,
    secret: String,
    phones: Vec<PairedPhone>,
}

pub struct Identity {
    pub desk_id: String,
    pub key: KeyPair,
    pub phones: Vec<PairedPhone>,
}

fn dir() -> PathBuf {
    crate::util::data_dir()
}

pub fn load_config() -> Config {
    std::fs::read(dir().join("config.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Config>(&bytes).ok())
        .map(|mut c| {
            c.rules = c.rules.sanitized();
            c
        })
        .unwrap_or_default()
}

pub fn save_config(config: &Config) {
    if let Ok(json) = serde_json::to_vec_pretty(config) {
        write_atomic("config.json", &json);
    }
}

fn write_atomic(name: &str, bytes: &[u8]) {
    let target = dir().join(name);
    let tmp = target.with_extension("tmp");
    if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &target).is_err() {
        crate::log!("store: could not replace {name}");
    }
}

/// Loads the identity, creating one on first run. A file that can't be
/// decrypted (copied from another account, corrupted) is set aside, not deleted.
pub fn load_identity() -> Identity {
    let path = dir().join("identity.dat");
    if let Ok(sealed) = std::fs::read(&path) {
        let parsed = unprotect(&sealed)
            .and_then(|plain| serde_json::from_slice::<IdentityFile>(&plain).ok())
            .and_then(|f| Some((unb64::<32>(&f.secret)?, f)));
        match parsed {
            Some((secret, file)) => {
                return Identity { desk_id: file.desk_id, key: KeyPair::from_secret(secret), phones: file.phones };
            }
            None => {
                crate::log!("store: identity.dat unreadable, starting fresh");
                let _ = std::fs::rename(&path, path.with_extension("dat.bad"));
            }
        }
    }
    let identity = Identity { desk_id: new_id(), key: KeyPair::generate(), phones: Vec::new() };
    save_identity(&identity);
    identity
}

pub fn save_identity(identity: &Identity) {
    let file = IdentityFile {
        desk_id: identity.desk_id.clone(),
        secret: b64(&identity.key.secret_bytes()),
        phones: identity.phones.clone(),
    };
    let Ok(json) = serde_json::to_vec(&file) else { return };
    match protect(&json) {
        Some(sealed) => write_atomic("identity.dat", &sealed),
        None => crate::log!("store: DPAPI protect failed; identity not saved"),
    }
}

/// Random UUID-formatted id (v4 layout).
pub fn new_id() -> String {
    let mut b = random::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 }
}

fn take_blob(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(Some(HLOCAL(out.pbData as _))) };
    bytes
}

fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptProtectData(&blob(plain), PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
    Some(take_blob(out))
}

fn unprotect(sealed: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptUnprotectData(&blob(sealed), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
    Some(take_blob(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trips() {
        let sealed = protect(b"secret").unwrap();
        assert_ne!(sealed, b"secret");
        assert_eq!(unprotect(&sealed).unwrap(), b"secret");
    }

    #[test]
    fn ids_look_like_uuids() {
        let id = new_id();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
