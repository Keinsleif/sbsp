// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

/// The output level of the two channels, written by whoever measures or
/// receives it and read by the UI.
#[derive(Clone, Default)]
pub struct SharedLevel {
    pub left: Arc<AtomicU32>,
    pub right: Arc<AtomicU32>,
}

impl SharedLevel {
    pub fn set(&self, left: f32, right: f32) {
        self.left.store(left.to_bits(), Ordering::Relaxed);
        self.right.store(right.to_bits(), Ordering::Relaxed);
    }

    pub fn set_left(&self, left: f32) {
        self.left.store(left.to_bits(), Ordering::Relaxed);
    }

    pub fn set_right(&self, right: f32) {
        self.right.store(right.to_bits(), Ordering::Relaxed);
    }

    pub fn get(&self) -> (f32, f32) {
        let l = f32::from_bits(self.left.load(Ordering::Relaxed));
        let r = f32::from_bits(self.right.load(Ordering::Relaxed));
        (l, r)
    }
}
