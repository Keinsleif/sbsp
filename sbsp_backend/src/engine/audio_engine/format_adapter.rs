// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::{ops::Range, time::Duration};

use rodio::{ChannelCount, Sample, SampleRate, Source, source::SeekError};
use rubato::{
    Indexing, Resampler as _, SincInterpolationParameters,
    audioadapter_buffers::direct::InterleavedSlice,
};

use crate::model::units::Pan;

/// Input frames handled per `Engine::process` call.
const CHUNK_FRAMES: usize = 1024;

#[derive(Debug, Clone)]
pub enum ChannelMapping {
    #[allow(dead_code)]
    Matrix {
        input_channels: usize,
        output_channels: ChannelCount,
        map: Box<[f32]>,
    },
    Pan {
        left: f32,
        right: f32,
    },
}

impl ChannelMapping {
    /// `map` holds the factors as `map[input * output_channels + output]`.
    /// Returns `None` if the length does not match the channel counts.
    #[allow(dead_code)]
    pub fn new(
        input_channels: ChannelCount,
        output_channels: ChannelCount,
        map: impl Into<Box<[f32]>>,
    ) -> Option<Self> {
        let input_channels = input_channels.get() as usize;
        let map = map.into();
        (map.len() == input_channels * output_channels.get() as usize).then_some(Self::Matrix {
            input_channels,
            output_channels,
            map,
        })
    }

    #[allow(dead_code)]
    pub fn auto_map(in_nz: ChannelCount, out_nz: ChannelCount) -> Self {
        let in_n = in_nz.get() as usize;
        let out_n = out_nz.get() as usize;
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
            (in_n, out_n) => {
                for i in 0..in_n.min(out_n) {
                    map[i * out_n + i] = 1.0;
                }
            }
        }
        Self::Matrix {
            input_channels: in_n,
            output_channels: out_nz,
            map,
        }
    }

    /// generate channel mapping from pannig (-1.0..1.0 mapped to L..R). other channels are ignored.
    pub fn from_pan(pan: Pan) -> Self {
        let gain = pan.as_lr_gain();
        Self::Pan {
            left: gain.0,
            right: gain.1,
        }
    }

    /// Factor from input channel `in_n` to output channel `out_n`.
    /// Channels outside of the matrix are silent.
    #[inline]
    pub fn get_factor(&self, in_n: usize, out_n: usize) -> f32 {
        match self {
            Self::Matrix {
                input_channels,
                output_channels,
                map,
            } => {
                if in_n < *input_channels && out_n < output_channels.get() as usize {
                    map[in_n * output_channels.get() as usize + out_n]
                } else {
                    0.0
                }
            }
            Self::Pan { left, right } => match (in_n, out_n) {
                (0, 0) => *left,
                (1, 1) => *right,
                _ => 0.0,
            },
        }
    }

    fn is_identity(&self, channels: usize) -> bool {
        match self {
            Self::Matrix {
                input_channels,
                output_channels,
                map,
            } => {
                let out_n = output_channels.get() as usize;
                *input_channels == out_n
                    && map
                        .iter()
                        .enumerate()
                        .all(|(i, &f)| f == if i / out_n == i % out_n { 1.0 } else { 0.0 })
            }
            Self::Pan { left, right } => {
                channels == 2 && (left - 1.0).abs() < 1e-6 && (right - 1.0).abs() < 1e-6
            }
        }
    }

    fn mix(&self, frame: &[Sample], out_n: usize, out_ch: usize) -> Sample {
        match self {
            Self::Matrix { .. } => frame
                .iter()
                .enumerate()
                .map(|(in_n, sample)| sample * self.get_factor(in_n, out_n))
                .sum(),
            Self::Pan { .. } if out_ch == 1 => {
                let n = frame.len().min(2);
                frame[..n].iter().sum::<Sample>() / n as Sample
            }
            Self::Pan { left, right } => match out_n {
                0 => frame[0] * left,
                1 => frame[frame.len().min(2) - 1] * right,
                _ => 0.0,
            },
        }
    }
}

fn high_quality_parameters() -> SincInterpolationParameters {
    let window = rubato::WindowFunction::BlackmanHarris2;
    let sinc_len = 128;
    // based on example fixedout_ramp64.rs in the rubato repo
    SincInterpolationParameters {
        sinc_len,
        f_cutoff: None,
        oversampling_factor: 512,
        interpolation: rubato::SincInterpolationType::Quadratic, // highest quality
        window,
    }
}

type Format = (ChannelCount, SampleRate);

/// Reads frames from the input while tracking its spans.
#[derive(Debug)]
struct SpanReader<I> {
    input: I,
    /// The most recently read frame.
    frame: Vec<Sample>,
    format: Option<Format>,
    span_remaining: usize,
    /// `false` while the position inside the current span is unknown.
    synced: bool,
}

