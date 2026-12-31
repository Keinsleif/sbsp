// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use sbsp_backend::api::{WireFormat, WsError, client::ConnectError};

#[cfg(feature = "remote")]
pub mod backend;
// The browser's connection has the same names, on the browser's WebSocket.
#[cfg(not(feature = "remote"))]
mod web_backend;
#[cfg(not(feature = "remote"))]
pub mod backend {
    pub use super::web_backend::*;
}

/// The format asked of the hosts for the messages after the handshake.
const PREFERRED_FORMAT: WireFormat = WireFormat::MessagePack;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// Try again after the usual delay.
    Later,
    /// The host asked for time: try again after a long delay.
    RateLimited,
    /// Trying again would fail the same way (the password is wrong).
    GiveUp,
}

#[derive(Debug, thiserror::Error)]
pub enum RemotePortConnectError {
    #[error("Error while connecting to server: {0}")]
    Connect(ConnectError),
}

impl From<&RemotePortConnectError> for Retry {
    fn from(value: &RemotePortConnectError) -> Self {
        let RemotePortConnectError::Connect(con_err) = value;
        match con_err {
            ConnectError::AuthRejected(WsError::AuthenticationFailed)
            | ConnectError::AuthRejected(WsError::IncompatibleVersion { .. })
            | ConnectError::IncompatibleVersion { .. } => Retry::GiveUp,
            ConnectError::AuthRejected(WsError::AuthenticationRateLimitExceeded) => {
                Retry::RateLimited
            }
            _ => Retry::Later,
        }
    }
}

#[cfg(feature = "remote")]
pub fn run() -> iced::Result {
    crate::app::run("remote")
}
