// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

mod envelope;
mod shared;
mod state;
mod volume;

pub use self::state::AudioPlaybackState;

use std::{fs::File, num::NonZero, path::PathBuf, sync::Arc, time::Duration};

use rodio::{ChannelCount, Decoder, Sample, SampleRate, Source, source::SeekError};
use rtrb::{Consumer, Producer, RingBuffer};
use tokio::sync::oneshot;

use self::{envelope::Envelope, shared::AudioSourceShared, volume::Volume};
use super::{AudioCommandData, lowcost_skip::SkipDuration};
use crate::{
    engine::audio_engine::{
        NANOS_PER_SEC,
        format_adapter::{ChannelMapping, FormatAdapter},
        static_source::StaticSource,
    },
    model::{
        cue::audio::{Easing, EnvelopeSegment, FadeParam, SoundType},
        units::Decibels,
    },
};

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
        result: oneshot::Sender<Result<(), SeekError>>,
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
            Ok(Err(err)) => Err(err.into()),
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
            Ok(Err(err)) => Err(err.into()),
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

pub struct AudioSourceSettings {
    pub filepath: PathBuf,
    pub sound_type: SoundType,
    pub repeat: bool,
    pub start_time: Option<Duration>,
    pub end_time: Option<Duration>,
    pub fadeout_param: Option<FadeParam>,
    pub fadein_param: Option<FadeParam>,
    pub volume: Decibels,
    pub channel_mapping: ChannelMapping,
    pub output_channel_count: ChannelCount,
    pub output_sample_rate: SampleRate,
    pub envelope: Vec<EnvelopeSegment>,
}

impl AudioSourceSettings {
    pub fn from_audio_command(
        value: AudioCommandData,
        output_channel_count: ChannelCount,
        output_sample_rate: SampleRate,
    ) -> Self {
        Self {
            filepath: value.filepath,
            sound_type: value.sound_type,
            repeat: value.repeat,
            start_time: value.start_time,
            end_time: value.end_time,
            fadeout_param: value.fade_out_param,
            fadein_param: value.fade_in_param,
            volume: value.volume,
            channel_mapping: ChannelMapping::from_pan(value.pan),
            output_channel_count,
            output_sample_rate,
            envelope: value.envelope,
        }
    }
}

pub struct AudioSource {
    input: Box<dyn Source + Send>,
    state: AudioPlaybackState,
    shared: Arc<AudioSourceShared>,
    control: Consumer<AudioSourceControlCommand>,
    fadeout_param: FadeParam,
    sample_rate: SampleRate,
    channel_count: ChannelCount,
    update_interval: usize,
    current_channel: u16,
    frames_counted: usize,
    playing_frames_counted: u64,
    stop_on_fade_complete: bool,
    current_frame_factor: f32,
    transport_gain: Volume,
    level: Volume,
    fade: Volume,
    envelope: Envelope,
}

