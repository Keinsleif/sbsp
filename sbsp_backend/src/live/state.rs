// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use super::{PlaybackState, Timestamp};
use crate::{FullShowState, controller::state::SyncData, event::BackendEvent, model::ShowModel};

/// The show as a client follows it: the model, and where the cues are.
///
/// It starts from a snapshot of the host (`apply_snapshot`) and is kept
/// current by the host's events (`apply_event`); nothing else changes it.
/// What the events say about the model is the model itself, whole, so
/// applying one more than once leaves the same model. It takes the time as
/// a parameter (see [`Timestamp`]) and does no I/O, so it is the same on
/// every target.
///
/// What a client keeps for itself (the selection, the cursor, the assets,
/// the connection) is not here.
#[derive(Default)]
pub struct LiveShowState {
    model: ShowModel,
    playback: PlaybackState,
}

impl LiveShowState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn model(&self) -> &ShowModel {
        &self.model
    }

    pub fn playback(&self) -> &PlaybackState {
        &self.playback
    }

    /// For the calls that move the position shown forward in time
    /// (`PlaybackState::calculate_position`); the state itself changes only
    /// through `apply_snapshot` and `apply_event`.
    pub fn playback_mut(&mut self) -> &mut PlaybackState {
        &mut self.playback
    }

    pub fn apply_sync(&mut self, sync: &SyncData, now: Timestamp) {
        self.playback.handle_sync_event(sync, now)
    }

    /// Replaces everything with the host's state, as it was when the
    /// snapshot was made. The host's project status is not kept: a remote
    /// does not save.
    pub fn apply_snapshot(&mut self, snapshot: FullShowState, now: Timestamp, is_resync: bool) {
        if !is_resync {
            self.playback.reset_latency();
        }
        self.playback.update(&snapshot.show_state, now);
        self.model = snapshot.show_model;
    }

    /// Takes in one event of the host's. Those that say nothing about the
    /// model or the playback (saved, an operation failed, an asset's
    /// analysis, which cues were removed — the list that follows has the
    /// result) change nothing.
    pub fn apply_event(&mut self, event: &BackendEvent, now: Timestamp) {
        match event {
            BackendEvent::CueStatus(param) => self.playback.handle_cue_state_event(param, now),
            BackendEvent::ShowModelLoaded { model, .. }
            | BackendEvent::ShowModelReset { model } => {
                self.model = model.clone();
            }
            BackendEvent::CueListUpdated { cue_list } => self.model.cue_list = cue_list.clone(),
            BackendEvent::SettingsUpdated { new_settings } => {
                self.model.settings = new_settings.as_ref().clone();
            }
            BackendEvent::ModelNameUpdated { new_name } => self.model.name = new_name.clone(),
            BackendEvent::ShowModelSaved { .. }
            | BackendEvent::CueRemoved { .. }
            | BackendEvent::AssetMetadata { .. }
            | BackendEvent::AssetResult { .. }
            | BackendEvent::OperationFailed { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, path::PathBuf, time::Duration};

    use indexmap::IndexMap;

    use super::*;
    use crate::{
        controller::state::{ActiveCue, PlaybackStatus, ShowState, StateParam},
        event::{BackendError, CueStatusEventParam},
        manager::project::{ProjectStatus, ProjectType},
        model::{
            cue::{
                Cue, CueChain, CueColor, CueCursorAdvanceTriggerOverride, CueList, CueParam, Uuid,
                WaitCueParam,
            },
            settings::{CursorAdvanceTrigger, ShowSettings},
        },
    };

    const fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn cue(id: Uuid) -> Cue {
        Cue {
            id,
            number: String::new(),
            name: None,
            notes: String::new(),
            color: CueColor::default(),
            pre_wait: Duration::ZERO,
            chain: CueChain::default(),
            treat_stop_as_completed: false,
            cursor_advance_trigger_override: CueCursorAdvanceTriggerOverride::default(),
            parent_id: None,
            params: CueParam::Wait(WaitCueParam { duration: secs(1) }),
        }
    }

    fn list_of(ids: &[Uuid]) -> CueList {
        CueList {
            cues: ids.iter().map(|&id| (id, cue(id))).collect(),
            root_ids: ids.to_vec(),
        }
    }

    fn model_of(name: &str, ids: &[Uuid]) -> ShowModel {
        ShowModel {
            name: name.to_owned(),
            cue_list: list_of(ids),
            settings: ShowSettings::default(),
        }
    }

    fn active(cue_id: Uuid, position: u64, status: PlaybackStatus) -> ActiveCue {
        ActiveCue {
            cue_id,
            position: secs(position),
            duration: secs(10),
            status,
            params: StateParam::None,
        }
    }

    fn snapshot(model: ShowModel, cues: Vec<ActiveCue>) -> FullShowState {
        FullShowState {
            project_status: ProjectStatus::Unsaved,
            show_model: model,
            show_state: ShowState {
                active_cues: cues
                    .into_iter()
                    .map(|cue| (cue.cue_id, cue))
                    .collect::<IndexMap<_, _>>(),
            },
        }
    }

    #[test]
    fn a_snapshot_replaces_the_model_and_the_active_cues() {
        let (old, new) = (Uuid::new_v4(), Uuid::new_v4());
        let mut live = LiveShowState::new();
        live.apply_snapshot(
            snapshot(
                model_of("old", &[old]),
                vec![active(old, 1, PlaybackStatus::Playing)],
            ),
            Timestamp::ZERO,
            true,
        );

        live.apply_snapshot(
            snapshot(
                model_of("new", &[new]),
                vec![active(new, 2, PlaybackStatus::Paused)],
            ),
            Timestamp::ZERO,
            true,
        );

        assert_eq!(live.model().name, "new");
        assert!(live.model().cue_list.cues.contains_key(&new));
        assert!(!live.model().cue_list.cues.contains_key(&old));
        assert!(live.playback().active_cues.contains_key(&new));
        assert!(!live.playback().active_cues.contains_key(&old));
    }

    #[test]
    fn model_events_replace_what_they_carry() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let mut live = LiveShowState::new();
        live.apply_snapshot(
            snapshot(model_of("show", &[a]), vec![]),
            Timestamp::ZERO,
            true,
        );

        live.apply_event(
            &BackendEvent::CueListUpdated {
                cue_list: list_of(&[a, b]),
            },
            Timestamp::ZERO,
        );
        assert_eq!(live.model().cue_list.root_ids, vec![a, b]);
        assert_eq!(live.model().name, "show");

        live.apply_event(
            &BackendEvent::ModelNameUpdated {
                new_name: "renamed".to_owned(),
            },
            Timestamp::ZERO,
        );
        assert_eq!(live.model().name, "renamed");
        assert_eq!(live.model().cue_list.root_ids, vec![a, b]);

        let mut settings = ShowSettings::default();
        settings.general.cursor_advance_trigger = CursorAdvanceTrigger::OnCompleted;
        live.apply_event(
            &BackendEvent::SettingsUpdated {
                new_settings: Box::new(settings.clone()),
            },
            Timestamp::ZERO,
        );
        assert_eq!(live.model().settings, settings);
    }

    #[test]
    fn applying_a_model_event_twice_leaves_the_same_model() {
        let a = Uuid::new_v4();
        let mut live = LiveShowState::new();
        let event = BackendEvent::CueListUpdated {
            cue_list: list_of(&[a]),
        };

        live.apply_event(&event, Timestamp::ZERO);
        let once = live.model().clone();
        live.apply_event(&event, Timestamp::ZERO);

        assert_eq!(*live.model(), once);
    }

    #[test]
    fn a_loaded_or_reset_model_replaces_the_whole_model() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let mut live = LiveShowState::new();
        live.apply_snapshot(
            snapshot(model_of("first", &[a]), vec![]),
            Timestamp::ZERO,
            true,
        );

        live.apply_event(
            &BackendEvent::ShowModelLoaded {
                model: model_of("loaded", &[b]),
                project_type: ProjectType::SingleFile,
                path: PathBuf::from("/show"),
            },
            Timestamp::ZERO,
        );
        assert_eq!(live.model().name, "loaded");
        assert_eq!(live.model().cue_list.root_ids, vec![b]);

        live.apply_event(
            &BackendEvent::ShowModelReset {
                model: model_of("reset", &[]),
            },
            Timestamp::ZERO,
        );
        assert_eq!(live.model().name, "reset");
        assert!(live.model().cue_list.root_ids.is_empty());
    }

    #[test]
    fn events_that_say_nothing_of_the_state_change_nothing() {
        let a = Uuid::new_v4();
        let mut live = LiveShowState::new();
        live.apply_snapshot(
            snapshot(
                model_of("show", &[a]),
                vec![active(a, 1, PlaybackStatus::Playing)],
            ),
            Timestamp::ZERO,
            true,
        );
        let model = live.model().clone();

        for event in [
            BackendEvent::ShowModelSaved {
                project_type: ProjectType::SingleFile,
                path: PathBuf::from("/show"),
            },
            BackendEvent::CueRemoved {
                cue_ids: HashSet::from([a]),
            },
            BackendEvent::OperationFailed {
                error: BackendError::CueEdit {
                    message: "no".to_owned(),
                },
            },
        ] {
            live.apply_event(&event, Timestamp::ZERO);
        }

        assert_eq!(*live.model(), model);
        assert!(live.playback().active_cues.contains_key(&a));
    }

    #[test]
    fn cue_status_events_move_the_playback_state() {
        let a = Uuid::new_v4();
        let mut live = LiveShowState::new();

        live.apply_event(
            &BackendEvent::CueStatus(CueStatusEventParam::Started {
                cue_id: a,
                position: secs(0),
                duration: secs(10),
                params: StateParam::None,
            }),
            Timestamp::ZERO,
        );
        assert_eq!(
            live.playback().active_cues[&a].status,
            PlaybackStatus::Playing
        );

        live.apply_event(
            &BackendEvent::CueStatus(CueStatusEventParam::Stopped { cue_id: a }),
            Timestamp::ZERO,
        );
        assert!(!live.playback().active_cues.contains_key(&a));
    }

    #[test]
    fn a_sync_makes_the_active_cues_the_hosts() {
        let (kept, gone) = (Uuid::new_v4(), Uuid::new_v4());
        let mut live = LiveShowState::new();
        live.apply_snapshot(
            snapshot(
                model_of("show", &[kept, gone]),
                vec![
                    active(kept, 1, PlaybackStatus::Playing),
                    active(gone, 1, PlaybackStatus::Playing),
                ],
            ),
            Timestamp::ZERO,
            true,
        );

        live.apply_sync(
            &SyncData {
                latency: secs(0),
                cues: vec![active(kept, 1, PlaybackStatus::Playing)],
            },
            Timestamp::ZERO + secs(5),
        );

        assert!(live.playback().active_cues.contains_key(&kept));
        assert!(!live.playback().active_cues.contains_key(&gone));
    }
}
