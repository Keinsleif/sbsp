// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use core::f32;
use std::{num::NonZero, time::Duration};

use rodio::{ChannelCount, SampleRate, Source, source::SeekError};

use crate::level::SharedLevel;

#[derive(Clone)]
pub struct LevelMeter<I> {
    input: I,
    shared: SharedLevel,
    channels: NonZero<u16>,
    current_channel: u16,
    peak_frame: (f32, f32),
    frames_counted: usize,
    update_interval: usize,
}

impl<I> LevelMeter<I>
where
    I: Source,
{
    pub fn new(input: I, shared: SharedLevel) -> Self {
        let channels = input.channels();
        let update_interval = (input.sample_rate().get() as f64 * 0.005) as usize;
        Self {
            input,
            shared,
            channels,
            current_channel: 0,
            frames_counted: 0,
            peak_frame: (0.0, 0.0),
            update_interval,
        }
    }
}

impl<I> Iterator for LevelMeter<I>
where
    I: Source,
{
    type Item = <I as Iterator>::Item;

    #[inline]
    fn next(&mut self) -> Option<I::Item> {
        let sample = self.input.next()?;
        let level = sample.abs();
        match self.current_channel {
            0 => self.peak_frame.0 = self.peak_frame.0.max(level),
            1 => self.peak_frame.1 = self.peak_frame.1.max(level),
            _ => {}
        }

        self.current_channel += 1;

        if self.current_channel >= self.channels.get() {
            self.current_channel = 0;
            self.frames_counted += 1;
            if self.frames_counted == self.update_interval {
                self.shared.set(self.peak_frame.0, self.peak_frame.1);
                self.peak_frame = (0.0, 0.0);
                self.frames_counted = 0;
            }
        }

        Some(sample)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.input.size_hint()
    }
}

impl<I> Source for LevelMeter<I>
where
    I: Source,
{
    #[inline]
    fn current_span_len(&self) -> Option<usize> {
        self.input.current_span_len()
    }

    #[inline]
    fn channels(&self) -> ChannelCount {
        self.input.channels() as ChannelCount
    }

    #[inline]
    fn sample_rate(&self) -> SampleRate {
        self.input.sample_rate()
    }

    #[inline]
    fn total_duration(&self) -> Option<Duration> {
        self.input.total_duration()
    }

    #[inline]
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let res = self.input.try_seek(pos);
        if res.is_ok() {
            self.peak_frame = (0.0, 0.0);
            self.frames_counted = 0;
        }
        res
    }
}
