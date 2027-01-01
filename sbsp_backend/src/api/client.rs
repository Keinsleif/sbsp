// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

pub mod connection;
#[cfg(feature = "client")]
mod core;
#[cfg(feature = "client")]
mod file_list_handler;
mod service_entry;
#[cfg(feature = "client")]
mod socket;

use crate::{
    FullShowState,
    api::{WsError, codec::CodecError},
    controller::state::SyncData,
    event::BackendEvent,
};

/// What a connection hands the UI, in the order the host sent it. A
/// snapshot the UI asked for (`BackendHandle::request_resync`) comes among
/// the events, where the host put it, so what the UI makes of the events
/// before it and after it is as it happened.
#[derive(Debug, Clone)]
pub enum ClientEvent {
    Event(BackendEvent),
    FullState(Box<FullShowState>),
    SyncState(SyncData),
}

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("Connection timed out while connecting to {address}")]
    ConnectTimeout { address: String },

    #[error("WebSocket transport error: {0}")]
    Transport(String),

    #[error("Authentication timed out")]
    AuthTimeout,

    #[error("Authentication rejected: {0}")]
    AuthRejected(#[from] WsError),

    #[error(
        "Incompatible host version ({}), this client is {}",
        .host.as_deref().unwrap_or("unknown"),
        crate::api::VERSION
    )]
    IncompatibleVersion { host: Option<String> },

    #[error("The host did not send its state within the time allowed")]
    StateTimeout,

    #[error("Connection closed")]
    Disconnected,

    #[error("The host refused to send its state: {0}")]
    Refused(WsError),

    #[error("Protocol error during handshake: {reason}")]
    Protocol {
        reason: String,
        #[source]
        source: Option<CodecError>,
    },
}

impl ConnectError {
    fn protocol(reason: impl Into<String>) -> Self {
        Self::Protocol {
            reason: reason.into(),
            source: None,
        }
    }

    fn parse(err: CodecError) -> Self {
        Self::Protocol {
            reason: "Failed to parse handshake message".to_string(),
            source: Some(err),
        }
    }
}

#[cfg(feature = "client")]
pub use core::*;
#[cfg(feature = "client")]
pub use file_list_handler::FileListHandle;
pub use service_entry::ServiceEntry;
