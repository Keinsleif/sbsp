// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use serde::{Deserialize, Deserializer, de};
use std::time::Duration;

#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "a number of seconds or an object with `secs` and `nanos`"
)]
enum SecsOrDuration {
    SecsF64(f64),
    Duration(Duration),
}

pub fn de_duration_or_f64_secs<'de, D>(deserializer: D) -> Result<Duration, D::Error>
where
    D: Deserializer<'de>,
{
    match SecsOrDuration::deserialize(deserializer)? {
        SecsOrDuration::SecsF64(secs) => {
            Duration::try_from_secs_f64(secs).map_err(de::Error::custom)
        }
        SecsOrDuration::Duration(duration) => Ok(duration),
    }
}

pub fn de_option_duration_or_f64_secs<'de, D>(deserializer: D) -> Result<Option<Duration>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    struct Compat(#[serde(deserialize_with = "de_duration_or_f64_secs")] Duration);

    Ok(Option::<Compat>::deserialize(deserializer)?.map(|compat| compat.0))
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

    #[test]
    fn cues_saved_with_numeric_seconds_are_read() {
        use crate::manager::project::{ProjectCue, ProjectCueParam};
        use crate::model::cue::{
            Cue, CueParam,
            audio::{AudioCueParam, Easing, SoundType},
        };
        use serde_json::json;

        let wait = json!({
            "id": uuid::Uuid::nil(),
            "preWait": 0.5,
            "params": { "type": "wait", "duration": 1.5 },
        });

        let cue: Cue = serde_json::from_value(wait.clone()).unwrap();
        assert_eq!(cue.pre_wait, Duration::from_millis(500));
        assert!(matches!(
            cue.params,
            CueParam::Wait(w) if w.duration == Duration::from_millis(1500)
        ));

        let project: ProjectCue = serde_json::from_value(wait).unwrap();
        assert_eq!(project.pre_wait, Duration::from_millis(500));
        assert!(matches!(
            project.params,
            ProjectCueParam::Wait(w) if w.duration == Duration::from_millis(1500)
        ));

        let audio: AudioCueParam = serde_json::from_value(json!({
            "target": "a.wav",
            "startTime": 1.5,
            "endTime": null,
            "fadeInParam": { "duration": 2, "easing": Easing::Linear },
            "volume": 0.0,
            "pan": 0.0,
            "repeat": false,
            "soundType": SoundType::default(),
        }))
        .unwrap();
        assert_eq!(audio.start_time, Some(Duration::from_millis(1500)));
        assert_eq!(audio.end_time, None);
        assert_eq!(
            audio.fade_in_param.unwrap().duration,
            Duration::from_secs(2)
        );
    }
}
