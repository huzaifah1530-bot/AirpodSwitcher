//! Known-answer vectors shared with the iOS app. `examples/kat.rs` prints
//! them; `interop/kat.json` is the committed copy that both the Rust tests and
//! the Swift checker (`interop/check.swift`) verify against.

use serde::{Deserialize, Serialize};

use super::crypto::{self, KeyPair, Sealer};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub direction: String,
    pub counter: u64,
    pub plain: String,
    pub sealed: String,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vectors {
    pub code: String,
    pub phone_secret: String,
    pub phone_pub: String,
    pub phone_eph_secret: String,
    pub phone_eph_pub: String,
    pub desk_secret: String,
    pub desk_pub: String,
    pub desk_eph_secret: String,
    pub desk_eph_pub: String,
    pub phone_nonce: String,
    pub desk_nonce: String,
    pub static_shared: String,
    pub ephemeral_shared: String,
    pub phone_to_desk: String,
    pub desk_to_phone: String,
    pub phone_proof: String,
    pub desk_confirm: String,
    pub frames: Vec<Frame>,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn pattern<const N: usize>(seed: u8) -> [u8; N] {
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = seed.wrapping_add((i as u8).wrapping_mul(7));
    }
    out
}

pub fn generate() -> Vectors {
    let code = "482913";
    let phone = KeyPair::from_secret(pattern(0x11));
    let phone_eph = KeyPair::from_secret(pattern(0x22));
    let desk = KeyPair::from_secret(pattern(0x33));
    let desk_eph = KeyPair::from_secret(pattern(0x44));
    let phone_nonce: [u8; 16] = pattern(0x55);
    let desk_nonce: [u8; 16] = pattern(0x66);

    let static_shared = phone.agree(&desk.public());
    let ephemeral_shared = phone_eph.agree(&desk_eph.public());
    let keys = crypto::derive_session(&static_shared, &ephemeral_shared, &phone_nonce, &desk_nonce);

    let mut frames = Vec::new();
    let mut to_desk = Sealer::new(&keys.phone_to_desk);
    let mut to_phone = Sealer::new(&keys.desk_to_phone);
    for (counter, plain) in [r#"{"t":"status"}"#, r#"{"t":"claim","rid":1}"#].iter().enumerate() {
        frames.push(Frame {
            direction: "phoneToDesk".into(),
            counter: counter as u64,
            plain: plain.to_string(),
            sealed: hex(&to_desk.seal(plain.as_bytes())),
        });
    }
    for (counter, plain) in [r#"{"t":"pong"}"#, r#"{"t":"result","rid":1,"ok":true}"#].iter().enumerate() {
        frames.push(Frame {
            direction: "deskToPhone".into(),
            counter: counter as u64,
            plain: plain.to_string(),
            sealed: hex(&to_phone.seal(plain.as_bytes())),
        });
    }

    Vectors {
        code: code.into(),
        phone_secret: hex(&phone.secret_bytes()),
        phone_pub: hex(&phone.public()),
        phone_eph_secret: hex(&phone_eph.secret_bytes()),
        phone_eph_pub: hex(&phone_eph.public()),
        desk_secret: hex(&desk.secret_bytes()),
        desk_pub: hex(&desk.public()),
        desk_eph_secret: hex(&desk_eph.secret_bytes()),
        desk_eph_pub: hex(&desk_eph.public()),
        phone_nonce: hex(&phone_nonce),
        desk_nonce: hex(&desk_nonce),
        static_shared: hex(&static_shared),
        ephemeral_shared: hex(&ephemeral_shared),
        phone_to_desk: hex(&keys.phone_to_desk),
        desk_to_phone: hex(&keys.desk_to_phone),
        phone_proof: hex(&crypto::phone_proof(code, &phone.public(), &phone_eph.public(), &phone_nonce, &desk.public())),
        desk_confirm: hex(&crypto::desk_confirm(code, &desk.public(), &desk_eph.public(), &desk_nonce, &phone.public())),
        frames,
    }
}

#[cfg(test)]
mod tests {
    use super::super::crypto::Opener;
    use super::*;

    #[test]
    fn committed_vectors_match_this_implementation() {
        let committed = include_str!("../../interop/kat.json");
        let committed: Vectors = serde_json::from_str(committed).expect("interop/kat.json parses");
        assert_eq!(committed, generate(), "regenerate with: cargo run --example kat > interop/kat.json");
    }

    #[test]
    fn frames_open_on_the_other_side() {
        let v = generate();
        let key: [u8; 32] = (0..32)
            .map(|i| u8::from_str_radix(&v.phone_to_desk[i * 2..i * 2 + 2], 16).unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let mut opener = Opener::new(&key);
        for f in v.frames.iter().filter(|f| f.direction == "phoneToDesk") {
            let sealed: Vec<u8> = (0..f.sealed.len() / 2)
                .map(|i| u8::from_str_radix(&f.sealed[i * 2..i * 2 + 2], 16).unwrap())
                .collect();
            assert_eq!(opener.open(&sealed).unwrap(), f.plain.as_bytes());
        }
    }
}
