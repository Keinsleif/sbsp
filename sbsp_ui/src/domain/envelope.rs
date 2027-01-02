// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The volume envelope of an audio cue, as the waveform editor edits it.
//!
//! An envelope is a list of segments, each holding one volume (dB) for a
//! stretch of the played part of the file. Positions are fractions of that
//! played part (0 is the cue's start time, 1 its end time), so moving the
//! start or end marker does not disturb the envelope. The first segment
//! starts at 0 and the last ends at 1; between segments there may be gaps,
//! over which the backend ramps.

use sbsp_backend::model::{
    cue::audio::EnvelopeSegment,
    units::{Decibels, DurationRange},
};

/// The least distance between two edges.
pub const MIN_GAP: f64 = 0.005;

/// The lowest volume the editor draws and sets.
pub const MIN_DB: Decibels = Decibels::MUTE;

/// Sorted by start, the first starting at 0 and the last ending at 1.
pub fn normalize(segments: &[EnvelopeSegment]) -> Vec<EnvelopeSegment> {
    let mut result = segments.to_vec();
    result.sort_by(|a, b| a.start.as_f64().total_cmp(&b.start.as_f64()));
    if let Some(first) = result.first_mut() {
        first.start = DurationRange::START;
    }
    if let Some(last) = result.last_mut() {
        last.end = DurationRange::END;
    }
    result
}

/// How far down a volume is drawn: 0 dB at the top, `MIN_DB` at the bottom,
/// evenly in between (in dB, so each step of the pointer is the same step of
/// loudness).
pub fn volume_to_y(volume: Decibels, height: f32) -> f32 {
    (volume.as_db_f32() / MIN_DB.as_db_f32() * height).clamp(0.0, height)
}

pub fn y_to_volume(y: f32, height: f32) -> Decibels {
    if height <= 0.0 {
        return Decibels::IDENTITY;
    }
    Decibels::new(y / height * MIN_DB.as_db_f32())
        .unwrap_or(Decibels::MUTE)
        .clamp(Decibels::MUTE, Decibels::IDENTITY)
}

pub fn set_volume(
    segments: &[EnvelopeSegment],
    index: usize,
    volume: Decibels,
) -> Vec<EnvelopeSegment> {
    let mut result = segments.to_vec();
    if let Some(segment) = result.get_mut(index) {
        segment.volume = volume.clamp(MIN_DB, Decibels::IDENTITY);
    }
    result
}

/// Moves the start of a segment (not the first one's: it stays at 0).
pub fn move_start(segments: &[EnvelopeSegment], index: usize, x: f64) -> Vec<EnvelopeSegment> {
    let mut result = segments.to_vec();
    if index == 0 {
        return result;
    }
    let Some(current) = result.get(index).copied() else {
        return result;
    };
    let min = result
        .get(index - 1)
        .map_or(0.0, |previous| previous.end.as_f64() + MIN_GAP);
    let max = current.end.as_f64() - MIN_GAP;
    if min <= max
        && let Some(dr) = DurationRange::new(x.clamp(min, max))
    {
        result[index].start = dr;
    }
    result
}

/// Moves the end of a segment (not the last one's: it stays at 1).
pub fn move_end(segments: &[EnvelopeSegment], index: usize, x: f64) -> Vec<EnvelopeSegment> {
    let mut result = segments.to_vec();
    if index + 1 >= result.len() {
        return result;
    }
    let current = result[index];
    let min = current.start.as_f64() + MIN_GAP;
    let max = result[index + 1].start.as_f64() - MIN_GAP;
    if min <= max
        && let Some(dr) = DurationRange::new(x.clamp(min, max))
    {
        result[index].end = dr;
    }
    result
}

/// A double click at `x`: the first segment of an empty envelope, a split
/// of the segment under the pointer, or a new segment in a gap. `None` when
/// there is no room.
pub fn add_or_split(segments: &[EnvelopeSegment], x: f64) -> Option<Vec<EnvelopeSegment>> {
    if segments.is_empty() {
        return Some(vec![EnvelopeSegment {
            start: DurationRange::START,
            end: DurationRange::END,
            volume: Decibels::IDENTITY,
        }]);
    }

    let mut result = segments.to_vec();

    if let Some(index) = result
        .iter()
        .position(|s| x >= s.start.as_f64() && x <= s.end.as_f64())
    {
        let target = result[index];
        if target.end - target.start > MIN_GAP * 3.0 {
            let at_f = x.clamp(
                target.start.as_f64() + MIN_GAP,
                target.end.as_f64() - MIN_GAP,
            );
            let half = MIN_GAP / 2.0;
            if let (Some(left_end), Some(right_start)) = (
                DurationRange::new(at_f - half),
                DurationRange::new(at_f + half),
            ) {
                result[index].end = left_end;
                result.insert(
                    index + 1,
                    EnvelopeSegment {
                        start: right_start,
                        end: target.end,
                        volume: target.volume,
                    },
                );
                return Some(result);
            }
        }
    }

    for i in 0..result.len() - 1 {
        let gap_start = result[i].end.as_f64();
        let gap_end = result[i + 1].start.as_f64();
        if x > gap_start && x < gap_end && gap_end - gap_start > MIN_GAP * 3.0 {
            let start = (gap_start + MIN_GAP).max(x - 0.04);
            let end = (gap_end - MIN_GAP).min(x + 0.04);
            if let Some(start) = DurationRange::new(start)
                && let Some(end) = DurationRange::new(end)
            {
                result.insert(
                    i + 1,
                    EnvelopeSegment {
                        start,
                        end,
                        volume: Decibels::IDENTITY,
                    },
                );
                return Some(result);
            }
        }
    }
    None
}

