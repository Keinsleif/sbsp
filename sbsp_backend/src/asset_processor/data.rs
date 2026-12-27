// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};

use crate::model::cue::audio::Decibels;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssetData {
    pub metadata: AssetMetadata,
    pub waveform: Vec<f32>,
    pub integrated_lufs: Option<Decibels>,
    pub peak: Decibels,
    pub start_time: Option<Duration>,
    pub end_time: Option<Duration>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssetMetadata {
    pub path: PathBuf,
    pub duration: Option<Duration>,
    pub channel_count: Option<u16>,
    pub sample_rate: u32,
}
