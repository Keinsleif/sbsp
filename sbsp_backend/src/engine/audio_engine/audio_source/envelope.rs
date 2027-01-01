// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;

use crate::model::{cue::audio::EnvelopeSegment, units::Decibels};

pub struct Envelope {
    segments: Vec<EnvelopeSegment>,
    current_idx: usize,
    duration: Duration,
}

impl Envelope {
    pub fn new(mut segments: Vec<EnvelopeSegment>, duration: Duration) -> Self {
        segments.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
        Self {
            segments,
            current_idx: 0,
            duration,
        }
    }

    #[inline]
    pub fn update(&mut self, pos: Duration) -> Decibels {
        let pos = pos.div_duration_f64(self.duration);
        let n = self.segments.len();

        if n == 0 {
            return Decibels::IDENTITY;
        }

        if n == 1 {
            return self.segments[0].volume;
        }

        while self.current_idx < n - 1 && pos >= self.segments[self.current_idx + 1].start.as_f64()
        {
            self.current_idx += 1;
        }

        let seg = &self.segments[self.current_idx];

        if pos >= seg.start.as_f64() && pos <= seg.end.as_f64() {
            return seg.volume;
        }

        if self.current_idx == 0 && pos < seg.start.as_f64() {
            return seg.volume;
        }

        if self.current_idx < n - 1 {
            let next = &self.segments[self.current_idx + 1];

            if pos > seg.end.as_f64() {
                let gap_duration = next.start - seg.end;
                if gap_duration > 0.0 {
                    let t = (pos - seg.end.as_f64()) / gap_duration;
                    return seg.volume + (next.volume - seg.volume) * t as f32;
                }
                return next.volume;
            }
        }

        seg.volume
    }

    pub fn seek(&mut self, pos: Duration) {
        if self.segments.is_empty() {
            return;
        }
        let pos = pos.div_duration_f64(self.duration);

        self.current_idx = match self
            .segments
            .binary_search_by(|s| s.start.as_f64().partial_cmp(&pos).unwrap())
        {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        };
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::{
        engine::audio_engine::audio_source::envelope::Envelope,
        model::{
            cue::audio::EnvelopeSegment,
            units::{Decibels, DurationRange},
        },
    };

    #[test]
    fn update_normal() {
        let mut envelope = Envelope::new(
            vec![
                EnvelopeSegment {
                    start: DurationRange::START,
                    end: DurationRange::new(0.1).unwrap(),
                    volume: Decibels::IDENTITY,
                },
                EnvelopeSegment {
                    start: DurationRange::new(0.3).unwrap(),
                    end: DurationRange::new(0.5).unwrap(),
                    volume: Decibels::new(-10.0).unwrap(),
                },
                EnvelopeSegment {
                    start: DurationRange::new(0.8).unwrap(),
                    end: DurationRange::END,
                    volume: Decibels::IDENTITY,
                },
            ],
            Duration::from_secs(30),
        );

        // start point
        assert_eq!(envelope.update(Duration::ZERO), Decibels::IDENTITY);
        // on first segment
        assert_eq!(
            envelope.update(Duration::from_secs_f64(30.0 * 0.05)),
            Decibels::IDENTITY
        );
        // between first and second segment
        assert_eq!(
            envelope.update(Duration::from_secs_f64(30.0 * 0.2)),
            Decibels::new(-5.0).unwrap()
        );
        // end of second segment
        assert_eq!(
            envelope.update(Duration::from_secs_f64(30.0 * 0.5)),
            Decibels::new(-10.0).unwrap()
        );
        // end point
        assert_eq!(envelope.update(Duration::from_secs(30)), Decibels::IDENTITY);
    }

    #[test]
    fn seek() {
        let mut envelope = Envelope::new(
            vec![
                EnvelopeSegment {
                    start: DurationRange::START,
                    end: DurationRange::new(0.1).unwrap(),
                    volume: Decibels::IDENTITY,
                },
                EnvelopeSegment {
                    start: DurationRange::new(0.3).unwrap(),
                    end: DurationRange::new(0.5).unwrap(),
                    volume: Decibels::new(-10.0).unwrap(),
                },
                EnvelopeSegment {
                    start: DurationRange::new(0.8).unwrap(),
                    end: DurationRange::END,
                    volume: Decibels::IDENTITY,
                },
            ],
            Duration::from_secs(30),
        );

        // end of second segment
        assert_eq!(
            envelope.update(Duration::from_secs_f64(30.0 * 0.5)),
            Decibels::new(-10.0).unwrap()
        );

        // seek
        envelope.seek(Duration::from_secs_f64(30.0 * 0.05));

        // between first and second segment
        assert_eq!(
            envelope.update(Duration::from_secs_f64(30.0 * 0.2)),
            Decibels::new(-5.0).unwrap()
        );
    }
}