/// What the "+" button does: starts an envelope, or splits the longest
/// segment in the middle, so it has room to act as long as there is any.
pub fn add_in_longest(segments: &[EnvelopeSegment]) -> Option<Vec<EnvelopeSegment>> {
    let Some(longest) = segments
        .iter()
        .max_by(|a, b| (a.end - a.start).total_cmp(&(b.end - b.start)))
    else {
        return add_or_split(segments, 0.5);
    };
    add_or_split(
        segments,
        (longest.start.as_f64() + longest.end.as_f64()) / 2.0,
    )
}

/// Whether two envelopes are the same, allowing for the volume having been
/// through the backend's `f32`.
pub fn same(a: &[EnvelopeSegment], b: &[EnvelopeSegment]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            (a.start - b.start).abs() < 1e-9
                && (a.end - b.end).abs() < 1e-9
                && (a.volume - b.volume).as_db_f32().abs() < 1e-3
        })
}

/// Removes a segment; the neighbour of an end segment grows to the edge.
pub fn remove(segments: &[EnvelopeSegment], index: usize) -> Vec<EnvelopeSegment> {
    let mut result = segments.to_vec();
    if index >= result.len() {
        return result;
    }
    result.remove(index);
    if index == 0 {
        if let Some(first) = result.first_mut() {
            first.start = DurationRange::START;
        }
    } else if index == result.len()
        && let Some(last) = result.last_mut()
    {
        last.end = DurationRange::END;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, end: f64, volume: Decibels) -> EnvelopeSegment {
        EnvelopeSegment {
            start: DurationRange::new(start).unwrap(),
            end: DurationRange::new(end).unwrap(),
            volume,
        }
    }

    const fn dr(r: f64) -> DurationRange {
        DurationRange::new(r).unwrap()
    }

    #[test]
    fn normalizing_sorts_and_pins_the_ends() {
        let raw = [
            EnvelopeSegment {
                start: dr(0.6),
                end: dr(0.9),
                volume: Decibels::new(-6.0).unwrap(),
            },
            EnvelopeSegment {
                start: dr(0.1),
                end: dr(0.4),
                volume: Decibels::IDENTITY,
            },
        ];
        let result = normalize(&raw);
        assert_eq!(
            result,
            vec![
                seg(0.0, 0.4, Decibels::IDENTITY),
                seg(0.6, 1.0, Decibels::new(-6.0).unwrap())
            ]
        );
        assert!(normalize(&[]).is_empty());
    }

    #[test]
    fn volume_and_y_map_back_and_forth() {
        assert_eq!(volume_to_y(Decibels::IDENTITY, 100.0), 0.0);
        assert!(
            (volume_to_y(Decibels::new(-200.0).unwrap(), 100.0) - 100.0).abs() < 1e-6,
            "very quiet is the bottom"
        );
        for volume in [-3.0, -12.0, -30.0] {
            let volume_db = Decibels::new(volume).unwrap();
            let y = volume_to_y(volume_db, 120.0);
            assert!(
                (y_to_volume(y, 120.0) - volume_db).as_db_f32().abs() < 1e-9,
                "{volume}"
            );
        }
        // The bottom edge is silence; above the top clamps to 0 dB.
        assert_eq!(y_to_volume(120.0, 120.0), Decibels::MUTE);
        assert_eq!(y_to_volume(-10.0, 120.0), Decibels::IDENTITY);
        assert_eq!(
            volume_to_y(Decibels::new(6.0).unwrap(), 100.0),
            0.0,
            "above 0 dB is the top"
        );
    }

    #[test]
    fn a_volume_stays_between_silence_and_0_db() {
        let segments = [seg(0.0, 1.0, Decibels::new(-3.0).unwrap())];
        assert_eq!(
            set_volume(&segments, 0, Decibels::new(-100.0).unwrap())[0].volume,
            MIN_DB
        );
        assert_eq!(
            set_volume(&segments, 0, Decibels::new(5.0).unwrap())[0].volume,
            Decibels::IDENTITY
        );
        assert_eq!(
            set_volume(&segments, 3, Decibels::new(-6.0).unwrap()),
            segments.to_vec()
        );
    }

    #[test]
    fn edges_stay_between_their_neighbours() {
        let segments = [
            seg(0.0, 0.3, Decibels::IDENTITY),
            seg(0.5, 0.8, Decibels::IDENTITY),
            seg(0.9, 1.0, Decibels::IDENTITY),
        ];

        let moved = move_start(&segments, 1, 0.1);
        assert!((moved[1].start.as_f64() - (0.3 + MIN_GAP)).abs() < 1e-12);
        let moved = move_start(&segments, 1, 0.799);
        assert!((moved[1].start.as_f64() - (0.8 - MIN_GAP)).abs() < 1e-12);
        assert_eq!(
            move_start(&segments, 0, 0.2),
            segments.to_vec(),
            "the first start is pinned"
        );

        let moved = move_end(&segments, 1, 0.95);
        assert!((moved[1].end.as_f64() - (0.9 - MIN_GAP)).abs() < 1e-12);
        let moved = move_end(&segments, 1, 0.5);
        assert!((moved[1].end.as_f64() - (0.5 + MIN_GAP)).abs() < 1e-12);
        assert_eq!(
            move_end(&segments, 2, 0.95),
            segments.to_vec(),
            "the last end is pinned"
        );
    }

    #[test]
    fn a_double_click_adds_splits_or_fills_a_gap() {
        // First segment.
        assert_eq!(
            add_or_split(&[], 0.3),
            Some(vec![seg(0.0, 1.0, Decibels::IDENTITY)])
        );

        // Split: both halves keep the volume, with a small gap between.
        let split = add_or_split(&[seg(0.0, 1.0, Decibels::new(-6.0).unwrap())], 0.5).unwrap();
        assert_eq!(split.len(), 2);
        assert!((split[0].end.as_f64() - (0.5 - MIN_GAP / 2.0)).abs() < 1e-12);
        assert!((split[1].start.as_f64() - (0.5 + MIN_GAP / 2.0)).abs() < 1e-12);
        assert_eq!(
            (split[0].volume, split[1].volume),
            (Decibels::new(-6.0).unwrap(), Decibels::new(-6.0).unwrap())
        );
        assert_eq!(split[1].end, dr(1.0));

        // A gap gets a new segment around the click.
        let gap = add_or_split(
            &[
                seg(0.0, 0.2, Decibels::IDENTITY),
                seg(0.8, 1.0, Decibels::IDENTITY),
            ],
            0.5,
        )
        .unwrap();
        assert_eq!(gap.len(), 3);
        assert!(
            (gap[1].start.as_f64() - 0.46).abs() < 1e-12
                && (gap[1].end.as_f64() - 0.54).abs() < 1e-12
        );

        // No room: a tiny segment cannot be split, a tiny gap cannot be filled.
        assert_eq!(
            add_or_split(
                &[
                    seg(0.0, 0.01, Decibels::IDENTITY),
                    seg(0.9, 1.0, Decibels::IDENTITY)
                ],
                0.005
            ),
            None
        );
        assert_eq!(
            add_or_split(
                &[
                    seg(0.0, 0.5, Decibels::IDENTITY),
                    seg(0.51, 1.0, Decibels::IDENTITY)
                ],
                0.505
            ),
            None
        );
    }

    #[test]
    fn removing_an_end_segment_stretches_its_neighbour() {
        let segments = [
            seg(0.0, 0.3, Decibels::IDENTITY),
            seg(0.5, 0.8, Decibels::IDENTITY),
            seg(0.9, 1.0, Decibels::IDENTITY),
        ];

        let first_gone = remove(&segments, 0);
        assert_eq!(first_gone[0].start, dr(0.0));
        let last_gone = remove(&segments, 2);
        assert_eq!(last_gone[1].end, dr(1.0));
        let middle_gone = remove(&segments, 1);
        assert_eq!(middle_gone, vec![segments[0], segments[2]]);
        assert_eq!(remove(&segments, 5), segments.to_vec());
        assert!(remove(&[seg(0.0, 1.0, Decibels::IDENTITY)], 0).is_empty());
    }

    #[test]
    fn plus_splits_the_longest_segment_again_and_again() {
        let mut segments = Vec::new();
        for expected in 1..=6 {
            segments = add_in_longest(&segments).expect("there is room");
            assert_eq!(segments.len(), expected);
        }
        // Still in order, inside 0..1.
        assert!(segments.windows(2).all(|pair| pair[0].end < pair[1].start));
        assert_eq!((segments[0].start, segments[5].end), (dr(0.0), dr(1.0)));

        let uneven = [
            seg(0.0, 0.1, Decibels::IDENTITY),
            seg(0.2, 1.0, Decibels::new(-3.0).unwrap()),
        ];
        let result = add_in_longest(&uneven).unwrap();
        assert_eq!(result.len(), 3);
        assert!((result[1].end.as_f64() - 0.6).abs() < 0.01);
    }
}
