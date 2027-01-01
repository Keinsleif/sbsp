// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::f32::consts::SQRT_2;
use std::ops::{Add, Mul, Neg, Sub};
use std::{fmt::Display, time::Duration};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Decibels(f32);

impl Default for Decibels {
    fn default() -> Self {
        Self(0.0)
    }
}

impl Decibels {
    pub const MUTE: Self = Self(-60.0);
    pub const IDENTITY: Self = Self(0.0);

    #[inline]
    pub const fn new(value: f32) -> Option<Self> {
        if value.is_finite() {
            Some(Self(value))
        } else {
            None
        }
    }

    #[inline]
    pub fn from_amplitude(value: f32) -> Self {
        if value.is_finite() && value > 0.0 {
            Self(value.log10() * 20.0)
        } else {
            Self::MUTE
        }
    }

    #[inline]
    pub fn is_silent(self) -> bool {
        self.0 <= Self::MUTE.0
    }

    #[inline]
    pub fn is_identity(self) -> bool {
        self.0 == Self::IDENTITY.0
    }

    #[inline]
    pub fn stack(self, rhs: Self) -> Self {
        let sum = self.0 + rhs.0;
        if self.is_silent() || rhs.is_silent() || sum <= Self::MUTE.0 {
            Self::MUTE
        } else {
            Self(sum)
        }
    }

    #[inline]
    pub const fn as_db_f32(self) -> f32 {
        self.0
    }

    #[inline]
    pub fn as_amplitude(self) -> f32 {
        if self.is_silent() {
            0.0
        } else {
            10.0f32.powf(self.0 / 20.0)
        }
    }

    #[inline]
    pub const fn clamp(mut self, min: Self, max: Self) -> Self {
        if self.0 < min.0 {
            self.0 = min.0;
        }
        if self.0 > max.0 {
            self.0 = max.0;
        }
        self
    }

    #[inline]
    pub const fn max(self, rhs: Self) -> Self {
        if self.0 >= rhs.0 { self } else { rhs }
    }

    #[inline]
    pub const fn min(self, rhs: Self) -> Self {
        if self.0 <= rhs.0 { self } else { rhs }
    }
}

impl<'de> Deserialize<'de> for Decibels {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f32::deserialize(deserializer)?;
        Self::new(value).ok_or(serde::de::Error::custom("decibels must be finite"))
    }
}

impl Display for Decibels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Add for Decibels {
    type Output = Decibels;

    #[inline]
    fn add(self, rhs: Self) -> Self::Output {
        Self(self.0 + rhs.0)
    }
}

impl Sub for Decibels {
    type Output = Decibels;

    #[inline]
    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0 - rhs.0)
    }
}

impl Mul<f32> for Decibels {
    type Output = Decibels;

    #[inline]
    fn mul(self, rhs: f32) -> Self::Output {
        Self(self.0 * rhs)
    }
}

impl Neg for Decibels {
    type Output = Self;

    #[inline]
    fn neg(self) -> Self::Output {
        Self(-self.0)
    }
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Pan(f32);

impl Pan {
    pub const LEFT: Self = Pan(-1.0);
    pub const CENTER: Self = Pan(0.0);
    pub const RIGHT: Self = Pan(1.0);

    #[inline]
    pub const fn new(value: f32) -> Option<Self> {
        if value.is_finite() && value.abs() <= 1.0 {
            Some(Self(value))
        } else {
            None
        }
    }

    #[inline]
    pub fn as_f32(self) -> f32 {
        self.0
    }

    #[inline]
    pub fn as_lr_gain(self) -> (f32, f32) {
        let right_amount = (self.0 + 1.0) * 0.5;
        (
            (1.0 - right_amount).sqrt() * SQRT_2,
            right_amount.sqrt() * SQRT_2,
        )
    }

    pub fn abs_diff_f32(self, other: Self) -> f32 {
        (self.0 - other.0).abs()
    }
}

impl Default for Pan {
    fn default() -> Self {
        Self::CENTER
    }
}

impl<'de> Deserialize<'de> for Pan {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f32::deserialize(deserializer)?;
        Self::new(value).ok_or(serde::de::Error::custom("pan must be >=-1.0, <=1.0"))
    }
}

impl Display for Pan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct EasingPower(f32);

impl EasingPower {
    pub const LINEAR: Self = Self(1.0);
    pub const QUAD: Self = Self(2.0);
    pub const CUBIC: Self = Self(3.0);
    pub const QUART: Self = Self(4.0);
    pub const QUINT: Self = Self(5.0);

    #[inline]
    pub const fn new(value: f32) -> Option<Self> {
        if value.is_finite() && value > 0.0 {
            Some(Self(value))
        } else {
            None
        }
    }

    #[inline]
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl<'de> Deserialize<'de> for EasingPower {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f32::deserialize(deserializer)?;
        Self::new(value).ok_or(serde::de::Error::custom(
            "easing power must be finite and >0.0",
        ))
    }
}

impl Display for EasingPower {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct DurationRange(f64);

impl DurationRange {
    pub const START: Self = Self(0.0);
    pub const END: Self = Self(1.0);

    pub const fn new(value: f64) -> Option<Self> {
        if value.is_finite() && value >= 0.0 && value <= 1.0 {
            Some(Self(value))
        } else {
            None
        }
    }

    pub const fn new_clamped(value: f64) -> Option<Self> {
        if value.is_finite() {
            Some(Self(value.clamp(0.0, 1.0)))
        } else {
            None
        }
    }

    #[inline]
    pub fn as_f64(self) -> f64 {
        self.0
    }

    #[inline]
    pub fn from_pos(position: Duration, duration: Duration) -> Option<Self> {
        if duration.is_zero() {
            return None;
        }
        Self::new(position.div_duration_f64(duration))
    }

    #[inline]
    pub fn get_pos(self, duration: Duration) -> Duration {
        duration.mul_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for DurationRange {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f64::deserialize(deserializer)?;
        Self::new(value).ok_or(serde::de::Error::custom(
            "duration range must be >=0, <=1.0",
        ))
    }
}

impl Display for DurationRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Sub for DurationRange {
    type Output = f64;

    #[inline]
    fn sub(self, rhs: Self) -> Self::Output {
        self.0 - rhs.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decibels_stack() {
        assert_eq!(Decibels::MUTE.stack(Decibels(6.0)), Decibels::MUTE);

        assert_eq!(Decibels(-40.0).stack(Decibels(-40.0)), Decibels::MUTE);

        assert_eq!(Decibels(-30.0).stack(Decibels(-20.0)), Decibels(-50.0));
    }

    #[test]
    fn as_amplitude_clamp() {
        assert_eq!(Decibels::MUTE.as_amplitude(), 0.0);

        assert_ne!(Decibels(-59.9).as_amplitude(), 0.0);
    }
}
