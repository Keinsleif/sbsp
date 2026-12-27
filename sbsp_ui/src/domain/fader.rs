// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The UI's fader position is not linear in dB: it stretches the range
//! below -10 dB so quiet levels are easier to set precisely with a slider,
//! using two piecewise-linear segments. Values stay as plain `f64`; which
//! "unit" a value is in is tracked by which function produced it. A newtype
//! wrapper (`FaderPosition(f64)` / `Decibels(f64)`) may be worth adding once
//! there's a concrete mis-mix bug to point to, rather than speculating on a
//! design with no usage yet to validate it against.
//!
//! The two functions are exact inverses of each other (checked by hand,
//! not just by the tests below): both breakpoints -- fader -10 / dB -10,
//! and fader -25 / dB -40 -- line up, and each segment's formula inverts
//! cleanly into the other direction's formula for that segment.

use sbsp_backend::model::cue::audio::Decibels;

/// Fader position -> dB.
pub fn fader_to_decibels(fader: f32) -> Option<Decibels> {
    let db_f32 = if fader > -10.0 {
        fader
    } else if fader > -25.0 {
        2.0f32 * (fader + 10.0f32) - 10.0f32
    } else {
        4.0f32 * (fader + 25.0f32) - 40.0f32
    };
    Decibels::new(db_f32)
}

/// dB -> fader position.
pub fn decibels_to_fader(decibels: Decibels) -> f32 {
    let db_val = decibels.as_db_f32();
    if db_val > -10.0 {
        db_val
    } else if db_val > -40.0 {
        (db_val + 10.0) / 2.0 - 10.0
    } else {
        (db_val + 40.0) / 4.0 - 25.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_above_minus_ten() {
        assert_eq!(fader_to_decibels(0.0), Some(Decibels::new(0.0).unwrap()));
        assert_eq!(fader_to_decibels(-5.0), Some(Decibels::new(-5.0).unwrap()));
        assert_eq!(decibels_to_fader(Decibels::new(-5.0).unwrap()), -5.0);
    }

    #[test]
    fn breakpoints_are_continuous() {
        // fader -25 is the breakpoint between faderToDecibels' two lower
        // segments: 2*(-25+10)-10 = -40.
        assert_eq!(
            fader_to_decibels(-25.0),
            Some(Decibels::new(-40.0).unwrap())
        );
        // -40 dB is decibelsToFader's matching breakpoint, recovering -25.
        assert_eq!(decibels_to_fader(Decibels::new(-40.0).unwrap()), -25.0);
    }

    #[test]
    fn round_trips_exactly() {
        for fader in [0.0, -5.0, -10.0, -15.0, -25.0, -30.0, -60.0, -100.0] {
            let db = fader_to_decibels(fader);
            let db_display = db
                .map(|d| d.as_db_f32().to_string())
                .unwrap_or("".to_string());
            assert_eq!(
                decibels_to_fader(db.unwrap()),
                fader,
                "fader {fader} -> dB {db_display}"
            );
        }
    }

    #[test]
    fn deep_attenuation() {
        assert_eq!(
            fader_to_decibels(-60.0),
            Some(Decibels::new(4.0 * (-60.0 + 25.0) - 40.0).unwrap())
        );
        assert_eq!(
            decibels_to_fader(Decibels::new(-100.0).unwrap()),
            (-100.0 + 40.0) / 4.0 - 25.0
        );
    }
}
