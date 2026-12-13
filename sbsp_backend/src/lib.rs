// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use serde::{Deserialize, Serialize};
#[cfg(feature = "backend")]
use tokio::sync::{broadcast, mpsc, oneshot, watch};

#[cfg(feature = "backend")]
use crate::{
    asset_processor::{AssetProcessor, AssetProcessorHandle},
    controller::{CueController, CueControllerHandle},
    engine::{
        EngineEvent,
        audio_engine::{AudioCommand, AudioEngine, level_meter::SharedLevel},
        wait_engine::{WaitCommand, WaitEngine},
    },
    event::BackendEvent,
    executor::{Executor, ExecutorCommand, ExecutorEvent},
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
pub mod live;
pub mod manager;
pub mod model;

#[cfg(feature = "protocol")]
pub mod api;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FullShowState {
    pub project_status: ProjectStatus,
    pub show_model: ShowModel,
    pub show_state: ShowState,
}

impl FullShowState {
    /// What a connection that may not read the show starts from: nothing
    /// (the host sends it no state and no events).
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
    #[error("Backend connection is already closed")]
    Disconnected,
    #[error("Host did not respond within {0:?}")]
    Timeout(std::time::Duration),
}

#[cfg(feature = "backend")]
#[derive(Clone)]
pub struct BackendHandle {
    pub model_handle: ShowModelHandle,
    pub asset_processor_handle: AssetProcessorHandle,
    pub controller_handle: CueControllerHandle,
    pub level_meter: Option<SharedLevel>,
    request_state_sync_tx: mpsc::Sender<()>,
    request_full_state_tx: mpsc::Sender<oneshot::Sender<FullShowState>>,
    /// A remote's way to ask the host for its output level (which then
    /// arrives in `level_meter`). The host's own handle has none.
    level_stream_tx: Option<mpsc::Sender<bool>>,
}

#[cfg(feature = "backend")]
impl BackendHandle {
    pub async fn request_state_sync(&self) {
        if let Err(e) = self.request_state_sync_tx.send(()).await {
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

    /// Like [`Self::get_full_state`], but gives up when the answer has not
    /// come within `limit`, for a peer that stays connected and says nothing.
    pub async fn get_full_state_within(
        &self,
        limit: std::time::Duration,
    ) -> Result<FullShowState, StateRequestError> {
        tokio::time::timeout(limit, self.get_full_state())
            .await
            .map_err(|_| StateRequestError::Timeout(limit))?
    }

    pub async fn get_full_state(&self) -> Result<FullShowState, StateRequestError> {
        let (request_responder_tx, request_responder_rx) = oneshot::channel();
        self.request_full_state_tx
            .send(request_responder_tx)
            .await
            .map_err(|_| StateRequestError::Disconnected)?;
        request_responder_rx
            .await
            .map_err(|_| StateRequestError::Disconnected)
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

    let request_state_sync_tx = handle_state_sync(state_rx.clone(), event_tx.clone());

    let request_full_state_tx = handle_full_state(model_handle.clone(), state_rx.clone());

    Ok((
        BackendHandle {
            model_handle,
            asset_processor_handle,
            controller_handle,
            level_meter,
            request_state_sync_tx,
            request_full_state_tx,
            level_stream_tx: None,
        },
        state_rx,
        event_tx,
        event_rx,
    ))
}

#[cfg(feature = "backend")]
fn handle_state_sync(
    state_rx: watch::Receiver<ShowState>,
    event_tx: broadcast::Sender<BackendEvent>,
) -> mpsc::Sender<()> {
    let (sender, mut receiver) = mpsc::channel(8);

    tokio::spawn(async move {
        loop {
            if receiver.recv().await.is_some() {
                use crate::event::SyncData;

                let cues = state_rx.borrow().active_cues.values().cloned().collect();
                if let Err(e) =
                    event_tx.send(BackendEvent::SyncState(SyncData { latency: 0.0, cues }))
                {
                    log::trace!("No UI clients are listening to playback events. e={}", e);
                }
            } else {
                break;
            }
        }
    });

    sender
}

#[cfg(feature = "backend")]
fn handle_full_state(
    model_handle: ShowModelHandle,
    state_rx: watch::Receiver<ShowState>,
) -> mpsc::Sender<oneshot::Sender<FullShowState>> {
    let (request_full_state_tx, mut request_full_state_rx) =
        mpsc::channel::<oneshot::Sender<FullShowState>>(8);

    tokio::spawn(async move {
        while let Some(responder) = request_full_state_rx.recv().await {
            if responder
                .send(FullShowState {
                    project_status: model_handle.get_project_state().await.clone(),
                    show_model: model_handle.read().await.clone(),
                    show_state: state_rx.borrow().clone(),
                })
                .is_err()
            {
                log::error!("error on responding full show state.");
                break;
            }
        }
    });
    request_full_state_tx
}
