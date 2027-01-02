// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use rodio::SampleRate;

use crate::model::{
    cue::audio::{Easing, FadeParam},
    units::Decibels,
};

type FadeCompleted = bool;
type LevelChanged = bool;

struct VolumeFadeInfo {
    from: Decibels,
    to: Decibels,
    delta: Decibels,
    elapsed_frames: u64,
    total_frames: u64,
    inv_total_frames: f64,
    easing: Easing,
}

impl VolumeFadeInfo {
    fn new(from: Decibels, to: Decibels, fade_param: FadeParam, sample_rate: SampleRate) -> Self {
        let total_frames =
            (fade_param.duration.as_secs_f64() * sample_rate.get() as f64).round() as u64;
        Self {
            from,
            delta: to - from,
            to,
            elapsed_frames: 0,
            total_frames,
            inv_total_frames: if total_frames > 0 {
                1.0 / total_frames as f64
            } else {
                0.0
            },
            easing: fade_param.easing,
        }
    }
}

pub struct Volume {
    level: Decibels,
    sample_rate: SampleRate,
    fade_info: Option<VolumeFadeInfo>,
}

impl Volume {
    pub fn new(level: Decibels, sample_rate: SampleRate) -> Self {
        Self {
            level,
            fade_info: None,
            sample_rate,
        }
    }

    pub fn new_with_fade(
        init: Decibels,
        target: Decibels,
        fade_param: FadeParam,
        sample_rate: SampleRate,
    ) -> Self {
        let info = VolumeFadeInfo::new(init, target, fade_param, sample_rate);
        if info.total_frames == 0 {
            return Self::new(target, sample_rate);
        }
        Self {
            level: init,
            sample_rate,
            fade_info: Some(info),
        }
    }

    #[inline]
    pub fn level(&self) -> Decibels {
        self.level
    }

    #[inline]
    pub fn set_volume(&mut self, volume: Decibels, fade_param: FadeParam) {
        let info = VolumeFadeInfo::new(self.level, volume, fade_param, self.sample_rate);
        if info.total_frames == 0 {
            self.level = volume;
            self.fade_info = None;
        } else {
            self.fade_info = Some(info);
        }
    }

    #[inline]
    pub fn update(&mut self) -> (LevelChanged, FadeCompleted) {
        let info = match self.fade_info.as_mut() {
            Some(i) => i,
            None => return (false, false),
        };

        if info.elapsed_frames >= info.total_frames {
            self.level = info.to;
            self.fade_info = None;
            (true, true)
        } else {
            let progress = info
                .easing
                .get_factor(info.elapsed_frames as f64 * info.inv_total_frames);
            self.level = info.from + info.delta * progress;
            info.elapsed_frames += 1;
            (true, false)
        }
    }
}
