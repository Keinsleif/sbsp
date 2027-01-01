// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use serde::{Deserialize, Serialize};
#[cfg(feature = "backend")]
use tokio::sync::{broadcast, mpsc, watch};

#[cfg(feature = "backend")]
use crate::{
    asset_processor::{AssetProcessor, AssetProcessorHandle},
    controller::{
        CueController, CueControllerHandle,
        state::{ActiveCue, SyncData},
    },
    engine::{
        EngineEvent,
        audio_engine::{AudioCommand, AudioEngine},
        wait_engine::{WaitCommand, WaitEngine},
    },
    event::BackendEvent,
    executor::{Executor, ExecutorCommand, ExecutorEvent},
    level::SharedLevel,
    manager::{ShowModelHandle, ShowModelManager},
    model::settings::ShowAudioSettings,
};
use crate::{controller::state::ShowState, manager::project::ProjectStatus, model::ShowModel};

pub mod action;
pub mod asset_processor;
pub mod controller;
#[cfg(feature = "backend")]
mod engine;
pub mod event;
#[cfg(feature = "backend")]
mod executor;
pub mod helper;
pub mod level;
pub mod live;
pub mod manager;
pub mod model;

#[cfg(feature = "protocol")]
pub mod api;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FullShowState {
    pub project_status: ProjectStatus,
    pub show_model: ShowModel,
    pub show_state: ShowState,
}

impl FullShowState {
    /// A show with nothing in it.
    pub fn empty() -> Self {
        Self {
            project_status: ProjectStatus::Unsaved,
            show_model: ShowModel::default(),
            show_state: ShowState::default(),
        }
    }
}

#[derive(Default)]
pub struct BackendSettings {
    pub copy_assets_when_add: bool,
    pub audio: BackendAudioSettings,
}

#[derive(Default, Clone, PartialEq)]
pub struct BackendAudioSettings {
    pub device_id: Option<String>,
    pub channel_count: Option<u16>,
    pub sample_rate: Option<u32>,
    pub buffer_size: Option<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum StateRequestError {
    #[error("This handle's snapshot comes through the event stream, not as a return value")]
    NotLocal,
}

#[cfg(feature = "backend")]
#[derive(Clone)]
pub struct BackendHandle {
    pub model_handle: ShowModelHandle,
    pub asset_processor_handle: AssetProcessorHandle,
    pub controller_handle: CueControllerHandle,
    pub level_meter: Option<SharedLevel>,
    request_state_sync_tx: Option<mpsc::Sender<()>>,
    /// The playback state, for the host's own handle to read its state
    /// with. A remote's handle has none.
    state_rx: Option<watch::Receiver<ShowState>>,
    /// A remote's way to ask the host for its state, which then comes back
    /// among the events (`ClientEvent::Snapshot`). The host's own handle
    /// has none.
    request_resync_tx: Option<mpsc::Sender<()>>,
    /// A remote's way to ask the host for its output level (which then
    /// arrives in `level_meter`). The host's own handle has none.
    level_stream_tx: Option<mpsc::Sender<bool>>,
}

#[cfg(feature = "backend")]
impl BackendHandle {
    pub async fn request_state_sync(&self) {
        if let Some(tx) = &self.request_state_sync_tx
            && let Err(e) = tx.send(()).await
        {
            log::error!("Error when sending request state sync e={};", e);
        }
    }

    /// Starts or stops the host sending its output level to this remote
    /// handle, to be read from `level_meter`. Does nothing on the host's own
    /// handle, whose `level_meter` is the engine's.
    pub async fn stream_level(&self, enabled: bool) {
        if let Some(tx) = &self.level_stream_tx
            && tx.send(enabled).await.is_err()
        {
            log::debug!("Level stream request dropped: the connection is closed.");
        }
    }

    /// The host's state as it is now, for the host's own UI (a remote's
    /// comes through the events, see [`Self::request_resync`]).
    ///
    /// `events` is the subscription the state is to be followed by: what it
    /// holds by the time the state is read is dropped, as the state has it.
    pub async fn get_full_state(
        &self,
        events: &mut broadcast::Receiver<BackendEvent>,
    ) -> Result<FullShowState, StateRequestError> {
        let Some(state_rx) = &self.state_rx else {
            return Err(StateRequestError::NotLocal);
        };
        Ok(read_full_state(&self.model_handle, state_rx, events).await)
    }

    /// Where the active cues are, for the host's own UI, with the events to
    /// apply before it. `None` when events were dropped.
    pub fn read_sync(
        &self,
        events: &mut broadcast::Receiver<BackendEvent>,
    ) -> Result<Option<(Vec<BackendEvent>, SyncData)>, StateRequestError> {
        let Some(state_rx) = &self.state_rx else {
            return Err(StateRequestError::NotLocal);
        };
        Ok(read_active_cues(state_rx, events).map(|(pending, cues)| {
            let data = SyncData {
                latency: std::time::Duration::ZERO,
                cues,
            };
            (pending, data)
        }))
    }

