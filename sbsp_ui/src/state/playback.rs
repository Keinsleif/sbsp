// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The playback state the UI shows: the active cues and where each one is.
//!
//! It lives in the backend (`sbsp_backend::live`), where the host's and the
//! remote's UIs share it. Every method that needs the current time takes a
//! [`Timestamp`]; [`crate::platform::time::stamp`] makes one from the
//! app's clock.

pub use sbsp_backend::live::{Correction, PlaybackState, SyncedCue, Timestamp};
