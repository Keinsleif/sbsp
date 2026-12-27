// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

mod command;
#[cfg(feature = "backend")]
mod core;
#[cfg(feature = "backend")]
mod handle;
pub mod state;
#[cfg(all(feature = "backend", test))]
mod tests;

pub use command::{ControllerCommand, SeekByDirection};

#[cfg(feature = "backend")]
pub use self::core::*;
#[cfg(feature = "backend")]
pub use handle::CueControllerHandle;
