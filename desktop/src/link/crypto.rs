//! Link cryptography. Must stay byte-for-byte compatible with
//! `ios/Hop/Hop/Link/LinkCrypto.swift`; `interop/kat.json` pins both sides.
//! The full construction is written up in `docs/protocol.md`.

use chacha20poly1305::aead::Aead;
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

pub const LINK_INFO: &[u8] = b"hop-link-v1";
pub const PHONE_PROOF_LABEL: &[u8] = b"hop-pair-phone-v1";
pub const DESK_CONFIRM_LABEL: &[u8] = b"hop-pair-desk-v1";

pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 16;

/// Fills a fixed-size array from the OS random source.
pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("OS random source unavailable");
    out
}

/// An X25519 key pair. Used for both the long-lived identity key and the
/// per-connection ephemeral key, which keeps the construction deterministic
/// for known-answer tests.
pub struct KeyPair {
    secret: StaticSecret,
    public: [u8; KEY_LEN],
}

impl KeyPair {
    pub fn generate() -> Self {
        Self::from_secret(random())
    }

    pub fn from_secret(bytes: [u8; KEY_LEN]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret).to_bytes();
        Self { secret, public }
    }

    pub fn public(&self) -> [u8; KEY_LEN] {
        self.public
    }

    pub fn secret_bytes(&self) -> [u8; KEY_LEN] {
        self.secret.to_bytes()
    }

    pub fn agree(&self, their_public: &[u8; KEY_LEN]) -> [u8; KEY_LEN] {
        self.secret
            .diffie_hellman(&PublicKey::from(*their_public))
            .to_bytes()
    }
}

/// Directional session keys derived after the handshake.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SessionKeys {
    pub phone_to_desk: [u8; KEY_LEN],
    pub desk_to_phone: [u8; KEY_LEN],
}

/// HKDF-SHA256(ikm = staticShared ‖ ephemeralShared,
///             salt = phoneNonce ‖ deskNonce, info = "hop-link-v1", L = 64)
pub fn derive_session(
    static_shared: &[u8; KEY_LEN],
    ephemeral_shared: &[u8; KEY_LEN],
    phone_nonce: &[u8],
    desk_nonce: &[u8],
) -> SessionKeys {
    let ikm = [static_shared.as_slice(), ephemeral_shared.as_slice()].concat();
    let salt = [phone_nonce, desk_nonce].concat();
    let mut okm = [0u8; 64];
    Hkdf::<Sha256>::new(Some(&salt), &ikm)
        .expand(LINK_INFO, &mut okm)
        .expect("64 bytes is a valid HKDF-SHA256 length");
    let mut keys = SessionKeys {
        phone_to_desk: [0; KEY_LEN],
        desk_to_phone: [0; KEY_LEN],
    };
    keys.phone_to_desk.copy_from_slice(&okm[..32]);
    keys.desk_to_phone.copy_from_slice(&okm[32..]);
    keys
}

fn pairing_mac(code: &str, label: &[u8], parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(code.as_bytes())
        .expect("HMAC accepts keys of any length");
    mac.update(label);
    for part in parts {
        mac.update(part);
    }
    mac
}

/// Proof the phone sends on first pairing: HMAC-SHA256(code, label ‖ phonePub ‖ phoneEph ‖ phoneNonce ‖ deskPub).
pub fn phone_proof(code: &str, phone_pub: &[u8], phone_eph: &[u8], phone_nonce: &[u8], desk_pub: &[u8]) -> [u8; 32] {
    pairing_mac(code, PHONE_PROOF_LABEL, &[phone_pub, phone_eph, phone_nonce, desk_pub])
        .finalize()
        .into_bytes()
        .into()
}

pub fn verify_phone_proof(
    code: &str,
    phone_pub: &[u8],
    phone_eph: &[u8],
    phone_nonce: &[u8],
    desk_pub: &[u8],
    proof: &[u8],
) -> bool {
    pairing_mac(code, PHONE_PROOF_LABEL, &[phone_pub, phone_eph, phone_nonce, desk_pub])
        .verify_slice(proof)
        .is_ok()
}