impl<I: Source> SpanReader<I> {
    fn new(input: I) -> Self {
        let frame = Vec::with_capacity(input.channels().get() as usize);
        Self {
            input,
            frame,
            format: None,
            span_remaining: 0,
            synced: false,
        }
    }

    fn read_frame(&mut self) -> Option<Format> {
        // The input may update its parameters only when the first sample of a new span is pulled.
        let first = self.input.next()?;

        if !self.synced || self.span_remaining == 0 {
            let format = (self.input.channels(), self.input.sample_rate());
            // After a seek, an observed change marks the head of a span.
            self.synced |= self.format.is_some_and(|prev| prev != format);
            self.format = Some(format);
            self.span_remaining = self.input.current_span_len().unwrap_or(usize::MAX);
        }

        let format = self.format?;
        let channels = format.0.get() as usize;
        self.frame.clear();
        self.frame.push(first);
        self.frame.extend(self.input.by_ref().take(channels - 1));
        self.frame.resize(channels, 0.0);
        self.span_remaining = self.span_remaining.saturating_sub(channels);
        Some(format)
    }

    fn reset_after_seek(&mut self) {
        self.format = None;
        self.span_remaining = 0;
        self.synced = false;
    }
}

#[derive(Debug)]
enum Kind {
    Passthrough,
    Resample(Box<rubato::Async<Sample>>),
}

/// Converts the sample rate of one segment (a run of input with an unchanged format).
#[derive(Debug)]
struct Engine {
    kind: Kind,
    source_rate: SampleRate,
    channels: usize,
    input: Vec<Sample>,
    output: Vec<Sample>,
    frames_in: u64,
    frames_out: u64,
    delay_left: usize,
}

impl Engine {
    fn new(source_rate: SampleRate, target_rate: SampleRate, channels: usize) -> Self {
        let (kind, output_frames) = if source_rate == target_rate {
            (Kind::Passthrough, CHUNK_FRAMES)
        } else {
            let resampler = rubato::Async::new_sinc(
                target_rate.get() as f64 / source_rate.get() as f64,
                1.0,
                &high_quality_parameters(),
                CHUNK_FRAMES,
                channels,
                rubato::FixedAsync::Input,
            )
            .expect("sample rates and channel count are non zero");
            let output_frames = resampler.output_frames_max();
            (Kind::Resample(Box::new(resampler)), output_frames)
        };

        let mut engine = Self {
            kind,
            source_rate,
            channels,
            input: Vec::with_capacity(CHUNK_FRAMES * channels),
            output: Vec::with_capacity(output_frames * channels),
            frames_in: 0,
            frames_out: 0,
            delay_left: 0,
        };
        engine.reset();
        engine
    }

    fn reset(&mut self) {
        self.input.clear();
        self.output.clear();
        self.frames_in = 0;
        self.frames_out = 0;
        self.delay_left = match &mut self.kind {
            Kind::Passthrough => 0,
            Kind::Resample(resampler) => {
                resampler.reset();
                resampler.output_delay()
            }
        };
    }

    /// Number of output frames the input given so far corresponds to.
    fn expected_frames(&self) -> u64 {
        match &self.kind {
            Kind::Passthrough => self.frames_in,
            Kind::Resample(resampler) => {
                (self.frames_in as f64 * resampler.resample_ratio()).ceil() as u64
            }
        }
    }

    fn drained(&self) -> bool {
        self.frames_out >= self.expected_frames()
    }

    /// Consumes `input` and returns the valid range of `output`.
    ///
    /// `input` may hold less than a chunk at the end of a segment. Calling this with an empty
    /// `input` flushes the samples remaining in the resampler.
    fn process(&mut self) -> Range<usize> {
        let channels = self.channels;
        let frames = self.input.len() / channels;
        self.frames_in += frames as u64;
        let expected = self.expected_frames();

        let Kind::Resample(resampler) = &mut self.kind else {
            std::mem::swap(&mut self.input, &mut self.output);
            self.input.clear();
            self.frames_out += frames as u64;
            return 0..self.output.len();
        };

        let needed = resampler.input_frames_next();
        let capacity = resampler.output_frames_next();
        self.output.resize(capacity * channels, 0.0);

        let input =
            InterleavedSlice::new(&self.input, channels, frames).expect("input holds whole frames");
        let mut output = InterleavedSlice::new_mut(&mut self.output, channels, capacity)
            .expect("output is resized to the required length");
        let indexing = Indexing {
            input_offset: 0,
            output_offset: 0,
            partial_len: (frames < needed).then_some(frames),
            active_channels_mask: None,
        };
        let (_, produced) = resampler
            .process_into_buffer(&input, &mut output, Some(&indexing))
            .expect("buffers have the required size");

        // Trim the filter delay at the head and the excess silence at the tail.
        let skip = self.delay_left.min(produced);
        self.delay_left -= skip;
        let keep = ((produced - skip) as u64).min(expected - self.frames_out) as usize;
        self.frames_out += keep as u64;
        self.input.clear();

        skip * channels..(skip + keep) * channels
    }
}

