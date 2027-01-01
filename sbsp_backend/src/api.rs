// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

pub mod auth;
#[cfg(any(feature = "protocol", feature = "client"))]
pub mod client;
pub mod codec;
mod file_list;
#[cfg(feature = "server")]
pub mod server;

pub use codec::WireFormat;
pub use file_list::FileList;

use serde::{Deserialize, Serialize};
use std::str::FromStr;

use crate::{
    FullShowState,
    asset_processor::AssetProcessorCommand,
    controller::{ControllerCommand, state::SyncData},
    event::BackendEvent,
    manager::ModelCommand,
};

/// What a password allows. Every role can read; it may also control the
/// playback and edit the show, independently.
///
/// On the wire it is the bit set read = 1, control = 2, edit = 4.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(into = "u8", try_from = "u8")]
pub struct Role {
    control: bool,
    edit: bool,
}

impl Role {
    pub const READ_ONLY: Self = Self::new(false, false);
    pub const FULL: Self = Self::new(true, true);

    pub const fn new(control: bool, edit: bool) -> Self {
        Self { control, edit }
    }

    pub const fn can_control(self) -> bool {
        self.control
    }

    pub const fn can_edit(self) -> bool {
        self.edit
    }

    pub const fn with_control(self, control: bool) -> Self {
        Self { control, ..self }
    }

    pub const fn with_edit(self, edit: bool) -> Self {
        Self { edit, ..self }
    }
}

impl From<Role> for u8 {
    fn from(role: Role) -> Self {
        1 | (u8::from(role.control) << 1) | (u8::from(role.edit) << 2)
    }
}

impl TryFrom<u8> for Role {
    type Error = String;

    fn try_from(bits: u8) -> Result<Self, Self::Error> {
        if bits & 0b001 == 0 {
            return Err("The read permission is required".to_string());
        }
        Ok(Self::new(bits & 0b010 != 0, bits & 0b100 != 0))
    }
}

impl FromStr for Role {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut bits = 0u8;

        for item in s.split(',') {
            match item.trim().to_lowercase().as_str() {
                "read" | "r" => bits |= 0b001,
                "control" | "c" => bits |= 0b010,
                "edit" | "e" => bits |= 0b100,
                other => {
                    let num = other
                        .parse::<u8>()
                        .map_err(|_| format!("Invalid permission specifier: '{other}'"))?;
                    bits |= num;
                }
            }
        }

        Self::try_from(bits)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PermissionInfo {
    pub password: String,
    pub role: Role,
}

impl FromStr for PermissionInfo {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (password, perm_str) = s.split_once(':').ok_or_else(|| {
            "Format error: permission must be in '<password>:<permissions>' format".to_string()
        })?;

        let role = perm_str.parse::<Role>()?;

