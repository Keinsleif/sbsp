// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use serde::{Deserialize, Serialize};

use crate::model::cue::audio::Decibels;

const DEFAULT_LUFS: Decibels = Decibels::new(-14.0).unwrap();

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ShowSettings {
    pub general: ShowGeneralSettings,
    pub audio: ShowAudioSettings,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ShowGeneralSettings {
    #[serde(default)]
    pub cursor_advance_trigger: CursorAdvanceTrigger,
    pub copy_assets_destination: String,
}

impl Default for ShowGeneralSettings {
    fn default() -> Self {
        Self {
            cursor_advance_trigger: CursorAdvanceTrigger::default(),
            copy_assets_destination: ".".to_string(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub enum CursorAdvanceTrigger {
    OnTriggered,
    OnCompleted,
    #[default]
    Manual,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ShowAudioSettings {
    pub mono_output: bool,
    pub lufs_target: Decibels,
}

impl Default for ShowAudioSettings {
    fn default() -> Self {
        Self {
            mono_output: false,
            lufs_target: DEFAULT_LUFS,
        }
    }
}
