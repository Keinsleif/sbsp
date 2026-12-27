// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

mod envelope;
mod shared;
mod state;
mod volume;

pub use self::state::AudioPlaybackState;

use std::{
    f32::consts::SQRT_2,
    num::NonZero,
    ops::{Deref, DerefMut},
    sync::Arc,
    time::Duration,
};

use rodio::{
    ChannelCount, Sample, SampleRate, Source,
    source::{SeekError, TakeDuration},
};
use rtrb::{Consumer, Producer, RingBuffer};
use tokio::sync::oneshot;

use self::{envelope::Envelope, shared::AudioSourceShared, volume::Volume};
use super::{AudioCommandData, lowcost_skip::SkipDuration};
use crate::{
    engine::audio_engine::NANOS_PER_SEC,
    model::cue::audio::{Decibels, Easing, EnvelopeSegment, FadeParam},
};

const MAX_CHANNELS: u16 = 128;

const DEFAULT_FADE_PARAM: FadeParam = FadeParam {
    duration: Duration::from_millis(10),
    easing: Easing::Linear,
};

enum AudioSourceControlCommand {
    Start,
    Pause,
    Resume,
    SoftStop,
    HardStop,
    Seek {
        position: Duration,
        result: oneshot::Sender<Result<(), anyhow::Error>>,
    },
    SetLevel {
        level: Decibels,
    },
    SetFade {
        level: Decibels,
        fade_param: FadeParam,
        stop_on_complete: bool,
    },
}

pub struct AudioSourceHandle {
    shared: Arc<AudioSourceShared>,
    control: Producer<AudioSourceControlCommand>,
    pub duration: Duration,
    volume: Decibels,
}

impl AudioSourceHandle {
    pub fn state(&self) -> AudioPlaybackState {
        self.shared.load_state()
    }

    pub fn position(&self) -> Duration {
        self.shared.load_position()
    }

    pub fn is_repeating(&self) -> bool {
        self.shared.load_repeat()
    }

    pub fn get_volume(&self) -> Decibels {
        self.volume
    }

    pub fn start(&mut self) {
        if self.shared.load_state() == AudioPlaybackState::Loaded
            && self.control.push(AudioSourceControlCommand::Start).is_err()
        {
            log::error!("Failed to send start command to audio thread");
        }
    }

    pub fn resume(&mut self) {
        if self.shared.load_state() == AudioPlaybackState::Paused
            && self
                .control
                .push(AudioSourceControlCommand::Resume)
                .is_err()
        {
            log::error!("Failed to send resume command to audio thread");
        }
    }

    pub fn pause(&mut self) {
        if self.control.push(AudioSourceControlCommand::Pause).is_err() {
            log::error!("Failed to send pause command to audio thread");
        }
    }

    pub fn stop(&mut self, is_hard: bool) {
        let state = self.shared.load_state();
        if state == AudioPlaybackState::Stopped || state == AudioPlaybackState::Completed {
            return;
        }
        let command = if is_hard {
            AudioSourceControlCommand::HardStop
        } else {
            AudioSourceControlCommand::SoftStop
        };
        if self.control.push(command).is_err() {
            log::error!("Failed to send stop command to audio thread");
        }
    }

    pub async fn seek_to(&mut self, position: Duration) -> Result<Duration, anyhow::Error> {
        let (result_tx, result_rx) = oneshot::channel();
        let position = position.clamp(Duration::ZERO, self.duration);
        if self
            .control
            .push(AudioSourceControlCommand::Seek {
                position,
                result: result_tx,
            })
            .is_err()
        {
            log::error!("Failed to send seek command to audio thread");
        }
        match result_rx.await {
            Ok(Ok(_)) => Ok(position),
            Ok(Err(err)) => Err(err),
            Err(err) => Err(anyhow::anyhow!("failed to retrieve seek result. {}", err)),
        }
    }

