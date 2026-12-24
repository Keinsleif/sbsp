// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The clock the app uses, which has to be the one `iced::time::every`
//! hands to its subscribers: std's on the desktop, and on wasm (where
//! std's `Instant::now()` panics) the browser-backed one iced's timers
//! use. `iced::time::Instant` is not that one on wasm, so the app names
//! this instead.

pub use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;

#[cfg(target_arch = "wasm32")]
pub use wasmtimer::std::Instant;

/// The playback state's `Timestamp` for a reading of the app's clock. The
/// origin is the first reading made, so a reading from before it counts as
/// the origin.
pub fn stamp(now: Instant) -> sbsp_backend::live::Timestamp {
    use std::sync::OnceLock;

    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let origin = *ORIGIN.get_or_init(|| now);
    sbsp_backend::live::Timestamp::from_duration(now.saturating_duration_since(origin))
}
