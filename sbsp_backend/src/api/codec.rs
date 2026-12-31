// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! Encoding and decoding of the API's messages.

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeOwned, IntoDeserializer, value},
};

/// How the messages of a connection are encoded once it is authenticated.
/// The handshake is always JSON.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum WireFormat {
    /// JSON, in text frames.
    #[default]
    Json,
    /// MessagePack, in binary frames.
    MessagePack,
}

impl WireFormat {
    pub const ALL: [Self; 2] = [Self::Json, Self::MessagePack];

    pub fn encode<T: Serialize>(self, message: &T) -> Result<Payload, CodecError> {
        Ok(match self {
            Self::Json => Payload::Text(serde_json::to_string(message)?),
            // Structs as maps: flattened and internally tagged types cannot
            // be read back from the array form.
            Self::MessagePack => Payload::Binary(rmp_serde::to_vec_named(message)?),
        })
    }
}

/// Reads a list of formats, leaving out the names it does not know.
pub(super) fn known_formats<'de, D>(deserializer: D) -> Result<Vec<WireFormat>, D::Error>
where
    D: Deserializer<'de>,
{
    let names = Vec::<String>::deserialize(deserializer)?;
    Ok(names
        .iter()
        .filter_map(|name| {
            let name: value::StrDeserializer<value::Error> = name.as_str().into_deserializer();
            WireFormat::deserialize(name).ok()
        })
        .collect())
}

/// An encoded message, by the kind of frame that carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payload {
    Text(String),
    Binary(Vec<u8>),
}

#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("MessagePack encoding error: {0}")]
    Encode(#[from] rmp_serde::encode::Error),

    #[error("MessagePack decoding error: {0}")]
    Decode(#[from] rmp_serde::decode::Error),
}

/// Decodes the content of a text frame.
pub fn decode_text<T: DeserializeOwned>(text: &str) -> Result<T, CodecError> {
    Ok(serde_json::from_str(text)?)
}

/// Decodes the content of a binary frame.
pub fn decode_binary<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, CodecError> {
    Ok(rmp_serde::from_slice(bytes)?)
}

pub fn decode_payload<T: DeserializeOwned>(payload: &Payload) -> Result<T, CodecError> {
    match payload {
        Payload::Text(text) => decode_text(text),
        Payload::Binary(items) => decode_binary(items),
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, path::PathBuf, time::Duration};

    use indexmap::IndexMap;
    use uuid::Uuid;

    use super::*;
    use crate::{
        FullShowState,
        api::{WsCommand, WsFeedback},
        controller::{
            ControllerCommand,
            state::{ActiveCue, AudioStateParam, PlaybackStatus, ShowState, StateParam},
        },
        event::{BackendEvent, CueStatusEventParam, SyncData},
        manager::{
            ModelCommand,
            project::{ProjectStatus, ProjectType},
        },
        model::{
            ShowModel,
            cue::{
                Cue, CueChain, CueColor, CueCursorAdvanceTriggerOverride, CueList, CueParam,
                FadeCueParam,
                audio::{Decibels, FadeParam},
                group::{GroupCueParamBase, GroupMode},
            },
            settings::{CursorAdvanceTrigger, ShowSettings},
        },
    };

    /// Checks that `message` reads back the same in every format.
    fn round_trip<T: Serialize + DeserializeOwned>(message: &T) {
        let expected = serde_json::to_value(message).unwrap();
        for format in WireFormat::ALL {
            let decoded: T = match format.encode(message).unwrap() {
                Payload::Text(text) => decode_text(&text).unwrap(),
                Payload::Binary(bytes) => decode_binary(&bytes).unwrap(),
            };
            assert_eq!(
                serde_json::to_value(&decoded).unwrap(),
                expected,
                "{format:?}"
            );
        }
    }

    fn cue(id: Uuid, parent_id: Option<Uuid>, params: CueParam) -> Cue {
        Cue {
            id,
            number: "1".to_string(),
            name: Some("cue".to_string()),
            notes: String::new(),
            color: CueColor::Blue,
            pre_wait: Duration::from_millis(1500),
            chain: CueChain::AfterStart {
                target_id: Some(Uuid::new_v4()),
            },
            treat_stop_as_completed: true,
            cursor_advance_trigger_override: CueCursorAdvanceTriggerOverride::Override(
                CursorAdvanceTrigger::Manual,
            ),
            parent_id,
            params,
        }
    }

    fn group_and_child() -> (Cue, Cue) {
        let group_id = Uuid::new_v4();
        let child_id = Uuid::new_v4();
        let group = cue(
            group_id,
            None,
            CueParam::Group {
                base: GroupCueParamBase {
                    mode: GroupMode::Playlist { repeat: true },
                },
                children: vec![child_id],
            },
        );
        let child = cue(
            child_id,
            Some(group_id),
            CueParam::Fade(FadeCueParam {
                target: Uuid::new_v4(),
                volume: Decibels::new(-6.0).unwrap(),
                fade_param: FadeParam::default(),
                stop_target_on_complete: true,
            }),
        );
        (group, child)
    }

    fn cue_list() -> CueList {
        let (group, child) = group_and_child();
        CueList {
            root_ids: vec![group.id],
            cues: HashMap::from([(group.id, group), (child.id, child)]),
        }
    }

    fn active_cue() -> ActiveCue {
        ActiveCue {
            cue_id: Uuid::new_v4(),
            position: Duration::from_secs_f64(12.3),
            duration: Duration::from_secs_f64(180.0),
            status: PlaybackStatus::Playing,
            params: StateParam::Audio(AudioStateParam {
                repeating: true,
                volume: Decibels::new(-3.0).unwrap(),
            }),
        }
    }

    #[test]
    fn a_full_state_reads_back_in_every_format() {
        let active = active_cue();
        let state = FullShowState {
            project_status: ProjectStatus::Saved {
                project_type: ProjectType::ProjectFolder,
                path: PathBuf::from("show/model.sbsp"),
            },
            show_model: ShowModel {
                name: "show".to_string(),
                cue_list: cue_list(),
                settings: ShowSettings::default(),
            },
            show_state: ShowState {
                active_cues: IndexMap::from([(active.cue_id, active)]),
            },
        };
        round_trip(&WsFeedback::FullShowState(Box::new(state)));
    }

    #[test]
    fn events_read_back_in_every_format() {
        let events = [
            BackendEvent::CueStatus(CueStatusEventParam::Started {
                cue_id: Uuid::new_v4(),
                position: Duration::from_secs(0),
                duration: Duration::from_secs(0),
                params: StateParam::None,
            }),
            BackendEvent::CueListUpdated {
                cue_list: cue_list(),
            },
            BackendEvent::SyncState(SyncData {
                latency: Duration::from_millis(40),
                cues: vec![active_cue()],
            }),
        ];
        for event in events {
            round_trip(&WsFeedback::Event(Box::new(event)));
        }
    }

    #[test]
    fn commands_read_back_in_every_format() {
        let (group, _) = group_and_child();
        round_trip(&WsCommand::Control(ControllerCommand::SeekTo(
            Uuid::new_v4(),
            Duration::from_secs_f64(1.5),
        )));
        round_trip(&WsCommand::Model(Box::new(ModelCommand::UpdateCue(group))));
    }
}