    /// Asks the host for its state again, after events were dropped on the
    /// way here. It does not wait for the answer: that comes among the
    /// events as `ClientEvent::Snapshot`, in the order the host sent it
    /// (one request at a time). Does nothing on the host's own handle.
    pub async fn request_resync(&self) {
        if let Some(tx) = &self.request_resync_tx
            && tx.send(()).await.is_err()
        {
            log::debug!("Resync request dropped: the connection is closed.");
        }
    }
}

/// How many events the broadcast to the clients keeps for one that is slow
/// to take them; a client that falls further behind is disconnected (and
/// connects again, to a fresh state).
#[cfg(feature = "backend")]
const EVENT_CHANNEL_CAPACITY: usize = 256;

#[cfg(feature = "backend")]
type BackendHandles = (
    BackendHandle,
    watch::Receiver<ShowState>,
    broadcast::Sender<BackendEvent>,
    broadcast::Receiver<BackendEvent>,
);

#[cfg(feature = "backend")]
pub fn start_backend(
    settings_rx: watch::Receiver<BackendSettings>,
    enable_metering: bool,
) -> Result<BackendHandles, anyhow::Error> {
    let (executor_command_tx, executor_command_rx) = mpsc::channel::<ExecutorCommand>(32);
    let (audio_tx, audio_rx) = mpsc::channel::<AudioCommand>(32);
    let (wait_tx, wait_rx) = mpsc::channel::<WaitCommand>(32);
    let (executor_event_tx, executor_event_rx) = mpsc::channel::<ExecutorEvent>(32);
    let (engine_event_tx, engine_event_rx) = mpsc::channel::<EngineEvent>(32);
    let (state_tx, state_rx) = watch::channel::<ShowState>(ShowState::new());
    let (event_tx, event_rx) = broadcast::channel::<BackendEvent>(EVENT_CHANNEL_CAPACITY);

    let (model_manager, model_handle) =
        ShowModelManager::new(event_tx.clone(), settings_rx.clone());
    let (controller, controller_handle) = CueController::new(
        model_handle.clone(),
        executor_command_tx,
        executor_event_rx,
        state_tx,
        event_tx.clone(),
    );

    let executor = Executor::new(
        model_handle.clone(),
        executor_command_rx,
        audio_tx,
        wait_tx,
        executor_event_tx,
        engine_event_rx,
    );

    let (audio_engine, level_meter) = if enable_metering {
        let (engine, shared_level) = AudioEngine::new_with_level_meter(
            audio_rx,
            engine_event_tx.clone(),
            settings_rx,
            ShowAudioSettings::default(),
        )?;
        (engine, Some(shared_level))
    } else {
        let engine = AudioEngine::new(
            audio_rx,
            engine_event_tx.clone(),
            settings_rx,
            ShowAudioSettings::default(),
        )?;
        (engine, None)
    };
    let wait_engine = WaitEngine::new(wait_rx, engine_event_tx);

    let (asset_processor, asset_processor_handle) =
        AssetProcessor::new(model_handle.clone(), event_tx.clone());

    tokio::spawn(model_manager.run());
    tokio::spawn(controller.run());
    tokio::spawn(executor.run());
    tokio::spawn(audio_engine.run());
    tokio::spawn(wait_engine.run());
    tokio::spawn(asset_processor.run());

    Ok((
        BackendHandle {
            model_handle,
            asset_processor_handle,
            controller_handle,
            level_meter,
            request_state_sync_tx: None,
            state_rx: Some(state_rx.clone()),
            request_resync_tx: None,
            level_stream_tx: None,
        },
        state_rx,
        event_tx,
        event_rx,
    ))
}

/// The show as it is now, for a subscriber that follows it by events.
///
/// What the subscriber is sent after this is the events that come after it,
/// and none that this already holds: the locks the model is changed under are
/// taken first, so a change that is under way is finished, and its event is
/// out (the model's events are sent before its locks are let go); the
/// playback state is read by [`read_playback_state`].
///
/// What an event has that the state does not (the cursor moving on, an error
/// shown, the failure of an operation) is not kept when the event is dropped:
/// it is lost as it is when events are skipped, and the subscriber is told
/// that it has been brought up to date again.
#[cfg(feature = "backend")]
pub(crate) async fn read_full_state(
    model_handle: &ShowModelHandle,
    state_rx: &watch::Receiver<ShowState>,
    events: &mut broadcast::Receiver<BackendEvent>,
) -> FullShowState {
    // The order of the locks everywhere in the manager: the project status,
    // then the model; the playback state last.
    let project_status = model_handle.get_project_state().await;
    let show_model = model_handle.read().await;

    let show_state = read_playback_state(state_rx, events);

    FullShowState {
        project_status: project_status.clone(),
        show_model: show_model.clone(),
        show_state,
    }
}

/// The active cues, with the events sent before they were read.
/// `None` when events were dropped.
#[cfg(feature = "backend")]
pub(crate) fn read_active_cues(
    state_rx: &watch::Receiver<ShowState>,
    events: &mut broadcast::Receiver<BackendEvent>,
) -> Option<(Vec<BackendEvent>, Vec<ActiveCue>)> {
    let state = state_rx.borrow();
    let mut pending = Vec::new();
    for _ in 0..events.len() {
        match events.try_recv() {
            Ok(event) => pending.push(event),
            Err(broadcast::error::TryRecvError::Lagged(_)) => return None,
            Err(_) => break,
        }
    }
    Some((pending, state.active_cues.values().cloned().collect()))
}

/// The playback state, with what `events` has gathered up to it dropped, as
/// the state has it.
///
/// The controller changes the state and sends its event while holding the
/// state's write lock ([`controller::publish`]), so holding the read lock
/// here leaves no event that the state has and `events` has not yet.
#[cfg(feature = "backend")]
pub(crate) fn read_playback_state(
    state_rx: &watch::Receiver<ShowState>,
    events: &mut broadcast::Receiver<BackendEvent>,
) -> ShowState {
    let state = state_rx.borrow();
    while let Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) = events.try_recv() {}
    state.clone()
}