        Ok(PermissionInfo {
            password: password.to_string(),
            role,
        })
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ApiServerOptions {
    pub port: u16,
    pub discoverry: Option<String>,
    pub auth_map: Vec<PermissionInfo>,
    pub trust_ip_headers: bool,
}

/// The version of the API. A host and a client work together when the major
/// and minor parts of their versions are the same: a change of the patch part
/// keeps the API, a change of the minor or major part breaks it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn major_minor(version: &str) -> Option<(u64, u64)> {
    let mut parts = version.split(['.', '-', '+']);
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn versions_match(own: &str, other: Option<&str>) -> bool {
    matches!(
        (other.and_then(major_minor), major_minor(own)),
        (Some(other), Some(own)) if other == own
    )
}

/// Whether a peer that reported `other` as its version (`None` when it
/// reported none) works with this one.
pub fn is_compatible(other: Option<&str>) -> bool {
    versions_match(VERSION, other)
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AuthInfo {
    pub challenge: String,
    pub salt: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum WsFeedback {
    Hello {
        auth: AuthInfo,
        /// The host's [`VERSION`]; a host before versions were reported
        /// sends none.
        version: Option<String>,
        /// The formats the host can encode in; a host that sends none only
        /// speaks JSON.
        #[serde(default, deserialize_with = "codec::known_formats")]
        formats: Vec<WireFormat>,
    },
    Authenticated {
        perm: Role,
    },
    Event(Box<BackendEvent>),
    AssetList(Vec<FileList>),
    FullShowState(Box<FullShowState>),
    SyncState(SyncData),
    /// The peak output level of the host's audio engine, per channel. Sent
    /// only while the client has asked for it (`WsCommand::SubscribeLevel`).
    Level {
        left: f32,
        right: f32,
    },
    Error(WsError),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WsCommand {
    Authenticate {
        response: Option<String>,
        /// The client's [`VERSION`]; a client before versions were reported
        /// sends none.
        version: Option<String>,
        /// The format of everything after the handshake.
        #[serde(default)]
        format: WireFormat,
    },
    Control(ControllerCommand),
    Model(Box<ModelCommand>),
    AssetProcessor(AssetProcessorCommand),
    RequestAssetList,
    RequestFullShowState,
    RequestSyncState,
    /// Starts (or stops) the host sending `WsFeedback::Level`. Clients that
    /// never ask are never sent one.
    SubscribeLevel {
        enabled: bool,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WsError {
    #[error("Authentication failed")]
    AuthenticationFailed,

    #[error("Authentication rate limit exceeded")]
    AuthenticationRateLimitExceeded,

    #[error("Permission denied")]
    PermissionDenied,

    #[error("Incompatible version (host: {host})")]
    IncompatibleVersion { host: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_messages_have_a_stable_wire_form() {
        let level = serde_json::to_value(WsFeedback::Level {
            left: 0.5,
            right: 0.25,
        })
        .unwrap();
        assert_eq!(
            level,
            serde_json::json!({ "type": "level", "data": { "left": 0.5, "right": 0.25 } })
        );

        let command: WsCommand =
            serde_json::from_str(r#"{"type":"subscribeLevel","enabled":true}"#).unwrap();
        assert!(matches!(
            command,
            WsCommand::SubscribeLevel { enabled: true }
        ));
    }

    #[test]
    fn versions_work_together_when_major_and_minor_match() {
        assert!(versions_match("2.1.0", Some("2.1.0")));
        assert!(versions_match("2.1.0", Some("2.1.7")));
        assert!(versions_match("2.1.0", Some("2.1.0-alpha.3")));
        assert!(!versions_match("2.1.0", Some("2.2.0")));
        assert!(!versions_match("2.1.0", Some("3.1.0")));
        assert!(!versions_match("2.1.0", Some("2")));
        assert!(!versions_match("2.1.0", Some("two.one")));
        assert!(!versions_match("2.1.0", None));
        assert!(is_compatible(Some(VERSION)));
    }

    #[test]
    fn a_handshake_without_formats_means_json() {
        let hello: WsFeedback = serde_json::from_str(
            r#"{"type":"hello","data":{"auth":{"challenge":"c","salt":"s"}}}"#,
        )
        .unwrap();
        assert!(matches!(
            hello,
            WsFeedback::Hello { formats, .. } if formats.is_empty()
        ));

        let command: WsCommand =
            serde_json::from_str(r#"{"type":"authenticate","response":null}"#).unwrap();
        assert!(matches!(
            command,
            WsCommand::Authenticate {
                format: WireFormat::Json,
                ..
            }
        ));
    }

    #[test]
    fn unknown_formats_are_left_out() {
        let hello: WsFeedback = serde_json::from_str(
            r#"{"type":"hello","data":{"auth":{"challenge":"c","salt":"s"},"formats":["cbor","messagePack"]}}"#,
        )
        .unwrap();
        assert!(matches!(
            hello,
            WsFeedback::Hello { formats, .. } if formats == [WireFormat::MessagePack]
        ));
    }

    #[test]
    fn a_role_needs_the_read_permission() {
        assert_eq!("read".parse::<Role>(), Ok(Role::READ_ONLY));
        assert_eq!("r,c,e".parse::<Role>(), Ok(Role::FULL));
        assert_eq!("read,edit".parse::<Role>(), Ok(Role::new(false, true)));
        assert!("control".parse::<Role>().is_err());
        assert!("c,e".parse::<Role>().is_err());
        assert!("4".parse::<Role>().is_err());
        assert!(Role::try_from(0).is_err());
        assert_eq!(Role::try_from(u8::from(Role::FULL)), Ok(Role::FULL));
    }
}
