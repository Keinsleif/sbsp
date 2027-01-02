// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! What a client keeps of a show it follows, rebuilt from the host's
//! events. It is available on every target (it needs only `serde`, `uuid`
//! and `indexmap`, as the web client does).

mod playback;
mod state;
mod time;

pub use playback::{Correction, PlaybackState, SyncedCue};
pub use state::LiveShowState;
pub use time::Timestamp;
