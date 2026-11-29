// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::ops::{Deref, DerefMut};

use serde::{Serialize, de::DeserializeOwned};

/// The settings of this browser, kept in its `localStorage`.
#[derive(Clone)]
pub struct SettingsManager<T>{
    settings: T,
}

impl<T> Default for SettingsManager<T>
where
    T: Serialize + DeserializeOwned + Clone + Default + Send + Sync + 'static,
{
    fn default() -> Self {
        Self {
            settings: T::default(),
        }
    }
}

const SETTINGS_KEY: &str = "sbsp.web.settings";

impl<T> SettingsManager<T>
where
    T: Serialize + DeserializeOwned + Clone + Default + Send + Sync + 'static,
{
    pub fn apply(&mut self, new_settings: T) {
        self.settings = new_settings;
    }

    #[allow(clippy::manual_async_fn)]
    pub fn load_task(&self) -> impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static {
        async move {
            if let Some(content) = crate::platform::browser::get(SETTINGS_KEY) {
                let new_settings = serde_json::from_str::<T>(&content)?;
    
                log::info!("GlobalSettings loaded from browser storage");
                Ok(new_settings)
            } else {
                Err(anyhow::anyhow!(
                    "Settings storage unavailable. Settings only exist in memory."
                ))
            }
        }
    }

    pub fn save_task(&self) -> impl Future<Output = anyhow::Result<()>> + Send + 'static {
        let settings = self.settings.clone();
        async move {
            let content = serde_json::to_string_pretty(&settings)?;
            crate::platform::browser::set(SETTINGS_KEY, &content);
            log::info!("GlobalSettings saved to browser storage");
            Ok(())
        }
    }

    // pub async fn import_task(path: PathBuf) -> anyhow::Result<T> {
    //     let content = fs::read_to_string(path).await?;
    //     let settings = task::spawn_blocking(move || serde_json::from_str::<T>(&content)).await??;
    //     Ok(settings)
    // }

    // pub async fn export(path: PathBuf, settings: T) -> anyhow::Result<()> {
    //     task::spawn_blocking(move || -> anyhow::Result<()> {
    //         let content = serde_json::to_string_pretty(&settings)?;
    //         atomic_write::write_atomic(&path, content.as_bytes())?;
    //         log::info!("GlobalSettings saved to: {}", path.display());
    //         Ok(())
    //     })
    //     .await?
    // }
}

impl<T> Deref for SettingsManager<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.settings
    }
}

impl<T> DerefMut for SettingsManager<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.settings
    }
}