    pub async fn seek_by(
        &mut self,
        amount: Duration,
        is_forward: bool,
    ) -> Result<Duration, anyhow::Error> {
        let (result_tx, result_rx) = oneshot::channel();
        let position = if is_forward {
            self.position().saturating_add(amount).min(self.duration)
        } else {
            self.position().saturating_sub(amount)
        };
        if self
            .control
            .push(AudioSourceControlCommand::Seek {
                position,
                result: result_tx,
            })
            .is_err()
        {
            log::error!("Failed to send seek command to audio thread");
        }
        match result_rx.await {
            Ok(Ok(_)) => Ok(position),
            Ok(Err(err)) => Err(err),
            Err(err) => Err(anyhow::anyhow!("failed to retrieve seek result. {}", err)),
        }
    }

    pub fn set_repeat(&self, value: bool) {
        self.shared.store_repeat(value);
    }

    pub fn set_volume(&mut self, volume: Decibels) {
        self.volume = volume;
        if self
            .control
            .push(AudioSourceControlCommand::SetLevel { level: volume })
            .is_err()
        {
            log::error!("Failed to send set_volume command to audio thread");
        }
    }

    pub fn set_fade(&mut self, volume: Decibels, fade_param: FadeParam, stop_on_complete: bool) {
        if self
            .control
            .push(AudioSourceControlCommand::SetFade {
                level: volume,
                fade_param,
                stop_on_complete,
            })
            .is_err()
        {
            log::error!("Failed to send set_fade command to audio thread");
        }
    }
}

pub struct ChannelMapping {
    input_channels: usize,
    output_channels: usize,
    map: Box<[f32]>,
}

impl ChannelMapping {
    pub fn auto_map(in_n: usize, out_n: usize) -> Self {
        let mut map = vec![0.0; in_n * out_n].into_boxed_slice();
        match (in_n, out_n) {
            (1, 2) => {
                map[0] = 1.0;
                map[1] = 1.0;
            }
            (2, 1) => {
                map[0] = 0.5;
                map[1] = 0.5;
            }
            (in_n, out_n) if in_n == out_n => {
                for i in 0..out_n {
                    map[i * out_n + i] = 1.0;
                }
            }
            (in_n, out_n) => {
                for i in 0..in_n.min(out_n) {
                    map[i * out_n + i] = 1.0;
                }
            }
        }
        Self {
            input_channels: in_n,
            output_channels: out_n,
            map,
        }
    }

    /// generate channel mapping from pannig (-1.0..1.0 mapped to L..R). other channels are ignored.
    pub fn from_pan(pan: f32) -> Self {
        let mut map = vec![0.0; 4].into_boxed_slice();
        let pan = pan.clamp(-1.0, 1.0);
        let right_amount = (pan + 1.0) * 0.5;
        map[0] = (1.0 - right_amount).sqrt() * SQRT_2;
        map[3] = right_amount.sqrt() * SQRT_2;
        Self {
            input_channels: 2,
            output_channels: 2,
            map,
        }
    }

    #[inline]
    pub fn get_factor(&self, in_n: usize, out_n: usize) -> f32 {
        if in_n < self.input_channels && out_n < self.output_channels {
            self.map[in_n * self.output_channels + out_n]
        } else {
            0.0
        }
    }
}

pub struct AudioSourceSettings {
    pub repeat: bool,
    pub start_time: Option<Duration>,
    pub end_time: Option<Duration>,
    pub fadeout_param: Option<FadeParam>,
    pub fadein_param: Option<FadeParam>,
    pub volume: Decibels,
    pub channel_mapping: ChannelMapping,
    pub envelope: Vec<EnvelopeSegment>,
}

impl From<&AudioCommandData> for AudioSourceSettings {
    fn from(value: &AudioCommandData) -> Self {
        Self {
            repeat: value.repeat,
            start_time: value.start_time,
            end_time: value.end_time,
            fadeout_param: value.fade_out_param,
            fadein_param: value.fade_in_param,
            volume: value.volume,
            channel_mapping: ChannelMapping::auto_map(2, 2),
            envelope: value.envelope.clone(),
        }
    }
}

