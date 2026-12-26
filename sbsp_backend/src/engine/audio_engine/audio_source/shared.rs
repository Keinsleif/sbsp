// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::{
    sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    time::Duration,
};

use super::AudioPlaybackState;

pub struct AudioSourceShared {
    state: AtomicU8,
    position: AtomicU64,
    repeat: AtomicBool,
}

impl AudioSourceShared {
    pub const fn new(repeat: bool) -> Self {
        Self {
            state: AtomicU8::new(AudioPlaybackState::Loaded as u8),
            position: AtomicU64::new(0),
            repeat: AtomicBool::new(repeat),
        }
    }

    #[inline]
    pub fn load_state(&self) -> AudioPlaybackState {
        let raw = self.state.load(Ordering::Acquire);

        // SAFETY: `state` is only ever modified via `store_state`, which casts valid `AudioPlaybackState`
        // variants to `u8`. `AudioPlaybackState` must be `#[repr(u8)]` so its discriminant values match `u8`
        // representations, making every value loaded from `state` a valid enum variant.
        unsafe { std::mem::transmute(raw) }
    }

    #[inline]
    pub fn store_state(&self, state: AudioPlaybackState) {
        self.state.store(state as u8, Ordering::Release);
    }

    #[inline]
    pub fn load_position(&self) -> Duration {
        Duration::from_nanos(self.position.load(Ordering::Acquire))
    }

    #[inline]
    pub fn store_position(&self, position: Duration) {
        let nanos = u64::try_from(position.as_nanos()).unwrap_or(u64::MAX);
        self.position.store(nanos, Ordering::Release);
    }

    #[inline]
    pub fn load_repeat(&self) -> bool {
        self.repeat.load(Ordering::Acquire)
    }

    #[inline]
    pub fn store_repeat(&self, repeat: bool) {
        self.repeat.store(repeat, Ordering::Release);
    }
}
