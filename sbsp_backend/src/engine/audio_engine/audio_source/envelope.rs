// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;

use crate::model::{cue::audio::EnvelopeSegment, units::Decibels};
use rodio::SampleRate;

pub struct Envelope {
    level: Decibels,
    segments: Box<[EnvelopeSegment]>,
    current_idx: usize,
    inv_total_frames: f64,
}

type LevelChanged = bool;

impl Envelope {
    pub fn new(
        mut segments: Vec<EnvelopeSegment>,
        duration: Duration,
        sample_rate: SampleRate,
    ) -> Self {
        segments.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
        let total_frames = duration.as_secs_f64() * sample_rate.get() as f64;
        let level = if segments.is_empty() {
            Decibels::IDENTITY
        } else {
            segments[0].volume
        };

        Self {
            segments: segments.into_boxed_slice(),
            current_idx: 0,
            inv_total_frames: if total_frames > 0.0 {
                1.0 / total_frames
            } else {
                0.0
            },
            level,
        }
    }

    #[inline]
    pub fn level(&self) -> Decibels {
        self.level
    }

    #[inline]
    pub fn update(&mut self, frame: u64) -> LevelChanged {
        let n = self.segments.len();
        if n < 2 || self.inv_total_frames == 0.0 {
            return false;
        }

        let pos = frame as f64 * self.inv_total_frames;
        while self.current_idx < n - 1 && pos >= self.segments[self.current_idx + 1].start.as_f64()
        {
            self.current_idx += 1;
        }

        let level = self.eval_at(pos);
        let changed = level != self.level;
        self.level = level;
        changed
    }

    pub fn seek(&mut self, frame: u64) {
        if self.segments.is_empty() || self.inv_total_frames == 0.0 {
            self.current_idx = 0;
            self.level = Decibels::IDENTITY;
            return;
        }

        let pos = frame as f64 * self.inv_total_frames;
        self.current_idx = match self
            .segments
            .binary_search_by(|s| s.start.as_f64().partial_cmp(&pos).unwrap())
        {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        };

        self.level = self.eval_at(pos);
    }

    #[inline]
    fn eval_at(&self, pos: f64) -> Decibels {
        let n = self.segments.len();
        let seg = &self.segments[self.current_idx];

        if self.current_idx < n - 1 && pos > seg.end.as_f64() {
            let next = &self.segments[self.current_idx + 1];
            let gap_duration = next.start - seg.end;
            if gap_duration > 0.0 {
                let t = (pos - seg.end.as_f64()) / gap_duration;
                seg.volume + (next.volume - seg.volume) * t as f32
            } else {
                next.volume
            }
        } else {
            seg.volume
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rodio::{SampleRate, nz};

    use crate::{
        engine::audio_engine::audio_source::envelope::Envelope,
        model::{
            cue::audio::EnvelopeSegment,
            units::{Decibels, DurationRange},
        },
    };

    const SAMPLE_RATE: SampleRate = nz!(1000);
    const DURATION_SECS: u64 = 30;
    const TOTAL_FRAMES: u64 = SAMPLE_RATE.get() as u64 * DURATION_SECS;

    const fn dr(r: f64) -> DurationRange {
        DurationRange::new(r).unwrap()
    }

    fn make_envelope() -> Envelope {
        Envelope::new(
            vec![
                EnvelopeSegment {
                    start: dr(0.0),
                    end: dr(0.1),
                    volume: Decibels::IDENTITY,
                },
                EnvelopeSegment {
                    start: dr(0.3),
                    end: dr(0.5),
                    volume: Decibels::new(-10.0).unwrap(),
                },
                EnvelopeSegment {
                    start: dr(0.8),
                    end: dr(1.0),
                    volume: Decibels::IDENTITY,
                },
            ],
            Duration::from_secs(DURATION_SECS),
            SAMPLE_RATE,
        )
    }

    fn frame_at(ratio: f64) -> u64 {
        (TOTAL_FRAMES as f64 * ratio) as u64
    }

    #[test]
    fn update_normal() {
        let mut envelope = make_envelope();

        // initial 0.0
        assert!(!envelope.update(0));
        assert_eq!(envelope.level(), Decibels::IDENTITY);

        // 1st seg (0.05): no change
        assert!(!envelope.update(frame_at(0.05)));
        assert_eq!(envelope.level(), Decibels::IDENTITY);

        // between 1st and 2nd seg (0.2): -5.0 dB
        assert!(envelope.update(frame_at(0.2)));
        assert_eq!(envelope.level(), Decibels::new(-5.0).unwrap());

        // 2nd seg (0.5): -10.0 dB
        assert!(envelope.update(frame_at(0.5)));
        assert_eq!(envelope.level(), Decibels::new(-10.0).unwrap());

        // if same seg, no change
        assert!(!envelope.update(frame_at(0.5)));
        assert_eq!(envelope.level(), Decibels::new(-10.0).unwrap());

        // terminal (1.0): IDENTITY
        assert!(envelope.update(TOTAL_FRAMES));
        assert_eq!(envelope.level(), Decibels::IDENTITY);
    }

    #[test]
    fn seek_updates_level_immediately() {
        let mut envelope = make_envelope();

        // end of 2nd seg (-10.0 dB)
        envelope.update(frame_at(0.5));
        assert_eq!(envelope.level(), Decibels::new(-10.0).unwrap());

        // seek inside of 1st seg (0.05) → level changed immediately
        envelope.seek(frame_at(0.05));
        assert_eq!(envelope.level(), Decibels::IDENTITY);

        assert!(envelope.update(frame_at(0.2)));
        assert_eq!(envelope.level(), Decibels::new(-5.0).unwrap());

        envelope.seek(frame_at(0.2));
        assert_eq!(envelope.level(), Decibels::new(-5.0).unwrap());
    }

    #[test]
    fn edge_cases() {
        // empty segment
        let mut empty = Envelope::new(vec![], Duration::from_secs(10), SAMPLE_RATE);
        assert!(!empty.update(500));
        assert_eq!(empty.level(), Decibels::IDENTITY);
        empty.seek(1000);
        assert_eq!(empty.level(), Decibels::IDENTITY);

        // if duration is zero
        let mut zero_dur = Envelope::new(
            vec![EnvelopeSegment {
                start: DurationRange::START,
                end: DurationRange::END,
                volume: Decibels::new(-6.0).unwrap(),
            }],
            Duration::ZERO,
            SAMPLE_RATE,
        );
        assert!(!zero_dur.update(0));
        zero_dur.seek(100);
        assert_eq!(zero_dur.level(), Decibels::IDENTITY);

        // only one segment
        let mut single = Envelope::new(
            vec![EnvelopeSegment {
                start: dr(0.2),
                end: dr(0.8),
                volume: Decibels::new(-3.0).unwrap(),
            }],
            Duration::from_secs(10),
            SAMPLE_RATE,
        );
        assert!(!single.update(5000));
        assert_eq!(single.level(), Decibels::new(-3.0).unwrap());
        single.seek(0);
        assert_eq!(single.level(), Decibels::new(-3.0).unwrap());
    }
}
