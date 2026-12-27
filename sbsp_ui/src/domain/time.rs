// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! Utilities related to conversion of time-display text

use std::time::Duration;

const NANOS_PER_CENTISECOND: u128 = 10_000_000;

/// Formats seconds as `MM:SS.CC` (or `HH:MM:SS.CC` once an hour is
/// reached), for display next to a cue (time fields, the transport bar).
///
/// `None` renders as `--:--.--`.
pub fn format_seconds(duration: Option<Duration>) -> String {
    let Some(duration) = duration else {
        return "--:--.--".to_string();
    };

    let (hour, minute, second, centisecond) = split(duration);

    if hour > 0 {
        format!("{hour:02}:{minute:02}:{second:02}.{centisecond:02}")
    } else {
        format!("{minute:02}:{second:02}.{centisecond:02}")
    }
}

/// Formats seconds in a human-readable, variable-precision form, used for
/// things like the default `{duration}` wait-cue name (`buildCueName`'s
/// `secondsToHMR` helper): `1h 02m 03s`, `2m 03.5s`, `3s`, `3.5s`.
pub fn format_human(duration: Duration) -> String {
    let (hour, minute, second, centisecond) = split(duration);

    if hour > 0 {
        format!("{hour:02}h {minute:02}m {second:02}s")
    } else if minute > 0 {
        format!(
            "{minute:02}m {}s",
            trim_trailing_zero(second, centisecond, true)
        )
    } else if centisecond == 0 {
        format!("{second}s")
    } else {
        format!("{}s", trim_trailing_zero(second, centisecond, false))
    }
}

/// Parses a `[[HH:]MM:]SS[.cc]` string. A negative input parses as zero.
///
/// Stops at the first token that is not a non-negative number fitting a
/// `Duration`, and returns the sum of the tokens before it.
pub fn parse_seconds(source: &str) -> Duration {
    let source = source.trim();
    if source.starts_with('-') {
        return Duration::ZERO;
    }

    let tokens: Vec<&str> = source.split(':').collect();
    let mut result = Duration::ZERO;

    for (i, token) in tokens.iter().enumerate() {
        let place = (tokens.len() - i - 1) as i32;
        let Some(part) = token
            .parse::<f64>()
            .ok()
            .and_then(|value| Duration::try_from_secs_f64(value * 60f64.powi(place)).ok())
        else {
            break;
        };
        result = result.saturating_add(part);
    }

    result
}

/// Splits seconds into (hour, minute, second, centisecond)
fn split(duration: Duration) -> (u64, u64, u64, u64) {
    // Truncates toward zero at centisecond resolution.
    let total_cs = duration.as_nanos() / NANOS_PER_CENTISECOND;
    let total_cs = u64::try_from(total_cs).unwrap_or(u64::MAX);

    let hour = total_cs / 360_000;
    let minute = (total_cs / 6_000) % 60;
    let second = (total_cs / 100) % 60;
    let centisecond = total_cs % 100;
    (hour, minute, second, centisecond)
}

/// `(3, 50)` -> `"3.5"` (or `"03.5"` with `pad_second`), one-trailing-zero
/// trim (it only ever strips a single zero, not every trailing zero
/// e.g. a hypothetical `.50` stays `.5`, not `.05` -> `""`; centiseconds
/// are always exactly two digits coming in, so this never needs to strip
/// more than one).
fn trim_trailing_zero(second: u64, centisecond: u64, pad_second: bool) -> String {
    let ms = format!("{centisecond:02}");
    let ms = ms.strip_suffix('0').unwrap_or(&ms);
    if pad_second {
        format!("{second:02}.{ms}")
    } else {
        format!("{second}.{ms}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(t: u64) -> Duration {
        Duration::from_millis(t)
    }

    #[test]
    fn format_seconds_handles_missing_value() {
        assert_eq!(format_seconds(None), "--:--.--");
    }

    #[test]
    fn format_seconds_without_hour() {
        assert_eq!(format_seconds(Some(ms(0))), "00:00.00");
        assert_eq!(format_seconds(Some(ms(65_500))), "01:05.50");
    }

    #[test]
    fn format_seconds_with_hour() {
        assert_eq!(format_seconds(Some(ms(3_661_250))), "01:01:01.25");
    }

    #[test]
    fn format_seconds_truncates_not_rounds() {
        assert_eq!(format_seconds(Some(ms(59_996))), "00:59.99");
    }

    #[test]
    fn format_human_variants() {
        assert_eq!(format_human(ms(3_723_000)), "01h 02m 03s");
        assert_eq!(format_human(ms(123_500)), "02m 03.5s");
        assert_eq!(format_human(ms(3000)), "3s");
        assert_eq!(format_human(ms(3500)), "3.5s");
    }

    #[test]
    fn parse_seconds_roundtrips_plain_numbers() {
        assert_eq!(parse_seconds("12.5"), ms(12_500));
    }

    #[test]
    fn parse_seconds_handles_colons() {
        assert_eq!(parse_seconds("1:30"), ms(90_000));
        assert_eq!(parse_seconds("1:01:01.25"), ms(3_661_250));
    }

    #[test]
    fn parse_seconds_stops_at_first_bad_token() {
        // Matches the original: a malformed token breaks the loop and
        // whatever accumulated so far is returned, rather than erroring.
        assert_eq!(parse_seconds("1:xx"), ms(60_000));
    }

    #[test]
    fn parse_seconds_empty_is_zero() {
        assert_eq!(parse_seconds(""), ms(0));
    }
}