enum Stop {
    Full,
    SegmentChanged(Format),
    End,
}

/// Converts any source into the given sample rate and the output channels of `ChannelMapping`.
///
/// The matrix is applied before resampling when downmixing and after it otherwise.
#[derive(Debug)]
pub struct FormatAdapter<I>
where
    I: Source,
{
    reader: SpanReader<I>,
    engine: Engine,
    ch_map: ChannelMapping,
    target_channel_count: ChannelCount,
    target_sample_rate: SampleRate,
    /// Format of the segment being processed.
    format: Format,
    /// Set when `reader.frame` has not been processed yet.
    pending: Option<Format>,
    /// `Some` while flushing the engine. The inner `None` means the end of the input.
    draining: Option<Option<Format>>,
    cursor: usize,
    end: usize,
    current_channel: usize,
}

impl<I> FormatAdapter<I>
where
    I: Source,
{
    pub fn new(
        input: I,
        ch_map: ChannelMapping,
        target_channel_count: ChannelCount,
        target_sample_rate: SampleRate,
    ) -> Self {
        let format = (input.channels(), input.sample_rate());
        let channels = format.0.min(target_channel_count).get() as usize;

        Self {
            reader: SpanReader::new(input),
            engine: Engine::new(format.1, target_sample_rate, channels),
            ch_map,
            target_channel_count,
            target_sample_rate,
            format,
            pending: None,
            draining: None,
            cursor: 0,
            end: 0,
            current_channel: 0,
        }
    }

    fn downmixing(&self) -> bool {
        self.format.0 > self.target_channel_count
    }

    fn start_segment(&mut self, format: Format) {
        let channels = format.0.min(self.target_channel_count).get() as usize;
        if format.1 != self.engine.source_rate || channels != self.engine.channels {
            // Allocates on the audio thread. Happens only on a format change.
            self.engine = Engine::new(format.1, self.target_sample_rate, channels);
        } else {
            self.engine.reset();
        }
        self.format = format;
    }

    fn fill_chunk(&mut self) -> Stop {
        let downmixing = self.downmixing();
        let out_ch = self.target_channel_count.get() as usize;
        let chunk_len = CHUNK_FRAMES * self.engine.channels;

        while self.engine.input.len() < chunk_len {
            let Some(format) = self.pending.take().or_else(|| self.reader.read_frame()) else {
                return Stop::End;
            };
            if format != self.format {
                self.pending = Some(format);
                return Stop::SegmentChanged(format);
            }

            if downmixing {
                let (frame, ch_map) = (&self.reader.frame, &self.ch_map);
                self.engine
                    .input
                    .extend((0..out_ch).map(|out_n| ch_map.mix(frame, out_n, out_ch)));
            } else {
                self.engine.input.extend_from_slice(&self.reader.frame);
            }
        }
        Stop::Full
    }

    fn refill(&mut self) -> Option<()> {
        loop {
            match self.draining {
                Some(next) if self.engine.drained() => {
                    self.start_segment(next?);
                    self.draining = None;
                    continue;
                }
                Some(_) => {}
                None => match self.fill_chunk() {
                    Stop::Full => {}
                    Stop::SegmentChanged(format) => self.draining = Some(Some(format)),
                    Stop::End => self.draining = Some(None),
                },
            }

            let range = self.engine.process();
            if !range.is_empty() {
                (self.cursor, self.end) = (range.start, range.end);
                return Some(());
            }
        }
    }
}

impl<I> Iterator for FormatAdapter<I>
where
    I: Source,
{
    type Item = Sample;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor >= self.end {
            self.refill()?;
        }

        let channels = self.engine.channels;
        let out_ch = self.target_channel_count.get() as usize;
        let frame = &self.engine.output[self.cursor..self.cursor + channels];

        // A downmixed frame is already mapped.
        let sample =
            if self.downmixing() || (channels == out_ch && self.ch_map.is_identity(channels)) {
                frame[self.current_channel]
            } else {
                self.ch_map.mix(frame, self.current_channel, out_ch)
            };

        self.current_channel += 1;
        if self.current_channel >= out_ch {
            self.current_channel = 0;
            self.cursor += channels;
        }

        Some(sample)
    }
}

impl<I> Source for FormatAdapter<I>
where
    I: Source,
{
    #[inline]
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    #[inline]
    fn channels(&self) -> ChannelCount {
        self.target_channel_count
    }

    #[inline]
    fn sample_rate(&self) -> SampleRate {
        self.target_sample_rate
    }

    #[inline]
    fn total_duration(&self) -> Option<Duration> {
        self.reader.input.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.reader.input.try_seek(pos)?;
        self.reader.reset_after_seek();
        self.engine.reset();
        self.pending = None;
        self.draining = None;
        self.cursor = 0;
        self.end = 0;
        // `current_channel` is kept so that the consumer stays aligned to frames.
        Ok(())
    }
}