enum InnerSource<I> {
    Original(I),
    Skipped(SkipDuration<I>),
    Taken(TakeDuration<I>),
    Ranged(SkipDuration<TakeDuration<I>>),
}

impl<I> Deref for InnerSource<I>
where
    I: Source + 'static,
{
    type Target = dyn Source;

    fn deref(&self) -> &Self::Target {
        match self {
            InnerSource::Original(inner) => inner as &dyn Source,
            InnerSource::Skipped(skip_duration) => skip_duration as &dyn Source,
            InnerSource::Taken(take_duration) => take_duration as &dyn Source,
            InnerSource::Ranged(skip_duration) => skip_duration as &dyn Source,
        }
    }
}

impl<I> DerefMut for InnerSource<I>
where
    I: Source + 'static,
{
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            InnerSource::Original(inner) => inner as &mut dyn Source,
            InnerSource::Skipped(skip_duration) => skip_duration as &mut dyn Source,
            InnerSource::Taken(take_duration) => take_duration as &mut dyn Source,
            InnerSource::Ranged(skip_duration) => skip_duration as &mut dyn Source,
        }
    }
}

pub struct AudioSource<I>
where
    I: Source,
{
    input: InnerSource<I>,
    shared: Arc<AudioSourceShared>,
    control: Consumer<AudioSourceControlCommand>,
    settings: AudioSourceSettings,
    fadeout_param: FadeParam,
    current_channel: u16,
    offset_position: Duration,
    frames_counted: usize,
    playing_frames_counted: u64,
    update_interval: usize,
    current_span_channels: ChannelCount,
    current_span_sample_rate: SampleRate,
    transport_gain: Volume,
    level: Volume,
    fade: Volume,
    stop_on_fade_complete: bool,
    envelope: Envelope,
    output_buffer: Box<[Sample]>,
}

impl<I> AudioSource<I>
where
    I: Source + 'static,
{
    pub fn new(input: I, settings: AudioSourceSettings) -> (Self, AudioSourceHandle)
    where
        I: Source,
    {
        let channels = input.channels();
        let sample_rate = input.sample_rate();
        let fadeout_param = settings.fadeout_param.unwrap_or(DEFAULT_FADE_PARAM);
        let shared = Arc::new(AudioSourceShared::new(settings.repeat));
        let (control_pr, control_co) = RingBuffer::new(32);
        let control_volume = if let Some(fadein_param) = settings.fadein_param {
            Volume::new_with_fade(Decibels::MUTE, Decibels::IDENTITY, fadein_param)
        } else {
            Volume::new(Decibels::IDENTITY)
        };
        let volume_db = settings.volume;
        let envelope = settings.envelope.clone();
        let output_buffer = vec![0.0; settings.channel_mapping.output_channels].into_boxed_slice();
        let update_interval = Self::calculate_interval(&sample_rate);

        let input = match (settings.start_time, settings.end_time) {
            (None, None) => InnerSource::Original(input),
            (None, Some(end)) => InnerSource::Taken(input.take_duration(end)),
            (Some(start), None) => InnerSource::Skipped(SkipDuration::new(input, start)),
            (Some(start), Some(end)) => {
                InnerSource::Ranged(SkipDuration::new(input.take_duration(end), start))
            }
        };

        let duration = input.total_duration().unwrap_or(Duration::ZERO);

        (
            Self {
                input,
                shared: shared.clone(),
                control: control_co,
                settings,
                fadeout_param,
                current_channel: channels.get(),
                output_buffer,
                current_span_channels: channels,
                current_span_sample_rate: sample_rate,
                offset_position: Duration::ZERO,
                frames_counted: update_interval,
                playing_frames_counted: 0,
                update_interval,
                transport_gain: control_volume,
                level: Volume::new(volume_db),
                fade: Volume::new(Decibels::IDENTITY),
                stop_on_fade_complete: false,
                envelope: Envelope::new(envelope, duration),
            },
            AudioSourceHandle {
                shared,
                control: control_pr,
                duration,
                volume: volume_db,
            },
        )
    }

    fn calculate_interval(sample_rate: &NonZero<u32>) -> usize {
        sample_rate.get() as usize / 1_000
    }
}

