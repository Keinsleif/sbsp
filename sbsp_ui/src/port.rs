// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The boundary between the UI and the backend it talks to.
//!
//! [`Port`] is the backend of a native build: the host's own, or the one a
//! remote is connected to. What the two share is on [`Link`], which `Port`
//! derefs to. The UI sends the backend
//! [`sbsp_backend::controller::ControllerCommand`]s (playback) and
//! [`sbsp_backend::manager::ModelCommand`]s (the cue list) as data, and
//! receives [`sbsp_backend::event::BackendEvent`]s and a
//! [`sbsp_backend::FullShowState`] when it connects.

#[cfg(any(feature = "host", feature = "remote"))]
mod link;
#[cfg(all(feature = "web", target_arch = "wasm32"))]
#[path = "port/web_link.rs"]
pub(crate) mod link;

#[cfg(backend)]
use std::sync::Arc;
#[cfg(backend)]
use sbsp_backend::{event::BackendEvent, controller::state::SyncData, FullShowState};
#[cfg(client)]
use sbsp_backend::api::client::ClientEvent;

#[cfg(any(feature = "host", feature = "remote"))]
pub use link::EventSource;
#[cfg(backend)]
pub use link::Link;

/// The backend the app talks to: the host's own, or the one a remote is
/// connected to. Everything the two share is on [`Link`], which this
/// derefs to; what only one has is reached through `host()` / `remote()`.
#[cfg(backend)]
#[derive(Clone)]
pub enum Port {
    #[cfg(feature = "host")]
    Host(Arc<crate::host::backend::HostPort>),
    #[cfg(client)]
    Remote(Arc<crate::remote::backend::RemotePort>),
}

#[cfg(backend)]
impl std::ops::Deref for Port {
    type Target = Link;

    fn deref(&self) -> &Link {
        match self {
            #[cfg(feature = "host")]
            Port::Host(port) => port,
            #[cfg(client)]
            Port::Remote(port) => port,
        }
    }
}

#[cfg(backend)]
impl Port {
    #[cfg(feature = "host")]
    pub fn host(&self) -> Option<&crate::host::backend::HostPort> {
        match self {
            Port::Host(port) => Some(port),
            #[cfg(client)]
            _ => None,
        }
    }

    #[cfg(client)]
    pub fn remote(&self) -> Option<&crate::remote::backend::RemotePort> {
        match self {
            Port::Remote(port) => Some(port),
            #[cfg(feature = "host")]
            _ => None,
        }
    }
}

#[cfg(backend)]
pub enum PortEvent {
    Event(BackendEvent),
    FullState(Box<FullShowState>),
    SyncState(SyncData),
}

#[cfg(client)]
impl PortEvent {
    fn from_client_event(event: ClientEvent) -> Self {
        match event {
            ClientEvent::Event(backend_event) => Self::Event(backend_event),
            ClientEvent::FullState(full_show_state) => Self::FullState(full_show_state),
            ClientEvent::SyncState(sync_data) => Self::SyncState(sync_data),
        }
    }
}