/// Confirmation the desktop returns on first pairing, so the phone knows the
/// public key it was handed belongs to the machine showing the code.
pub fn desk_confirm(code: &str, desk_pub: &[u8], desk_eph: &[u8], desk_nonce: &[u8], phone_pub: &[u8]) -> [u8; 32] {
    pairing_mac(code, DESK_CONFIRM_LABEL, &[desk_pub, desk_eph, desk_nonce, phone_pub])
        .finalize()
        .into_bytes()
        .into()
}

fn nonce_for(counter: u64) -> Nonce {
    let mut bytes = [0u8; 12];
    bytes[4..].copy_from_slice(&counter.to_be_bytes());
    Nonce::from(bytes)
}

/// ChaCha20-Poly1305 with a 96-bit nonce of 4 zero bytes followed by a
/// big-endian message counter. Output is ciphertext ‖ 16-byte tag, which is
/// what CryptoKit's `ChaChaPoly.SealedBox` uses.
pub struct Sealer {
    cipher: ChaCha20Poly1305,
    counter: u64,
}

impl Sealer {
    pub fn new(key: &[u8; KEY_LEN]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new_from_slice(key).expect("32-byte key"),
            counter: 0,
        }
    }

    pub fn seal(&mut self, plaintext: &[u8]) -> Vec<u8> {
        let out = self
            .cipher
            .encrypt(&nonce_for(self.counter), plaintext)
            .expect("ChaCha20-Poly1305 encryption cannot fail for in-memory buffers");
        self.counter += 1;
        out
    }
}

pub struct Opener {
    cipher: ChaCha20Poly1305,
    counter: u64,
}

impl Opener {
    pub fn new(key: &[u8; KEY_LEN]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new_from_slice(key).expect("32-byte key"),
            counter: 0,
        }
    }

    /// Returns `None` if the frame was tampered with, replayed or reordered.
    pub fn open(&mut self, sealed: &[u8]) -> Option<Vec<u8>> {
        let plain = self.cipher.decrypt(&nonce_for(self.counter), sealed).ok()?;
        self.counter += 1;
        Some(plain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_agrees_on_both_sides() {
        let phone = KeyPair::generate();
        let phone_eph = KeyPair::generate();
        let desk = KeyPair::generate();
        let desk_eph = KeyPair::generate();
        let (pn, dn) = (random::<16>(), random::<16>());

        let on_phone = derive_session(&phone.agree(&desk.public()), &phone_eph.agree(&desk_eph.public()), &pn, &dn);
        let on_desk = derive_session(&desk.agree(&phone.public()), &desk_eph.agree(&phone_eph.public()), &pn, &dn);
        assert_eq!(on_phone, on_desk);

        let mut sealer = Sealer::new(&on_phone.phone_to_desk);
        let mut opener = Opener::new(&on_desk.phone_to_desk);
        for msg in [&b"first"[..], b"second"] {
            assert_eq!(opener.open(&sealer.seal(msg)).as_deref(), Some(msg));
        }
    }

    #[test]
    fn replayed_frame_is_rejected() {
        let key = random::<32>();
        let mut sealer = Sealer::new(&key);
        let mut opener = Opener::new(&key);
        let frame = sealer.seal(b"claim");
        assert!(opener.open(&frame).is_some());
        assert!(opener.open(&frame).is_none());
    }

    #[test]
    fn proof_depends_on_code() {
        let (a, b, c, d) = (random::<32>(), random::<32>(), random::<16>(), random::<32>());
        let proof = phone_proof("123456", &a, &b, &c, &d);
        assert!(verify_phone_proof("123456", &a, &b, &c, &d, &proof));
        assert!(!verify_phone_proof("123457", &a, &b, &c, &d, &proof));
    }
}