#[cfg(all(test, feature = "backend"))]
mod tests {
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };

    use uuid::Uuid;

    use super::*;
    use crate::{
        controller::{
            publish,
            state::{ActiveCue, PlaybackStatus, StateParam},
        },
        event::CueStatusEventParam,
    };

    fn state_at(cue_id: Uuid, position: Duration) -> ShowState {
        let mut state = ShowState::new();
        state.active_cues.insert(
            cue_id,
            ActiveCue {
                cue_id,
                position,
                duration: Duration::from_secs(1000000000),
                status: PlaybackStatus::Paused,
                params: StateParam::None,
            },
        );
        state
    }

    #[test]
    fn a_read_state_is_not_followed_by_the_events_it_has() {
        const COUNT: u64 = 20_000;
        let cue_id = Uuid::new_v4();
        let (state_tx, state_rx) = watch::channel(ShowState::new());
        let (event_tx, mut events) = broadcast::channel::<BackendEvent>(COUNT as usize);
        let done = AtomicBool::new(false);
        let first_read = AtomicBool::new(false);

        std::thread::scope(|scope| {
            scope.spawn(|| {
                // The writer cannot be done before the first read.
                while !first_read.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
                for position in 1..=COUNT {
                    let position = Duration::from_secs(position);
                    publish(
                        &state_tx,
                        &event_tx,
                        Some(state_at(cue_id, position)),
                        Some(BackendEvent::CueStatus(CueStatusEventParam::Paused {
                            cue_id,
                            position,
                        })),
                    );
                }
                done.store(true, Ordering::Release);
            });

            loop {
                let state = read_playback_state(&state_rx, &mut events);
                let read = state
                    .active_cues
                    .get(&cue_id)
                    .map_or(Duration::ZERO, |cue| cue.position);
                if let Ok(BackendEvent::CueStatus(CueStatusEventParam::Paused {
                    position, ..
                })) = events.try_recv()
                {
                    assert!(
                        position > read,
                        "event {} follows state {}",
                        position.as_secs_f64(),
                        read.as_secs_f64()
                    );
                }
                first_read.store(true, Ordering::Release);
                if done.load(Ordering::Acquire) {
                    break;
                }
            }
        });

        let state = read_playback_state(&state_rx, &mut events);
        assert_eq!(
            state.active_cues[&cue_id].position,
            Duration::from_secs(COUNT)
        );
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_read_state_drops_the_events_it_has() {
        let cue_id = Uuid::new_v4();
        let (_state_tx, state_rx) = watch::channel(ShowState::new());
        let (event_tx, mut events) = broadcast::channel::<BackendEvent>(8);
        event_tx
            .send(BackendEvent::CueStatus(CueStatusEventParam::Resumed {
                cue_id,
            }))
            .unwrap();
        event_tx
            .send(BackendEvent::AssetResult {
                path: "a.wav".into(),
                result: Err("failed".into()),
            })
            .unwrap();

        read_playback_state(&state_rx, &mut events);

        assert!(events.try_recv().is_err());
    }
}
