// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::{ops::Add, time::Duration};

/// A point in time on a client's own monotonic clock, counted from an
/// origin the client picks (the origin does not matter: only the time
/// between two points does).
///
/// The playback state is interpolated from it, so it must behave the same
/// on every target; reading a clock is left to the client (`Instant` is
/// std's on the desktop and a browser-backed one on wasm, where std's
/// panics), which turns its reading into a `Timestamp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Timestamp(Duration);

impl Timestamp {
    /// The origin.
    pub const ZERO: Timestamp = Timestamp(Duration::ZERO);

    /// The point `since_origin` after the origin.
    pub const fn from_duration(since_origin: Duration) -> Self {
        Self(since_origin)
    }

    /// The time from `earlier` to `self`; zero if `earlier` is the later.
    pub fn saturating_duration_since(self, earlier: Timestamp) -> Duration {
        self.0.saturating_sub(earlier.0)
    }
}

impl Add<Duration> for Timestamp {
    type Output = Timestamp;

    fn add(self, rhs: Duration) -> Timestamp {
        Timestamp(self.0 + rhs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_between_two_points_is_what_was_added() {
        let t0 = Timestamp::ZERO;
        let t1 = t0 + Duration::from_millis(1500);
        assert_eq!(
            t1.saturating_duration_since(t0),
            Duration::from_millis(1500)
        );
    }

    #[test]
    fn the_time_to_a_later_point_is_zero() {
        let t0 = Timestamp::ZERO;
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(t0.saturating_duration_since(t1), Duration::ZERO);
    }

    #[test]
    fn points_are_ordered_by_time() {
        let t0 = Timestamp::from_duration(Duration::from_secs(2));
        assert!(t0 < t0 + Duration::from_nanos(1));
    }
}
