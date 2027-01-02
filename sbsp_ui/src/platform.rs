// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

#[cfg(not(target_arch = "wasm32"))]
pub mod atomic_write;
#[cfg(target_arch = "wasm32")]
pub mod browser;
#[cfg(any(feature = "host", feature = "remote"))]
pub mod files;
#[cfg(not(target_arch = "wasm32"))]
pub mod logging;
#[cfg(all(target_os = "macos", backend))]
pub mod native_menu;
pub mod power;
pub mod text_prompt;
pub mod time;
#[cfg(installer)]
pub mod update;

/// Waits for `duration` without blocking the thread.
#[cfg(client)]
pub async fn sleep(duration: std::time::Duration) {
    #[cfg(target_arch = "wasm32")]
    gloo_timers::future::sleep(duration).await;
    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(duration).await;
}

pub fn is_mac() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        cfg!(target_os = "macos")
    }
    #[cfg(target_arch = "wasm32")]
    {
        *browser::IS_MACOS
    }
}
