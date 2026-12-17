// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

#[cfg(feature = "client")]
mod core;
#[cfg(feature = "client")]
mod file_list_handler;
mod service_entry;

use crate::{FullShowState, event::BackendEvent};

/// What a connection hands the UI, in the order the host sent it. A
/// snapshot the UI asked for (`BackendHandle::request_resync`) comes among
/// the events, where the host put it, so what the UI makes of the events
/// before it and after it is as it happened.
#[derive(Debug, Clone)]
pub enum ClientEvent {
    Event(BackendEvent),
    Snapshot(Box<FullShowState>),
}

#[cfg(feature = "client")]
pub use core::*;
#[cfg(feature = "client")]
pub use file_list_handler::FileListHandle;
pub use service_entry::ServiceEntry;
