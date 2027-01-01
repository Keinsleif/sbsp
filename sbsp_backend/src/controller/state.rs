// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;

use indexmap::map::IndexMap;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::cue::audio::Decibels;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackStatus {
    Loaded,
    PreWaiting,
    PreWaitPaused,
    Playing,
    Paused,
    Stopping,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default, Copy)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StateParam {
    #[default]
    None,
    Audio(AudioStateParam),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default, Copy)]
#[serde(rename_all = "camelCase")]
pub struct AudioStateParam {
    pub repeating: bool,
    pub volume: Decibels,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveCue {
    pub cue_id: Uuid,
    pub position: Duration,
    pub duration: Duration,
    pub status: PlaybackStatus,
    pub params: StateParam,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShowState {
    pub active_cues: IndexMap<Uuid, ActiveCue>,
}

impl ShowState {
    pub fn new() -> Self {
        Self {
            active_cues: IndexMap::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SyncData {
    pub latency: Duration,
    /// Every active cue as the host's state has it.
    pub cues: Vec<ActiveCue>,
}
