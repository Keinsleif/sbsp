// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::{path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize};

use crate::model::de_compat::{de_duration_or_f64_secs, de_option_duration_or_f64_secs};
use crate::model::units::{Decibels, DurationRange, EasingPower, Pan};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioCueParam {
    pub target: PathBuf,
    #[serde(default, deserialize_with = "de_option_duration_or_f64_secs")]
    pub start_time: Option<Duration>,
    pub fade_in_param: Option<FadeParam>,
    #[serde(default, deserialize_with = "de_option_duration_or_f64_secs")]
    pub end_time: Option<Duration>,
    pub fade_out_param: Option<FadeParam>,
    pub volume: Decibels,
    pub pan: Pan,
    pub repeat: bool,
    pub sound_type: SoundType,
    #[serde(default)]
    pub envelope: Vec<EnvelopeSegment>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FadeParam {
    #[serde(deserialize_with = "de_duration_or_f64_secs")]
    pub duration: Duration,
    pub easing: Easing,
}

impl Default for FadeParam {
    fn default() -> Self {
        Self {
            duration: Duration::from_secs(3),
            easing: Easing::InOutPow(EasingPower::QUAD),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeSegment {
    pub start: DurationRange,
    pub end: DurationRange,
    pub volume: Decibels,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(
    tag = "type",
    content = "intensity",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Easing {
    Linear,
    InPow(EasingPower),
    OutPow(EasingPower),
    InOutPow(EasingPower),
}

#[cfg(feature = "backend")]
impl Easing {
    #[inline]
    pub fn get_factor(&self, x: f64) -> f32 {
        let mut x = x.clamp(0.0, 1.0) as f32;
        match self {
            Easing::Linear => x,
            Easing::InPow(power) => x.powf(power.as_f32()),
            Easing::OutPow(power) => 1.0 - (1.0 - x).powf(power.as_f32()),
            Easing::InOutPow(power) => {
                x *= 2.0;
                if x < 1.0 {
                    0.5 * x.powf(power.as_f32())
                } else {
                    x = 2.0 - x;
                    0.5 * (1.0 - x.powf(power.as_f32())) + 0.5
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SoundType {
    Static,
    #[default]
    Streaming,
}
