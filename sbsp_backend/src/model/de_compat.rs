// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use serde::{
    Deserialize, Deserializer,
    de::{self, Visitor},
};
use std::{fmt, time::Duration};

pub fn de_duration_or_f64_secs<'de, D>(deserializer: D) -> Result<Duration, D::Error>
where
    D: Deserializer<'de>,
{
    struct DurationOrF64Visitor;

    impl<'de> Visitor<'de> for DurationOrF64Visitor {
        type Value = Duration;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a non-negative number of seconds (f64) or a Duration")
        }

        fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            secs_f64_to_duration(value).map_err(E::custom)
        }

        // like "1"
        fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(Duration::from_secs(value))
        }

        fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            if value < 0 {
                return Err(E::custom("duration cannot be negative"));
            }
            Ok(Duration::from_secs(value as u64))
        }

        // fallbacks to Duration's default serialize format
        fn visit_map<A>(self, map: A) -> Result<Self::Value, A::Error>
        where
            A: de::MapAccess<'de>,
        {
            Duration::deserialize(de::value::MapAccessDeserializer::new(map))
        }

        fn visit_seq<A>(self, seq: A) -> Result<Self::Value, A::Error>
        where
            A: de::SeqAccess<'de>,
        {
            Duration::deserialize(de::value::SeqAccessDeserializer::new(seq))
        }
    }

    deserializer.deserialize_any(DurationOrF64Visitor)
}

fn secs_f64_to_duration(secs: f64) -> Result<Duration, &'static str> {
    if !secs.is_finite() {
        return Err("duration must be finite");
    }
    if secs < 0.0 {
        return Err("duration cannot be negative");
    }
    Duration::try_from_secs_f64(secs).map_err(|_| "duration out of range")
}

pub fn de_option_duration_or_f64_secs<'de, D>(deserializer: D) -> Result<Option<Duration>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptionDurationOrF64Visitor;

    impl<'de> Visitor<'de> for OptionDurationOrF64Visitor {
        type Value = Option<Duration>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("null, a non-negative number of seconds (f64), or a Duration")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }

        fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
        where
            D: Deserializer<'de>,
        {
            // use general deserialization internally
            de_duration_or_f64_secs(deserializer).map(Some)
        }

        // Depending on the format, `deserialize_any` may bypass `null` and proceed directly to `visit_*`.
        fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            secs_f64_to_duration(value).map(Some).map_err(E::custom)
        }

        fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(Some(Duration::from_secs(value)))
        }

        fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            if value < 0 {
                return Err(E::custom("duration cannot be negative"));
            }
            Ok(Some(Duration::from_secs(value as u64)))
        }

        fn visit_map<A>(self, map: A) -> Result<Self::Value, A::Error>
        where
            A: de::MapAccess<'de>,
        {
            Duration::deserialize(de::value::MapAccessDeserializer::new(map)).map(Some)
        }

        fn visit_seq<A>(self, seq: A) -> Result<Self::Value, A::Error>
        where
            A: de::SeqAccess<'de>,
        {
            Duration::deserialize(de::value::SeqAccessDeserializer::new(seq)).map(Some)
        }
    }

    deserializer.deserialize_option(OptionDurationOrF64Visitor)
}

#[cfg(test)]
mod tests {
    use serde::Serialize;

    use super::*;

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    pub struct ConfigNormal {
        #[serde(deserialize_with = "de_duration_or_f64_secs")]
        pub timeout: Duration,
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    pub struct ConfigOpt {
        #[serde(default, deserialize_with = "de_option_duration_or_f64_secs")]
        pub timeout: Option<Duration>,
    }

    #[test]
    fn deserialize_duration_variants() {
        // 1. f64 (secs) -> Duration
        let f64_val: ConfigNormal = serde_json::from_str(r#"{"timeout": 1.5}"#).unwrap();
        assert_eq!(f64_val.timeout, Duration::from_millis(1500));

        // 2. int (secs) -> Duration
        let u64_val: ConfigNormal = serde_json::from_str(r#"{"timeout": 2}"#).unwrap();
        assert_eq!(u64_val.timeout, Duration::from_secs(2));

        // 3. Duration -> Duration
        let dur_val: ConfigNormal =
            serde_json::from_str(r#"{"timeout": {"secs": 3, "nanos": 250000000}}"#).unwrap();
        assert_eq!(dur_val.timeout, Duration::from_millis(3250));

        // 4. 0 is accepted
        let zero_val: ConfigNormal = serde_json::from_str(r#"{"timeout": 0.0}"#).unwrap();
        assert_eq!(zero_val.timeout, Duration::ZERO);

        // 5. negative is error
        assert!(serde_json::from_str::<ConfigNormal>(r#"{"timeout": -0.5}"#).is_err());
        assert!(serde_json::from_str::<ConfigNormal>(r#"{"timeout": -1}"#).is_err());

        // 6. null / missing as error
        assert!(serde_json::from_str::<ConfigNormal>(r#"{"timeout": null}"#).is_err());
        assert!(serde_json::from_str::<ConfigNormal>(r#"{}"#).is_err());
    }

    #[test]
    fn serialize_stays_standard_duration() {
        let cfg = ConfigNormal {
            timeout: Duration::from_millis(1500),
        };
        let json = serde_json::to_string(&cfg).unwrap();
        assert_eq!(json, r#"{"timeout":{"secs":1,"nanos":500000000}}"#);
    }

    #[test]
    fn deserialize_option_duration_variants() {
        // 1. missing -> None
        let missing: ConfigOpt = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(missing.timeout, None);

        // 2. null -> None
        let null_val: ConfigOpt = serde_json::from_str(r#"{"timeout": null}"#).unwrap();
        assert_eq!(null_val.timeout, None);

        // 3. f64 (secs) -> Some(Duration)
        let f64_val: ConfigOpt = serde_json::from_str(r#"{"timeout": 1.5}"#).unwrap();
        assert_eq!(f64_val.timeout, Some(Duration::from_millis(1500)));

        // 4. int (secs) -> Some(Duration)
        let int_val: ConfigOpt = serde_json::from_str(r#"{"timeout": 2}"#).unwrap();
        assert_eq!(int_val.timeout, Some(Duration::from_secs(2)));

        // 5. Duration-> Some(Duration)
        let dur_val: ConfigOpt =
            serde_json::from_str(r#"{"timeout": {"secs": 3, "nanos": 250000000}}"#).unwrap();
        assert_eq!(dur_val.timeout, Some(Duration::from_millis(3250)));

        // 6. negative as error
        assert!(serde_json::from_str::<ConfigOpt>(r#"{"timeout": -0.5}"#).is_err());
        assert!(serde_json::from_str::<ConfigOpt>(r#"{"timeout": -1}"#).is_err());
    }

    #[test]
    fn serialize_stays_standard_option_duration() {
        let cfg = ConfigOpt {
            timeout: Some(Duration::from_millis(1500)),
        };
        let json = serde_json::to_string(&cfg).unwrap();
        assert_eq!(json, r#"{"timeout":{"secs":1,"nanos":500000000}}"#);
    }
}
