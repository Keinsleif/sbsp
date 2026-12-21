// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::{collections::HashSet, path::PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[cfg(feature = "backend")]
use crate::executor::ExecutorEvent;
use crate::{
    asset_processor::{AssetData, AssetMetadata},
    controller::state::{ActiveCue, StateParam},
    manager::project::ProjectType,
    model::{ShowModel, cue::CueList, settings::ShowSettings},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "param",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BackendEvent {
    // Cue Status Events
    CueStatus(CueStatusEventParam),

    // System Events
    SyncState(SyncData),

    // Model Events
    ShowModelLoaded {
        model: ShowModel,
        project_type: ProjectType,
        path: PathBuf,
    },
    ShowModelSaved {
        project_type: ProjectType,
        path: PathBuf,
    },
    ShowModelReset {
        model: ShowModel,
    },
    CueRemoved {
        cue_ids: HashSet<Uuid>,
    },
    CueListUpdated {
        #[serde(flatten)]
        cue_list: CueList,
    },
    SettingsUpdated {
        new_settings: Box<ShowSettings>,
    },
    ModelNameUpdated {
        new_name: String,
    },

    // AssetProcessor Events
    AssetMetadata {
        path: PathBuf,
        data: AssetMetadata,
    },
    AssetResult {
        path: PathBuf,
        result: Result<AssetData, String>,
    },

    OperationFailed {
        error: BackendError,
    },
}

impl BackendEvent {
    /// Whether a snapshot of the show has all this event tells. What it has
    /// not (the outcome of a request) is not for a snapshot to take the place
    /// of.
    pub fn is_covered_by_state(&self) -> bool {
        match self {
            BackendEvent::CueStatus(_)
            | BackendEvent::SyncState(_)
            | BackendEvent::ShowModelLoaded { .. }
            | BackendEvent::ShowModelSaved { .. }
            | BackendEvent::ShowModelReset { .. }
            | BackendEvent::CueRemoved { .. }
            | BackendEvent::CueListUpdated { .. }
            | BackendEvent::SettingsUpdated { .. }
            | BackendEvent::ModelNameUpdated { .. } => true,
            BackendEvent::AssetMetadata { .. }
            | BackendEvent::AssetResult { .. }
            | BackendEvent::OperationFailed { .. } => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CueStatusEventParam {
    Triggered {
        cue_id: Uuid,
    },
    Loaded {
        cue_id: Uuid,
        position: f64,
        duration: f64,
    },
    PreWaitStarted {
        cue_id: Uuid,
        duration: f64,
    },
    PreWaitPaused {
        cue_id: Uuid,
        position: f64,
    },
    PreWaitResumed {
        cue_id: Uuid,
    },
    PreWaitCompleted {
        cue_id: Uuid,
    },
    Started {
        cue_id: Uuid,
        position: f64,
        duration: f64,
        params: StateParam,
    },
    Paused {
        cue_id: Uuid,
        position: f64,
    },
    Resumed {
        cue_id: Uuid,
    },
    Stopping {
        cue_id: Uuid,
    },
    Stopped {
        cue_id: Uuid,
    },
    Seeked {
        cue_id: Uuid,
        position: f64,
    },
    Completed {
        cue_id: Uuid,
    },
    Error {
        cue_id: Uuid,
        error: String,
    },
    StateParamUpdated {
        cue_id: Uuid,
        params: StateParam,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BackendError {
    CueExecute { cue_id: Uuid, message: String },
    SaveToFile { path: PathBuf, message: String },
    LoadFromFile { path: PathBuf, message: String },
    ExportToFolder { path: PathBuf, message: String },
    CueEdit { message: String },
    AudioOutputFallback { device: bool, config: bool },
    Custom { id: usize, message: String },
}

#[cfg(feature = "backend")]
impl From<ExecutorEvent> for Option<BackendEvent> {
    fn from(value: ExecutorEvent) -> Self {
        use crate::executor::ExecutorEvent;

        if let ExecutorEvent::AudioOutputFallback { device, config } = value {
            Some(BackendEvent::OperationFailed {
                error: BackendError::AudioOutputFallback { device, config },
            })
        } else {
            let status_param = match value {
                ExecutorEvent::Triggered { cue_id } => {
                    Some(CueStatusEventParam::Triggered { cue_id })
                }
                ExecutorEvent::Loaded {
                    cue_id,
                    position,
                    duration,
                } => Some(CueStatusEventParam::Loaded {
                    cue_id,
                    position,
                    duration,
                }),
                ExecutorEvent::Started {
                    cue_id,
                    position,
                    duration,
                    initial_params,
                } => Some(CueStatusEventParam::Started {
                    cue_id,
                    position,
                    duration,
                    params: initial_params,
                }),
                ExecutorEvent::Paused {
                    cue_id, position, ..
                } => Some(CueStatusEventParam::Paused { cue_id, position }),
                ExecutorEvent::Resumed { cue_id } => Some(CueStatusEventParam::Resumed { cue_id }),
                ExecutorEvent::Stopped { cue_id } => Some(CueStatusEventParam::Stopped { cue_id }),
                ExecutorEvent::Completed { cue_id } => {
                    Some(CueStatusEventParam::Completed { cue_id })
                }
                ExecutorEvent::Progress { .. } => None,
                ExecutorEvent::Seeked { cue_id, position } => {
                    Some(CueStatusEventParam::Seeked { cue_id, position })
                }
                ExecutorEvent::Stopping { cue_id, .. } => {
                    Some(CueStatusEventParam::Stopping { cue_id })
                }
                ExecutorEvent::StateParamUpdated { cue_id, params } => {
                    Some(CueStatusEventParam::StateParamUpdated { cue_id, params })
                }
                ExecutorEvent::Error { cue_id, error } => {
                    Some(CueStatusEventParam::Error { cue_id, error })
                }
                ExecutorEvent::PreWaitStarted { cue_id, duration } => {
                    Some(CueStatusEventParam::PreWaitStarted { cue_id, duration })
                }
                ExecutorEvent::PreWaitProgress { .. } => None,
                ExecutorEvent::PreWaitPaused {
                    cue_id, position, ..
                } => Some(CueStatusEventParam::PreWaitPaused { cue_id, position }),
                ExecutorEvent::PreWaitResumed { cue_id } => {
                    Some(CueStatusEventParam::PreWaitResumed { cue_id })
                }
                ExecutorEvent::PreWaitCompleted { cue_id } => {
                    Some(CueStatusEventParam::PreWaitCompleted { cue_id })
                }
                ExecutorEvent::AudioOutputFallback { .. } => None,
            };
            status_param.map(BackendEvent::CueStatus)
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SyncData {
    pub latency: f64,
    /// Every active cue as the host's state has it.
    pub cues: Vec<ActiveCue>,
}

// `serde_json` comes with the `backend` feature.
#[cfg(all(test, feature = "backend"))]
mod tests {
    use super::*;
    use crate::controller::state::PlaybackStatus;

    #[test]
    fn a_sync_carries_the_active_cues_whole() {
        let sync = SyncData {
            latency: 0.04,
            cues: vec![ActiveCue {
                cue_id: Uuid::new_v4(),
                position: 12.3,
                duration: 180.0,
                status: PlaybackStatus::Paused,
                params: StateParam::None,
            }],
        };

        let json = serde_json::to_string(&sync).unwrap();
        assert!(json.contains("\"cueId\""));
        assert_eq!(serde_json::from_str::<SyncData>(&json).unwrap(), sync);
    }
}
