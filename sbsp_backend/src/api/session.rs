// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The client side of the API protocol, without any I/O.
//!
//! The native client (tokio-tungstenite) and the web client (gloo-net) talk
//! the same protocol over different sockets, clocks and runtimes. What they
//! have in common is decided here, as plain state machines: they take
//! already decoded [`WsFeedback`] messages and a [`Timestamp`], and say what
//! to send and what was received. Reading the socket, encoding and decoding
//! (with [`codec`](crate::api::codec)), waiting, and spawning stay in each
//! client.

use std::time::Duration;

use crate::{
    FullShowState,
    api::{
        FileList, Role, VERSION, WireFormat, WsCommand, WsError, WsFeedback,
        auth::{generate_authentication_string, generate_secret},
        is_compatible,
    },
    event::{BackendError, BackendEvent},
    live::Timestamp,
};

/// How long a connection may stay silent before it is considered dead. The
/// host sends something (at least a `SyncState`) well within this.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HandshakeError {
    /// The host refused the authentication.
    #[error("Authentication rejected: {0}")]
    Rejected(WsError),

    /// The host's version does not work with this client's.
    #[error("Incompatible host version: {}", .host.as_deref().unwrap_or("unknown"))]
    IncompatibleVersion { host: Option<String> },

    /// The host sent something that does not belong to the handshake.
    #[error("Protocol error: {0}")]
    Unexpected(&'static str),
}

/// What the client does after a message of the handshake.
pub enum HandshakeStep {
    /// Nothing yet; wait for the next message.
    Wait,
    /// Send this, then wait for the next message.
    Send(WsCommand),
    /// Authenticated with this role; the handshake is over, and what follows
    /// is in this format.
    Done { role: Role, format: WireFormat },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandshakeStage {
    AwaitHello,
    AwaitResult,
    Finished,
}

/// Hello → Authenticate → Authenticated.
pub struct Handshake {
    password: Option<String>,
    preferred: WireFormat,
    format: WireFormat,
    stage: HandshakeStage,
}

impl Handshake {
    /// `preferred` is used if the host offers it, JSON otherwise.
    pub fn new(password: Option<String>, preferred: WireFormat) -> Self {
        Self {
            password,
            preferred,
            format: WireFormat::Json,
            stage: HandshakeStage::AwaitHello,
        }
    }

    pub fn on_feedback(&mut self, feedback: WsFeedback) -> Result<HandshakeStep, HandshakeError> {
        match (self.stage, feedback) {
            (_, WsFeedback::Error(error)) => Err(HandshakeError::Rejected(error)),
            (
                HandshakeStage::AwaitHello,
                WsFeedback::Hello {
                    auth,
                    version,
                    formats,
                },
            ) => {
                if !is_compatible(version.as_deref()) {
                    return Err(HandshakeError::IncompatibleVersion { host: version });
                }
                let response = self.password.as_ref().map(|password| {
                    let secret = generate_secret(password, &auth.salt);
                    generate_authentication_string(&secret, &auth.challenge)
                });
                if formats.contains(&self.preferred) {
                    self.format = self.preferred;
                }
                self.stage = HandshakeStage::AwaitResult;
                Ok(HandshakeStep::Send(WsCommand::Authenticate {
                    response,
                    version: Some(VERSION.to_string()),
                    format: self.format,
                }))
            }
            (HandshakeStage::AwaitHello, _) => Ok(HandshakeStep::Wait),
            (HandshakeStage::AwaitResult, WsFeedback::Authenticated { perm }) => {
                self.stage = HandshakeStage::Finished;
                Ok(HandshakeStep::Done {
                    role: perm,
                    format: self.format,
                })
            }
            (HandshakeStage::AwaitResult, _) => {
                Err(HandshakeError::Unexpected("Expected Authenticated message"))
            }
            (HandshakeStage::Finished, _) => Err(HandshakeError::Unexpected(
                "Message after the handshake finished",
            )),
        }
    }
}

/// What a message of an established connection means to the client.
pub enum Received {
    Event(Box<BackendEvent>),
    AssetList(Vec<FileList>),
    Level { left: f32, right: f32 },
    FullState(Box<FullShowState>),
}

/// An authenticated connection: classifies what arrives and watches for
/// silence.
pub struct Session {
    last_received: Timestamp,
}

impl Session {
    pub fn new(now: Timestamp) -> Self {
        Self { last_received: now }
    }

    /// What to send once the host's full state is in: its playback state,
    /// to correct the client's own.
    pub fn initial_commands() -> Vec<WsCommand> {
        vec![WsCommand::RequestSyncState]
    }