impl AudioSource {
    pub fn new(settings: AudioSourceSettings) -> Result<(Self, AudioSourceHandle), anyhow::Error> {
        let file = File::open(settings.filepath)?;
        let len = file.metadata()?.len();
        let decoder = Decoder::builder()
            .with_data(file)
            .with_byte_len(len)
            .with_seekable(true)
            .build()?;
        let ranged: Box<dyn Source + Send> = match (settings.start_time, settings.end_time) {
            (None, None) => Box::new(decoder),
            (None, Some(end)) => Box::new(decoder.take_duration(end)),
            (Some(start), None) => Box::new(SkipDuration::new(decoder, start)),
            (Some(start), Some(end)) => {
                Box::new(SkipDuration::new(decoder.take_duration(end), start))
            }
        };
        let adapted = FormatAdapter::new(
            ranged,
            settings.channel_mapping,
            settings.output_channel_count,
            settings.output_sample_rate,
        );

        let input: Box<dyn Source + Send> = match settings.sound_type {
            SoundType::Static => Box::new(StaticSource::new(adapted)),
            SoundType::Streaming => Box::new(adapted),
        };

        let shared = Arc::new(AudioSourceShared::new(settings.repeat));
        let (control_pr, control_co) = RingBuffer::new(32);
        let channels = input.channels();
        let sample_rate = input.sample_rate();
        let duration = input.total_duration().unwrap_or(Duration::ZERO);
        let update_interval = Self::calculate_interval(&sample_rate);
        let transport_gain = if let Some(fadein_param) = settings.fadein_param {
            Volume::new_with_fade(
                Decibels::MUTE,
                Decibels::IDENTITY,
                fadein_param,
                sample_rate,
            )
        } else {
            Volume::new(Decibels::IDENTITY, sample_rate)
        };
        let level = Volume::new(settings.volume, sample_rate);
        let fade = Volume::new(Decibels::IDENTITY, sample_rate);
        let envelope = Envelope::new(settings.envelope, duration, sample_rate);
        let current_frame_factor = transport_gain
            .level()
            .stack(level.level())
            .stack(fade.level())
            .stack(envelope.level())
            .as_amplitude();

        Ok((
            Self {
                input,
                state: AudioPlaybackState::Loaded,
                shared: shared.clone(),
                control: control_co,
                fadeout_param: settings.fadeout_param.unwrap_or(DEFAULT_FADE_PARAM),
                sample_rate,
                channel_count: channels,
                update_interval,
                current_channel: channels.get(),
                frames_counted: update_interval,
                playing_frames_counted: 0,
                stop_on_fade_complete: false,
                current_frame_factor,
                transport_gain,
                level,
                fade,
                envelope,
            },
            AudioSourceHandle {
                shared,
                control: control_pr,
                duration,
                volume: settings.volume,
            },
        ))
    }

    fn calculate_interval(sample_rate: &NonZero<u32>) -> usize {
        sample_rate.get() as usize / 1_000
    }
}

