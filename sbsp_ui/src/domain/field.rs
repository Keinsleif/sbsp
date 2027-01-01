// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! What committing a text field means.
//!
//! A field edits a string; when the edit is finished (Enter, focus lost)
//! the string is turned back into a value here. Every function is pure:
//! it gets the text and the current value and says what should happen, so
//! the widgets stay dumb and the rules are testable without a window.

use std::{
    fmt::Display,
    ops::{Add, Sub},
    str::FromStr,
    time::Duration,
};

use sbsp_backend::model::units::{Decibels, EasingPower, Pan};

use super::time::{format_seconds, parse_seconds};

// ---------------------------------------------------------------------
// Numbers
/// A value a number field edits.
pub trait NumberValue: Copy + PartialEq {
    type Inner: Display
        + FromStr
        + PartialOrd
        + Copy
        + Add<Output = Self::Inner>
        + Sub<Output = Self::Inner>
        + Default;

    fn to_inner(self) -> Self::Inner;
    /// `None` if the type cannot hold `value`.
    fn from_inner(value: Self::Inner) -> Option<Self>;
}

impl NumberValue for f64 {
    type Inner = f64;

    fn to_inner(self) -> Self::Inner {
        self
    }

    fn from_inner(value: Self::Inner) -> Option<Self> {
        value.is_finite().then_some(value)
    }
}

impl NumberValue for f32 {
    type Inner = f32;
    fn to_inner(self) -> Self::Inner {
        self
    }

    fn from_inner(value: Self::Inner) -> Option<Self> {
        value.is_finite().then_some(value)
    }
}

impl NumberValue for Decibels {
    type Inner = f32;

    fn to_inner(self) -> Self::Inner {
        self.as_db_f32()
    }

    fn from_inner(value: Self::Inner) -> Option<Self> {
        Decibels::new(value)
    }
}

impl NumberValue for Pan {
    type Inner = f32;

    fn to_inner(self) -> Self::Inner {
        self.as_f32()
    }

    fn from_inner(value: Self::Inner) -> Option<Self> {
        Pan::new(value)
    }
}

impl NumberValue for EasingPower {
    type Inner = f32;
    fn to_inner(self) -> Self::Inner {
        self.as_f32()
    }

    fn from_inner(value: Self::Inner) -> Option<Self> {
        EasingPower::new(value)
    }
}

impl NumberValue for Duration {
    type Inner = f64;
    fn to_inner(self) -> Self::Inner {
        self.as_secs_f64()
    }

    fn from_inner(value: Self::Inner) -> Option<Self> {
        Duration::try_from_secs_f64(value).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberSpec<T> {
    pub min: Option<T>,
    pub max: Option<T>,
    pub step: T,
    pub precision: usize,
}

impl<T: From<f32>> Default for NumberSpec<T> {
    fn default() -> Self {
        Self {
            min: None,
            max: None,
            step: T::from(1.0),
            precision: 0,
        }
    }
}

pub fn format_number<T: Display>(value: Option<T>, precision: usize) -> String {
    value.map_or_else(String::new, |value| format!("{value:.precision$}"))
}

/// JavaScript's `parseFloat`: the longest numeric prefix, so "12abc" is 12
/// and "abc" is not a number. (Rust's `parse` would reject the former.)
pub fn parse_float_prefix<T: FromStr>(source: &str) -> Option<T> {
    let source = source.trim_start();
    let bytes = source.as_bytes();
    let mut end = 0;

    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end += 1;
    }
    let digits_from = end;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    let mut digits = end - digits_from;
    if bytes.get(end) == Some(&b'.') {
        let fraction_from = end + 1;
        let mut fraction_end = fraction_from;
        while bytes.get(fraction_end).is_some_and(u8::is_ascii_digit) {
            fraction_end += 1;
        }
        // "1." is 1, and ".5" is 0.5, but "." alone is nothing.
        if digits > 0 || fraction_end > fraction_from {
            end = fraction_end;
            digits += fraction_end - fraction_from;
        }
    }
    if digits == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exp_end = end + 1;
        if matches!(bytes.get(exp_end), Some(b'+' | b'-')) {
            exp_end += 1;
        }
        let exp_digits_from = exp_end;
        while bytes.get(exp_end).is_some_and(u8::is_ascii_digit) {
            exp_end += 1;
        }
        if exp_end > exp_digits_from {
            end = exp_end;
        }
    }

    source[..end].parse().ok()
}

/// `Number(x.toFixed(precision))`: round to the field's precision.
fn round_to<T: Display + FromStr>(value: T, precision: usize) -> T {
    format!("{value:.precision$}").parse().unwrap_or(value)
}