    /// Notes that something arrived (a text frame, a ping, anything). Call
    /// it for every frame, also the ones that are not `WsFeedback`.
    pub fn received(&mut self, now: Timestamp) {
        self.last_received = now;
    }

    /// Notes the frame and says what a decoded message means, if anything.
    pub fn on_feedback(&mut self, feedback: WsFeedback, now: Timestamp) -> Option<Received> {
        self.received(now);
        match feedback {
            WsFeedback::Event(event) => Some(Received::Event(event)),
            WsFeedback::AssetList(list) => Some(Received::AssetList(list)),
            WsFeedback::FullShowState(state) => Some(Received::FullState(state)),
            WsFeedback::Level { left, right } => Some(Received::Level { left, right }),
            WsFeedback::Error(error) => Some(Received::Event(Box::new(error_event(error)))),
            WsFeedback::Hello { .. } | WsFeedback::Authenticated { .. } => None,
        }
    }

    /// The time left until the connection counts as dead.
    pub fn until_idle(&self, now: Timestamp) -> Duration {
        IDLE_TIMEOUT.saturating_sub(now.saturating_duration_since(self.last_received))
    }

    /// Whether the connection has been silent for too long.
    pub fn is_idle(&self, now: Timestamp) -> bool {
        now.saturating_duration_since(self.last_received) > IDLE_TIMEOUT
    }
}

/// What the user is told about an error the host reported.
pub fn error_event(error: WsError) -> BackendEvent {
    let (id, message) = match error {
        WsError::AuthenticationFailed => (1, "Authentication Failed"),
        WsError::AuthenticationRateLimitExceeded => (2, "Authentication rate limit exceeded"),
        WsError::PermissionDenied => (3, "Permission denied."),
        WsError::IncompatibleVersion { .. } => (4, "Incompatible version"),
    };
    BackendEvent::OperationFailed {
        error: BackendError::Custom {
            id,
            message: message.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::AuthInfo;

    fn at(secs: u64) -> Timestamp {
        Timestamp::ZERO + Duration::from_secs(secs)
    }

    fn hello() -> WsFeedback {
        hello_of(Some(VERSION))
    }

    fn hello_of(version: Option<&str>) -> WsFeedback {
        hello_with(version, WireFormat::ALL.to_vec())
    }

    fn hello_with(version: Option<&str>, formats: Vec<WireFormat>) -> WsFeedback {
        WsFeedback::Hello {
            auth: AuthInfo {
                challenge: "challenge".to_string(),
                salt: "salt".to_string(),
            },
            version: version.map(str::to_string),
            formats,
        }
    }

    #[test]
    fn the_handshake_answers_the_challenge_with_the_password() {
        let mut handshake = Handshake::new(Some("pass".to_string()), WireFormat::Json);
        let step = handshake.on_feedback(hello()).ok().unwrap();
        let HandshakeStep::Send(WsCommand::Authenticate {
            response, version, ..
        }) = step
        else {
            panic!("expected Authenticate");
        };
        let secret = generate_secret(&"pass".to_string(), &"salt".to_string());
        let expected = generate_authentication_string(&secret, &"challenge".to_string());
        assert_eq!(response, Some(expected));
        assert_eq!(version.as_deref(), Some(VERSION));

        let step = handshake
            .on_feedback(WsFeedback::Authenticated {
                perm: Role::new(true, false),
            })
            .ok()
            .unwrap();
        assert!(matches!(
            step,
            HandshakeStep::Done { role, .. } if role == Role::new(true, false)
        ));
    }

    #[test]
    fn the_handshake_without_a_password_sends_no_response() {
        let mut handshake = Handshake::new(None, WireFormat::Json);
        let step = handshake.on_feedback(hello()).ok().unwrap();
        assert!(matches!(
            step,
            HandshakeStep::Send(WsCommand::Authenticate { response: None, .. })
        ));
    }

    #[test]
    fn the_handshake_stops_at_a_host_of_another_version() {
        for version in [None, Some("0.0.1"), Some("999.0.0")] {
            let mut handshake = Handshake::new(None, WireFormat::Json);
            let error = handshake.on_feedback(hello_of(version)).err().unwrap();
            assert!(matches!(
                error,
                HandshakeError::IncompatibleVersion { host } if host.as_deref() == version
            ));
        }
    }

    #[test]
    fn the_handshake_takes_the_preferred_format_if_the_host_offers_it() {
        let cases = [
            (WireFormat::ALL.to_vec(), WireFormat::MessagePack),
            (vec![WireFormat::Json], WireFormat::Json),
            (Vec::new(), WireFormat::Json),
        ];
        for (offered, expected) in cases {
            let mut handshake = Handshake::new(None, WireFormat::MessagePack);
            let step = handshake
                .on_feedback(hello_with(Some(VERSION), offered))
                .ok()
                .unwrap();
            assert!(matches!(
                step,
                HandshakeStep::Send(WsCommand::Authenticate { format, .. }) if format == expected
            ));
            let step = handshake
                .on_feedback(WsFeedback::Authenticated { perm: Role::FULL })
                .ok()
                .unwrap();
            assert!(matches!(
                step,
                HandshakeStep::Done { format, .. } if format == expected
            ));
        }
    }

    #[test]
    fn the_handshake_waits_for_hello() {
        let mut handshake = Handshake::new(None, WireFormat::Json);
        let step = handshake
            .on_feedback(WsFeedback::AssetList(Vec::new()))
            .ok()
            .unwrap();
        assert!(matches!(step, HandshakeStep::Wait));
        let step = handshake.on_feedback(hello()).ok().unwrap();
        assert!(matches!(step, HandshakeStep::Send(_)));
    }

    #[test]
    fn the_handshake_reports_a_rejection() {
        let mut handshake = Handshake::new(None, WireFormat::Json);
        handshake.on_feedback(hello()).ok().unwrap();
        let error = handshake
            .on_feedback(WsFeedback::Error(WsError::AuthenticationFailed))
            .err()
            .unwrap();
        assert_eq!(
            error,
            HandshakeError::Rejected(WsError::AuthenticationFailed)
        );
    }

    #[test]
    fn the_handshake_refuses_other_messages_after_authenticate() {
        let mut handshake = Handshake::new(None, WireFormat::Json);
        handshake.on_feedback(hello()).ok().unwrap();
        let error = handshake
            .on_feedback(WsFeedback::AssetList(Vec::new()))
            .err()
            .unwrap();
        assert!(matches!(error, HandshakeError::Unexpected(_)));
    }

    #[test]
    fn a_session_starts_by_asking_for_the_playback_state() {
        assert!(matches!(
            Session::initial_commands().as_slice(),
            [WsCommand::RequestSyncState]
        ));
    }

    #[test]
    fn a_session_passes_the_messages_through() {
        let mut session = Session::new(at(0));

        assert!(matches!(
            session.on_feedback(
                WsFeedback::FullShowState(Box::new(FullShowState::empty())),
                at(1)
            ),
            Some(Received::FullState(_))
        ));
        assert!(matches!(
            session.on_feedback(WsFeedback::Level { left: 0.5, right: 0.25 }, at(1)),
            Some(Received::Level { left, right }) if left == 0.5 && right == 0.25
        ));
        assert!(matches!(
            session.on_feedback(WsFeedback::AssetList(Vec::new()), at(1)),
            Some(Received::AssetList(list)) if list.is_empty()
        ));
        assert!(session.on_feedback(hello(), at(1)).is_none());
    }

    #[test]
    fn an_error_becomes_an_operation_failed_event() {
        let cases = [
            (WsError::AuthenticationFailed, 1),
            (WsError::AuthenticationRateLimitExceeded, 2),
            (WsError::PermissionDenied, 3),
            (
                WsError::IncompatibleVersion {
                    host: String::new(),
                },
                4,
            ),
        ];
        let mut session = Session::new(at(0));
        for (error, expected_id) in cases {
            let received = session.on_feedback(WsFeedback::Error(error), at(1));
            let Some(Received::Event(event)) = received else {
                panic!("expected an event");
            };
            assert!(matches!(
                *event,
                BackendEvent::OperationFailed {
                    error: BackendError::Custom { id, .. }
                } if id == expected_id
            ));
        }
    }

    #[test]
    fn a_session_is_idle_after_the_timeout_of_silence() {
        let session = Session::new(at(10));
        assert!(!session.is_idle(at(10 + 25)));
        assert!(session.is_idle(at(10 + 26)));
        assert_eq!(session.until_idle(at(10 + 20)), Duration::from_secs(5));
        assert_eq!(session.until_idle(at(10 + 40)), Duration::ZERO);
    }

    #[test]
    fn anything_received_postpones_the_idle_timeout() {
        let mut session = Session::new(at(0));
        session.received(at(20));
        assert!(!session.is_idle(at(40)));
        session.on_feedback(WsFeedback::AssetList(Vec::new()), at(40));
        assert!(!session.is_idle(at(60)));
        assert!(session.is_idle(at(66)));
    }
}