impl Iterator for AudioSource {
    type Item = Sample;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.current_channel >= self.channel_count.get() {
            self.current_channel = 0;

            if self.frames_counted >= self.update_interval {
                self.frames_counted = 0;

                if self.state.is_advancing() {
                    self.shared.store_position(frames_to_duration(
                        self.playing_frames_counted,
                        self.sample_rate,
                    ));
                }

                // Command Handling
                if let Ok(command) = self.control.pop() {
                    match command {
                        AudioSourceControlCommand::Start => {
                            if matches!(self.state, AudioPlaybackState::Loaded) {
                                self.state = AudioPlaybackState::Playing;
                            }
                        }
                        AudioSourceControlCommand::Pause => {
                            if matches!(
                                self.state,
                                AudioPlaybackState::Playing | AudioPlaybackState::Resuming
                            ) {
                                self.state = AudioPlaybackState::Pausing;
                                self.transport_gain
                                    .set_volume(Decibels::MUTE, DEFAULT_FADE_PARAM);
                            }
                        }
                        AudioSourceControlCommand::Resume => {
                            if matches!(self.state, AudioPlaybackState::Paused) {
                                self.state = AudioPlaybackState::Resuming;
                                self.transport_gain
                                    .set_volume(Decibels::IDENTITY, DEFAULT_FADE_PARAM);
                            }
                        }
                        AudioSourceControlCommand::SoftStop => match self.state {
                            AudioPlaybackState::Playing
                            | AudioPlaybackState::Pausing
                            | AudioPlaybackState::Resuming => {
                                self.state = AudioPlaybackState::SoftStopping;
                                self.transport_gain
                                    .set_volume(Decibels::MUTE, self.fadeout_param);
                            }
                            AudioPlaybackState::Loaded | AudioPlaybackState::Paused => {
                                self.state = AudioPlaybackState::Stopped;
                            }
                            _ => {}
                        },
                        AudioSourceControlCommand::HardStop => match self.state {
                            AudioPlaybackState::Playing
                            | AudioPlaybackState::Pausing
                            | AudioPlaybackState::Resuming
                            | AudioPlaybackState::SoftStopping => {
                                self.state = AudioPlaybackState::HardStopping;
                                self.transport_gain
                                    .set_volume(Decibels::MUTE, DEFAULT_FADE_PARAM);
                            }
                            AudioPlaybackState::Paused | AudioPlaybackState::Loaded => {
                                self.state = AudioPlaybackState::Stopped;
                            }
                            _ => {}
                        },
                        AudioSourceControlCommand::Seek { position, result } => {
                            let _ = result.send(self.try_seek(position));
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
                    self.shared.store_state(self.state);
                }
            }

            let (tg_changed, tg_done) = self.transport_gain.update();

            if tg_done {
                match self.state {
                    AudioPlaybackState::Pausing => {
                        self.state = AudioPlaybackState::Paused;
                    }
                    AudioPlaybackState::Resuming => {
                        self.state = AudioPlaybackState::Playing;
                    }
                    AudioPlaybackState::SoftStopping | AudioPlaybackState::HardStopping => {
                        self.state = AudioPlaybackState::Stopped;
                    }
                    _ => {}
                }
                // State publish
                self.shared.store_state(self.state);
            }
            let (level_changed, _) = self.level.update();
            let (fade_changed, fade_done) = self.fade.update();
            if fade_done && self.stop_on_fade_complete {
                self.stop_on_fade_complete = false;
                match self.state {
                    AudioPlaybackState::Playing
                    | AudioPlaybackState::Pausing
                    | AudioPlaybackState::Resuming
                    | AudioPlaybackState::SoftStopping => {
                        self.state = AudioPlaybackState::HardStopping;
                        self.transport_gain
                            .set_volume(Decibels::MUTE, DEFAULT_FADE_PARAM);
                    }
                    AudioPlaybackState::Paused | AudioPlaybackState::Loaded => {
                        self.state = AudioPlaybackState::Stopped;
                    }
                    _ => {}
                }
                self.shared.store_state(self.state);
            }

            if self.state.is_advancing() {
                let ev_changed = self.envelope.update(self.playing_frames_counted);
                if tg_changed || level_changed || fade_changed || ev_changed {
                    self.current_frame_factor = self
                        .transport_gain
                        .level()
                        .stack(self.level.level())
                        .stack(self.fade.level())
                        .stack(self.envelope.level())
                        .as_amplitude();
                }

                self.playing_frames_counted += 1;
            }

            self.frames_counted += 1;
        }

        // return samples
        let sample = match self.state {
            AudioPlaybackState::Loaded | AudioPlaybackState::Paused => Some(0.0),
            AudioPlaybackState::Stopped | AudioPlaybackState::Completed => None,
            _advancing => {
                let mut sample = self.input.next();
                if sample.is_none() && self.shared.load_repeat() {
                    let _ = self.try_seek(Duration::ZERO);
                    sample = self.input.next();
                }
                if sample.is_none() {
                    self.state = match self.state {
                        AudioPlaybackState::SoftStopping | AudioPlaybackState::HardStopping => {
                            AudioPlaybackState::Stopped
                        }
                        _ => AudioPlaybackState::Completed,
                    };
                    // State publish
                    self.shared.store_state(self.state);
                }
                sample.map(|s| s * self.current_frame_factor)
            }
        };

        self.current_channel += 1;

        sample
    }
}

impl Source for AudioSource {
    #[inline]
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    #[inline]
    fn channels(&self) -> ChannelCount {
        self.channel_count
    }

    #[inline]
    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    #[inline]
    fn total_duration(&self) -> Option<Duration> {
        self.input.total_duration()
    }

    #[inline]
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.input.try_seek(pos)?;

        // Clamp to `total_duration`, similar to the saturating seek on the decoder side.
        let target = match self.input.total_duration() {
            Some(total) if pos > total => total,
            _ => pos,
        };

        // Update `frame_count` using integer arithmetic, while preventing overflow and rounding errors.
        let sample_rate = self.input.sample_rate().get() as u128;
        let new_frame = target.as_secs() as u128 * sample_rate
            + (target.subsec_nanos() as u128 * sample_rate) / NANOS_PER_SEC as u128;

        self.playing_frames_counted = new_frame as u64;
        self.envelope.seek(new_frame as u64);

        self.shared.store_position(pos);
        self.frames_counted = 0;
        Ok(())
    }
}

impl Drop for AudioSource {
    fn drop(&mut self) {
        if !self.shared.load_state().is_stopped() {
            self.shared.store_state(AudioPlaybackState::Stopped);
        }
    }
}

fn frames_to_duration(frames: u64, sample_rate: NonZero<u32>) -> Duration {
    let rate = u64::from(sample_rate.get());
    Duration::from_secs(frames / rate) + Duration::from_nanos(frames % rate * NANOS_PER_SEC / rate)
}