pub fn commit_number<T: NumberValue>(
    text: &str,
    current: Option<T>,
    spec: &NumberSpec<T::Inner>,
) -> Option<T> {
    let text = text.trim();
    if text == format_number(current.map(NumberValue::to_inner), spec.precision) {
        return None;
    }
    if text.is_empty() {
        return None;
    }
    let parsed = parse_float_prefix(text)?;

    let value = T::from_inner(round_to(
        match (spec.min, spec.max) {
            (_, Some(max)) if parsed > max => max,
            (Some(min), _) if parsed < min => min,
            _ => parsed,
        },
        spec.precision,
    ));
    // Typed something that lands on the current value (e.g. "5" for
    // "5.00"); only the display needs refreshing.
    if value == current { None } else { value }
}

/// The +/- buttons. Starts from the lower bound (up) or upper bound
/// (down) when there is no value yet, as the original does.
pub fn step_number<T: NumberValue>(
    current: Option<T>,
    spec: &NumberSpec<T::Inner>,
    direction: i8,
) -> Option<T> {
    if direction >= 0 {
        let base = current.map(T::to_inner).or(spec.min).unwrap_or_default();
        let next = base + spec.step;
        let clamped = spec
            .max
            .map_or(next, |max| if next > max { max } else { next });
        T::from_inner(clamped)
    } else {
        let base = current.map(T::to_inner).or(spec.max).unwrap_or_default();
        let next = base - spec.step;
        let clamped = spec
            .min
            .map_or(next, |min| if next < min { min } else { next });
        T::from_inner(clamped)
    }
}

// ---------------------------------------------------------------------
// Times

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeSpec {
    /// The field shows `value * multiply` (e.g. a duration stored in
    /// seconds but edited in some other unit).
    pub multiply: f64,
    pub min: Option<Duration>,
    pub max: Option<Duration>,
    /// What an emptied field becomes.
    pub default: Duration,
}

impl Default for TimeSpec {
    fn default() -> Self {
        Self {
            multiply: 1.0,
            min: None,
            max: None,
            default: Duration::ZERO,
        }
    }
}

pub fn format_time(mut value: Option<Duration>, spec: &TimeSpec) -> String {
    if spec.multiply != 1.0 {
        value = value.and_then(|value| {
            Duration::try_from_secs_f64(value.as_secs_f64() * spec.multiply).ok()
        });
    }
    format_seconds(value)
}

pub fn commit_time(text: &str, current: Option<Duration>, spec: &TimeSpec) -> Option<Duration> {
    let text = text.trim();
    if text == format_time(current, spec) {
        return None;
    }

    let mut value = if text.is_empty() {
        spec.default
    } else {
        parse_seconds(text)
    };
    if spec.multiply != 1.0 {
        if let Ok(time) = Duration::try_from_secs_f64(value.as_secs_f64() / spec.multiply) {
            value = time;
        } else {
            return None;
        }
    }
    let value = match (spec.min, spec.max) {
        (_, Some(max)) if value > max => max,
        (Some(min), _) if value < min => min,
        _ => value,
    };

    if Some(value) == current {
        None
    } else {
        Some(value)
    }
}

// ---------------------------------------------------------------------
// Volume

/// Where "silence" starts: at or below this the field shows `-∞`.
pub const VOLUME_FLOOR_DB: Decibels = Decibels::MUTE;

pub fn format_volume(decibels: Decibels) -> String {
    if decibels <= VOLUME_FLOOR_DB {
        "-∞".to_string()
    } else {
        format!("{decibels:.2}")
    }
}

/// An empty field is 0 dB (JavaScript's `Number("")`); text that is not a
/// number, including the `-∞` the field itself shows, reverts.
pub fn commit_volume(text: &str, current: Decibels) -> Option<Decibels> {
    let text = text.trim();
    if text == format_volume(current) {
        return None;
    }
    let value = if text.is_empty() {
        Decibels::IDENTITY
    } else {
        match text.parse::<f32>() {
            Ok(value) => Decibels::new(value)?,
            _ => return None,
        }
    };

    if value == current { None } else { Some(value) }
}

#[cfg(test)]
mod tests {
    use sbsp_backend::model::units::Decibels;

    use super::*;

    fn spec(min: Option<f64>, max: Option<f64>, precision: usize) -> NumberSpec<f64> {
        NumberSpec {
            min,
            max,
            precision,
            ..NumberSpec::default()
        }
    }

    #[test]
    fn parse_float_prefix_reads_the_numeric_prefix_like_javascript() {
        assert_eq!(parse_float_prefix("12"), Some(12.0));
        assert_eq!(parse_float_prefix("12abc"), Some(12.0));
        assert_eq!(parse_float_prefix("  -3.5x"), Some(-3.5));
        assert_eq!(parse_float_prefix(".5"), Some(0.5));
        assert_eq!(parse_float_prefix("1."), Some(1.0));
        assert_eq!(parse_float_prefix("1e2"), Some(100.0));
        assert_eq!(parse_float_prefix("1e"), Some(1.0));
        assert_eq!(parse_float_prefix::<f64>("abc"), None);
        assert_eq!(parse_float_prefix::<f64>("."), None);
        assert_eq!(parse_float_prefix::<f64>("-"), None);
        assert_eq!(parse_float_prefix::<f64>(""), None);
    }