impl<I> Iterator for AudioSource<I>
where
    I: Source + 'static,
{
    type Item = Sample;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let mut state = self.shared.load_state();

        if self.current_channel >= self.settings.channel_mapping.output_channels as u16 {
            self.current_channel = 0;

            if self.frames_counted >= self.update_interval {
                self.frames_counted = 0;

                if state.is_advancing() {
                    self.shared.store_position(
                        self.offset_position
                            + frames_to_duration(
                                self.playing_frames_counted,
                                self.current_span_sample_rate,
                            ),
                    );
                }

                // Command Handling
                if let Ok(command) = self.control.pop() {
                    match command {
                        AudioSourceControlCommand::Start => {
                            if matches!(state, AudioPlaybackState::Loaded) {
                                state = AudioPlaybackState::Playing;
                            }
                        }
                        AudioSourceControlCommand::Pause => {
                            if matches!(
                                state,
                                AudioPlaybackState::Playing | AudioPlaybackState::Resuming
                            ) {
                                state = AudioPlaybackState::Pausing;
                                self.transport_gain
                                    .set_volume(Decibels::MUTE, DEFAULT_FADE_PARAM);
                            }
                        }
                        AudioSourceControlCommand::Resume => {
                            if matches!(state, AudioPlaybackState::Paused) {
                                state = AudioPlaybackState::Resuming;
                                self.transport_gain
                                    .set_volume(Decibels::IDENTITY, DEFAULT_FADE_PARAM);
                            }
                        }
                        AudioSourceControlCommand::SoftStop => match state {
                            AudioPlaybackState::Playing
                            | AudioPlaybackState::Pausing
                            | AudioPlaybackState::Resuming => {
                                state = AudioPlaybackState::SoftStopping;
                                self.transport_gain
                                    .set_volume(Decibels::MUTE, self.fadeout_param);
                            }
                            AudioPlaybackState::Loaded | AudioPlaybackState::Paused => {
                                state = AudioPlaybackState::Stopped;
                            }
                            _ => {}
                        },
                        AudioSourceControlCommand::HardStop => match state {
                            AudioPlaybackState::Playing
                            | AudioPlaybackState::Pausing
                            | AudioPlaybackState::Resuming
                            | AudioPlaybackState::SoftStopping => {
                                state = AudioPlaybackState::HardStopping;
                                self.transport_gain
                                    .set_volume(Decibels::MUTE, DEFAULT_FADE_PARAM);
                            }
                            AudioPlaybackState::Paused | AudioPlaybackState::Loaded => {
                                state = AudioPlaybackState::Stopped;
                            }
                            _ => {}
                        },
                        AudioSourceControlCommand::Seek { position, result } => {
                            let _ = result.send(self.try_seek(position).map_err(|err| err.into()));
                        }
                        AudioSourceControlCommand::SetLevel { level } => {
                            self.level.set_volume(level, DEFAULT_FADE_PARAM);
                        }
                        AudioSourceControlCommand::SetFade {
                            level,
                            fade_param,
                            stop_on_complete,
                        } => {
                            self.stop_on_fade_complete = stop_on_complete;
                            self.fade.set_volume(level, fade_param);
                        }
                    }

                    // State publish
                    self.shared.store_state(state);
                }
            }

            let dt =
                Duration::from_nanos(NANOS_PER_SEC / self.current_span_sample_rate.get() as u64);
            if self.transport_gain.update(dt) {
                match state {
                    AudioPlaybackState::Pausing => {
                        state = AudioPlaybackState::Paused;
                    }
                    AudioPlaybackState::Resuming => {
                        state = AudioPlaybackState::Playing;
                    }
                    AudioPlaybackState::SoftStopping | AudioPlaybackState::HardStopping => {
                        state = AudioPlaybackState::Stopped;
                    }
                    _ => {}
                }
                // State publish
                self.shared.store_state(state);
            }
            self.level.update(dt);
            if self.fade.update(dt) && self.stop_on_fade_complete {
                self.stop_on_fade_complete = false;
                match state {
                    AudioPlaybackState::Playing
                    | AudioPlaybackState::Pausing
                    | AudioPlaybackState::Resuming
                    | AudioPlaybackState::SoftStopping => {
                        state = AudioPlaybackState::HardStopping;
                        self.transport_gain
                            .set_volume(Decibels::MUTE, DEFAULT_FADE_PARAM);
                    }
                    AudioPlaybackState::Paused | AudioPlaybackState::Loaded => {
                        state = AudioPlaybackState::Stopped;
                    }
                    _ => {}
                }
                self.shared.store_state(state);
            }

            if state.is_advancing() {
                let factor = (self
                    .transport_gain
                    .level
                    .stack(self.level.level)
                    .stack(self.fade.level)
                    .stack(self.envelope.update(
                        self.offset_position
                            + frames_to_duration(
                                self.playing_frames_counted,
                                self.current_span_sample_rate,
                            ),
                    )))
                .as_amplitude();

                let mut completed = false;
                let mut inputs = [0.0; MAX_CHANNELS as usize];
                for i in 0..self.current_span_channels.get().min(MAX_CHANNELS) {
                    let sample = self.input.next();
                    if let Some(s) = sample {
                        inputs[i as usize] = s;
                    } else {
                        completed = true;
                        break;
                    }
                }

                if !completed {
                    for out_n in 0..self.settings.channel_mapping.output_channels {
                        let mut out = 0.0;
                        for (in_n, src) in inputs
                            .iter()
                            .take(self.settings.channel_mapping.input_channels)
                            .enumerate()
                        {
                            out += self.settings.channel_mapping.get_factor(in_n, out_n) * src;
                        }
                        self.output_buffer[out_n] = out * factor;
                    }
                } else if self.shared.load_repeat() {
                    let _ = self.try_seek(Duration::ZERO);
                } else {
                    state = match state {
                        AudioPlaybackState::SoftStopping | AudioPlaybackState::HardStopping => {
                            AudioPlaybackState::Stopped
                        }
                        _ => AudioPlaybackState::Completed,
                    };
                    // State publish
                    self.shared.store_state(state);
                };

                self.playing_frames_counted += 1;
            }

            self.frames_counted += 1;
        }

        // return samples
        let sample = match state {
            AudioPlaybackState::Loaded | AudioPlaybackState::Paused => Some(0.0),
            AudioPlaybackState::Stopped | AudioPlaybackState::Completed => None,
            _advancing => Some(self.output_buffer[self.current_channel as usize]),
        };

        self.current_channel += 1;

        sample
    }
}

impl<I> Source for AudioSource<I>
where
    I: Source + 'static,
{
    #[inline]
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    #[inline]
    fn channels(&self) -> ChannelCount {
        NonZero::new(self.settings.channel_mapping.output_channels as u16).unwrap() as ChannelCount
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
        let result = self.input.try_seek(pos);
        if result.is_ok() {
            self.offset_position = pos;
            self.shared.store_position(pos);
            self.envelope.seek(pos);
            self.playing_frames_counted = 0;
            self.frames_counted = 0;
            self.current_channel = 0;
        }
        result
    }
}

impl<I> Drop for AudioSource<I>
where
    I: Source,
{
    fn drop(&mut self) {
        if !self.shared.load_state().is_stopped() {
            self.shared.store_state(AudioPlaybackState::Stopped);
        }
    }
}

fn frames_to_duration(frames: u64, sample_rate: NonZero<u32>) -> Duration {
    let rate = u64::from(sample_rate.get());
    Duration::from_secs(frames / rate) + Duration::from_nanos(frames % rate * 1_000_000_000 / rate)
}
