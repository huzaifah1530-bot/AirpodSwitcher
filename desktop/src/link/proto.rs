//! Wire messages. Mirrors `ios/Hop/Hop/Link/LinkMessages.swift`.

use serde::{Deserialize, Serialize};

pub const LINK_VERSION: u32 = 1;
pub const SERVICE_TYPE: &str = "_hop._tcp";
pub const DEFAULT_PORT: u16 = 47863;
/// Frames larger than this are a protocol violation; real messages are < 4 KB.
pub const MAX_FRAME: usize = 64 * 1024;

/// Plaintext handshake frames, exchanged before session keys exist.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "t", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum Handshake {
    /// Phone asks the desktop to show a pairing code.
    PairRequest { name: String },
    /// Desktop is showing a code. `public` is its identity key (base64).
    PairShown {
        desk_id: String,
        name: String,
        #[serde(rename = "pub")]
        public: String,
    },
    Hello {
        v: u32,
        device_id: String,
        name: String,
        #[serde(rename = "pub")]
        public: String,
        eph: String,
        nonce: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proof: Option<String>,
    },
    HelloOk {
        desk_id: String,
        name: String,
        eph: String,
        nonce: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
    },
    Error { code: String },
}

/// Handshake error codes the phone knows how to explain.
pub mod error_code {
    pub const VERSION: &str = "version";
    pub const MALFORMED: &str = "malformed";
    /// The desktop does not know this phone (or its key changed).
    pub const UNPAIRED: &str = "unpaired";
    /// A proof arrived but no code is showing (expired or never requested).
    pub const NO_PAIRING: &str = "no-pairing";
    pub const BAD_CODE: &str = "bad-code";
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Rules {
    /// Connect the AirPods when the PC starts playing audio.
    pub auto_claim: bool,
    /// Release the AirPods after the PC has been quiet for `idle_minutes`.
    pub auto_release: bool,
    pub idle_minutes: u32,
    /// Make the AirPods the default Windows output after connecting.
    pub make_default: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            auto_claim: true,
            auto_release: false,
            idle_minutes: 10,
            make_default: true,
        }
    }
}

impl Rules {
    pub fn sanitized(mut self) -> Self {
        self.idle_minutes = self.idle_minutes.clamp(1, 120);
        self
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    /// `airpods`, `airpods-pro`, `airpods-max`, `beats` or `headphones`.
    pub kind: String,
    pub on_pc: bool,
}

/// One row of the PC's volume mixer.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MixerApp {
    /// Process id, or `system` for System Sounds.
    pub id: String,
    pub name: String,
    pub level: f32,
    pub muted: bool,
}

/// Encrypted messages from the phone.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "t", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum PhoneMsg {
    Status,
    Claim {
        rid: u32,
        #[serde(default)]
        device_id: Option<String>,
    },
    Release {
        rid: u32,
        #[serde(default)]
        device_id: Option<String>,
    },
    SetPreferred { device_id: String },
    SetRules { rules: Rules },
    /// Master volume of the PC's default output, 0.0–1.0.
    SetVolume { level: f32 },
    /// Ask for a `mixer` reply (the phone polls while its mixer is open).
    Mixer,
    SetAppVolume {
        id: String,
        #[serde(default)]
        level: Option<f32>,
        #[serde(default)]
        muted: Option<bool>,
    },
    /// The phone is forgetting this PC; drop its pairing too.
    Unpair,
    Ping,
}

/// Encrypted messages from the desktop.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "t", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum DeskMsg {
    State {
        desk_name: String,
        devices: Vec<DeviceInfo>,
        #[serde(skip_serializing_if = "Option::is_none")]
        preferred_id: Option<String>,
        pc_playing: bool,
        rules: Rules,
        /// `claim` or `release` while an operation is running.
        #[serde(skip_serializing_if = "Option::is_none")]
        busy: Option<String>,
        app_version: String,
        /// Master volume of the default output, 0.0–1.0.
        #[serde(skip_serializing_if = "Option::is_none")]
        volume: Option<f32>,
    },
    Mixer { apps: Vec<MixerApp> },
    Result {
        rid: u32,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    Pong,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shape_matches_protocol_doc() {
        let hello = Handshake::Hello {
            v: 1,
            device_id: "d".into(),
            name: "iPhone".into(),
            public: "p".into(),
            eph: "e".into(),
            nonce: "n".into(),
            proof: None,
        };
        assert_eq!(
            serde_json::to_string(&hello).unwrap(),
            r#"{"t":"hello","v":1,"deviceId":"d","name":"iPhone","pub":"p","eph":"e","nonce":"n"}"#
        );
        let claim: PhoneMsg = serde_json::from_str(r#"{"t":"claim","rid":4}"#).unwrap();
        assert_eq!(claim, PhoneMsg::Claim { rid: 4, device_id: None });
        let rules: PhoneMsg =
            serde_json::from_str(r#"{"t":"set-rules","rules":{"autoClaim":false,"idleMinutes":5}}"#).unwrap();
        assert_eq!(
            rules,
            PhoneMsg::SetRules {
                rules: Rules { auto_claim: false, idle_minutes: 5, ..Rules::default() }
            }
        );
    }
}