    #[test]
    fn a_number_is_formatted_to_its_precision() {
        assert_eq!(format_number(Some(2.5), 2), "2.50");
        assert_eq!(format_number(Some(3.0), 0), "3");
        assert_eq!(format_number::<f64>(None, 2), "");
    }

    #[test]
    fn committing_the_shown_text_changes_nothing() {
        let spec = spec(None, None, 2);
        assert_eq!(commit_number("2.50", Some(2.5), &spec), None);
        assert_eq!(commit_number("  2.50 ", Some(2.5), &spec), None,);
    }

    #[test]
    fn a_new_number_is_clamped_and_rounded() {
        let spec = spec(Some(0.0), Some(10.0), 1);
        assert_eq!(commit_number("4.26", Some(1.0), &spec), Some(4.3));
        assert_eq!(commit_number("99", Some(1.0), &spec), Some(10.0));
        assert_eq!(commit_number("-5", Some(1.0), &spec), Some(0.0));
    }

    #[test]
    fn a_number_that_rounds_to_the_current_value_is_unchanged() {
        let spec = spec(None, None, 0);
        assert_eq!(commit_number("5.2", Some(5.0), &spec), None);
    }

    #[test]
    fn unparsable_text_reverts() {
        let spec = spec(None, None, 0);
        assert_eq!(commit_number("abc", Some(5.0), &spec), None);
    }

    #[test]
    fn an_empty_number_is_null_only_when_allowed() {
        let spec = spec(None, None, 0);
        assert_eq!(commit_number("", Some(5.0), &spec), None);

        // Already empty: nothing to do.
        assert_eq!(commit_number::<f64>("", None, &spec), None);
    }

    #[test]
    fn the_buttons_step_and_stop_at_the_bounds() {
        let spec = NumberSpec {
            min: Some(0.0),
            max: Some(1.0),
            step: 0.25,
            ..NumberSpec::default()
        };
        assert_eq!(step_number(Some(0.5), &spec, 1), Some(0.75));
        assert_eq!(step_number(Some(0.9), &spec, 1), Some(1.0));
        assert_eq!(step_number(Some(0.1), &spec, -1), Some(0.0));
        // No value yet: up starts from min, down from max.
        assert_eq!(step_number(None, &spec, 1), Some(0.25));
        assert_eq!(step_number(None, &spec, -1), Some(0.75));
    }

    const fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn a_time_is_parsed_clamped_and_compared() {
        let spec = TimeSpec {
            max: Some(secs(100)),
            ..TimeSpec::default()
        };
        assert_eq!(
            commit_time("01:30.00", Some(secs(0)), &spec),
            Some(secs(90))
        );
        assert_eq!(commit_time("10:00", Some(secs(0)), &spec), Some(secs(100)));
        assert_eq!(commit_time("00:00.00", Some(secs(0)), &spec), None);
    }

    #[test]
    fn an_empty_time_becomes_the_default() {
        let spec = TimeSpec {
            default: secs(5),
            ..TimeSpec::default()
        };
        assert_eq!(commit_time("", Some(secs(1)), &spec), Some(secs(5)));
    }

    #[test]
    fn the_time_multiplier_applies_both_ways() {
        let spec = TimeSpec {
            multiply: 2.0,
            ..TimeSpec::default()
        };
        // Shown value is value * 2.
        assert_eq!(format_time(Some(secs(30)), &spec), "01:00.00");
        assert_eq!(
            commit_time("02:00.00", Some(secs(30)), &spec),
            Some(secs(60))
        );
    }

    #[test]
    fn the_volume_floor_shows_as_minus_infinity() {
        assert_eq!(format_volume(Decibels::new(-60.0).unwrap()), "-∞");
        assert_eq!(format_volume(Decibels::new(-75.0).unwrap()), "-∞");
        assert_eq!(format_volume(Decibels::new(-12.346).unwrap()), "-12.35");
        assert_eq!(format_volume(Decibels::new(0.0).unwrap()), "0.00");
    }

    #[test]
    fn a_volume_commits_numbers_and_reverts_text() {
        assert_eq!(
            commit_volume("-6", Decibels::IDENTITY),
            Some(Decibels::new(-6.0).unwrap())
        );
        assert_eq!(commit_volume("0.00", Decibels::IDENTITY), None);
        assert_eq!(commit_volume("-∞", Decibels::MUTE), None);
        assert_eq!(commit_volume("loud", Decibels::IDENTITY), None);
        assert_eq!(
            commit_volume("", Decibels::new(-6.0).unwrap()),
            Some(Decibels::IDENTITY)
        );
    }

    #[test]
    fn a_number_the_type_cannot_hold_reverts() {
        let spec = spec(None, None, 0);
        assert_eq!(commit_number("1e999", Some(1.0), &spec), None);
        // assert_eq!(commit_number::<f32>("1e39", Some(1.0_f32), &spec), None);
        assert_eq!(
            commit_number::<Duration>("1e20", Some(secs(1)), &spec),
            None
        );
        assert_eq!(commit_number::<Duration>("-1", Some(secs(1)), &spec), None);
    }
}
