// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::ops::Deref;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

use futures_util::{SinkExt, TryStreamExt};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use tokio::sync::{RwLock, broadcast, mpsc, oneshot, watch};
use tokio_tungstenite::{connect_async, tungstenite::Message};

use super::{FileListHandle, ServiceEntry};
use crate::api::{WsCommand, WsError, WsFeedback};
use crate::{
    BackendHandle, FullShowState,
    api::{
        Permissions,
        auth::{generate_authentication_string, generate_secret},
    },
    asset_processor::{AssetProcessorCommand, AssetProcessorHandle},
    controller::{ControllerCommand, CueControllerHandle},
    engine::audio_engine::level_meter::SharedLevel,
    event::{BackendError, BackendEvent},
    manager::{ModelCommand, ShowModelHandle, project::ProjectStatus},
    model::ShowModel,
};

type ConnectionHandles = (
    BackendHandle,
    broadcast::Receiver<BackendEvent>,
    FileListHandle,
    mpsc::Sender<()>,
    Permissions,
    FullShowState,
);

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("Connection timed out while connecting to {address}")]
    ConnectTimeout { address: String },

    #[error("WebSocket transport error: {0}")]
    Transport(#[from] tokio_tungstenite::tungstenite::Error),

    #[error("Authentication timed out with {address}")]
    AuthTimeout { address: String },

    #[error("Authentication rejected: {0}")]
    AuthRejected(#[from] WsError),

    #[error("Connection closed unexpectedly during authentication")]
    DisconnectedDuringAuth,

    #[error("The host did not send its state within the time allowed ({address})")]
    StateTimeout { address: String },

    #[error("Connection closed before the host sent its state")]
    DisconnectedBeforeState,

    #[error("Protocol error during handshake: {reason}")]
    Protocol {
        reason: String,
        #[source]
        source: Option<serde_json::Error>,
    },
}

impl ConnectError {
    fn protocol(reason: impl Into<String>) -> Self {
        Self::Protocol {
            reason: reason.into(),
            source: None,
        }
    }

    fn parse(err: serde_json::Error) -> Self {
        Self::Protocol {
            reason: "Failed to parse handshake message".to_string(),
            source: Some(err),
        }
    }
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(25);
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait for the host's full state once connected.
pub const FULL_STATE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the host may stay silent before the connection is taken for
/// lost. The UI asks for a sync every 5 or 10 seconds, and the host's
/// answer is a frame, as are its pings.
const IDLE_TIMEOUT: Duration = Duration::from_secs(25);
/// How often the silence is looked at.
const IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(5);

pub async fn create_remote_backend(
    address: String,
    password: Option<String>,
) -> Result<ConnectionHandles, ConnectError> {
    let model = Arc::new(RwLock::new(ShowModel::default()));
    let project_status = Arc::new(RwLock::new(ProjectStatus::Unsaved));
    let (event_tx, event_rx) = broadcast::channel::<BackendEvent>(32);
    let (model_tx, mut model_rx) = mpsc::channel::<ModelCommand>(32);
    let (controller_tx, mut controller_rx) = mpsc::channel::<ControllerCommand>(32);
    let (asset_tx, mut asset_rx) = mpsc::channel::<AssetProcessorCommand>(32);

    let (asset_list_tx, asset_list_rx) = watch::channel(Vec::new());
    let (asset_list_command_tx, mut asset_list_command_rx) = mpsc::channel(8);
    let asset_list_handle = FileListHandle::new(asset_list_rx, asset_list_command_tx);

    let (request_state_sync_tx, mut request_state_sync_rx) = mpsc::channel(8);
    let (request_full_state_tx, mut request_full_state_rx) =
        mpsc::channel::<oneshot::Sender<FullShowState>>(8);

    let mut full_state_responders: std::collections::VecDeque<oneshot::Sender<FullShowState>> =
        std::collections::VecDeque::new();

    let (shutdown_tx, mut shutdown_rx) = mpsc::channel(1);

    // The host's output level, as it arrives, for the UI to read like the
    // host reads the engine's.
    let level = SharedLevel::default();
    let level_clone = level.clone();
    let (level_stream_tx, mut level_stream_rx) = mpsc::channel::<bool>(4);
    let mut level_seen = false;

    let model_clone = model.clone();
    let project_status_clone = project_status.clone();

    // This server not supports TLS. Use proxy to support secure connection.
    let (mut websocket, _) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        connect_async(format!("ws://{}/ws", address)),
    )
    .await
    .map_err(|_| ConnectError::ConnectTimeout {
        address: address.clone(),
    })??;

    let permission = tokio::time::timeout(AUTH_TIMEOUT, async {
        loop {
            let message = websocket
                .try_next()
                .await?
                .ok_or(ConnectError::DisconnectedDuringAuth)?;
            match &message {
                Message::Text(text) => {
                    if let WsFeedback::Hello { auth } =
                        serde_json::from_str::<WsFeedback>(text).map_err(ConnectError::parse)?
                    {
                        let response: Option<String> = if let Some(pass) = &password {
                            let secret = generate_secret(pass, &auth.salt);
                            Some(generate_authentication_string(&secret, &auth.challenge))
                        } else {
                            None
                        };
                        let payload = serde_json::to_string(&WsCommand::Authenticate { response })
                            .map_err(ConnectError::parse)?;
                        websocket.send(Message::Text(payload.into())).await?;
                        break;
                    }
                }
                Message::Close { .. } => return Err(ConnectError::DisconnectedDuringAuth),
                Message::Ping(_) | Message::Pong(_) => {}
                _ => return Err(ConnectError::protocol("Unexpected binary/frame message")),
            }
        }

        loop {
            let message = websocket
                .try_next()
                .await?
                .ok_or(ConnectError::DisconnectedDuringAuth)?;
            match &message {
                Message::Text(text) => {
                    match serde_json::from_str::<WsFeedback>(text).map_err(ConnectError::parse)? {
                        WsFeedback::Authenticated { perm } => {
                            return Ok(perm);
                        }
                        WsFeedback::Error(error) => {
                            return Err(ConnectError::AuthRejected(error));
                        }
                        _ => return Err(ConnectError::protocol("Expected Authenticated message")),
                    }
                }
                Message::Close { .. } => return Err(ConnectError::DisconnectedDuringAuth),
                Message::Ping(_) | Message::Pong(_) => {}
                _ => return Err(ConnectError::protocol("Unexpected binary/frame message")),
            }
        }
    })
    .await
    .map_err(|_| ConnectError::AuthTimeout {
        address: address.clone(),
    })??;

    // The host sends its state without being asked, right after
    // authenticating, to a connection that may read it. This waits for it
    // in the usual place, so the first frame is handled like any other.
    // A connection that may not read has none to wait for, and can still
    // send commands.
    let (first_state_tx, first_state_rx) = oneshot::channel::<FullShowState>();
    full_state_responders.push_back(first_state_tx);

    tokio::spawn(async move {
        // When the last frame of any kind came from the host.
        let mut last_received = std::time::Instant::now();
        let mut idle_check = tokio::time::interval(IDLE_CHECK_INTERVAL);
        idle_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                _ = idle_check.tick() => {
                    if last_received.elapsed() > IDLE_TIMEOUT {
                        log::info!("The host has been silent too long; the connection is taken for lost.");
                        break;
                    }
                }
                websock_result = websocket.try_next() => {
                    let message = match websock_result {
                        Ok(Some(message)) => {
                            last_received = std::time::Instant::now();
                            message
                        }
                        Ok(None) => {
                            log::info!("WebSocket client disconnected.");
                            break;
                        },
                        Err(e) => {
                            log::info!("WebSocket client disconnected: {}", e);
                            break;
                        }
                    };
                    match message {
                        Message::Text(text) => {
                            if let Ok(ws_message) = serde_json::from_str::<WsFeedback>(&text) {
                                match ws_message {
                                    WsFeedback::Event(ui_event) => {
                                        match ui_event.deref() {
                                            BackendEvent::ShowModelLoaded { model, project_type, path } => {
                                                {
                                                    let mut model_lock = model_clone.write().await;
                                                    *model_lock = model.clone();
                                                }
                                                {
                                                    let mut project_status = project_status_clone.write().await;
                                                    *project_status = ProjectStatus::Saved{
                                                        project_type: *project_type,
                                                        path: path.clone(),
                                                    };
                                                }
                                            }
                                            BackendEvent::ShowModelSaved {project_type, path} => {
                                                {
                                                    let mut project_status = project_status_clone.write().await;
                                                    *project_status = ProjectStatus::Saved{
                                                        project_type: *project_type,
                                                        path: path.clone(),
                                                    };
                                                }
                                            }
                                            BackendEvent::ShowModelReset { model } => {
                                                {
                                                    let mut model_lock = model_clone.write().await;
                                                    *model_lock = model.clone();
                                                }
                                                {
                                                    let mut project_status = project_status_clone.write().await;
                                                    *project_status = ProjectStatus::Unsaved;
                                                }
                                            }
                                            BackendEvent::CueListUpdated { cue_list } => {
                                                {
                                                    let mut model_lock = model_clone.write().await;
                                                    model_lock.cue_list = cue_list.clone();
                                                }
                                            }
                                            BackendEvent::ModelNameUpdated { new_name } => {
                                                {
                                                    let mut model_lock = model_clone.write().await;
                                                    model_lock.name = new_name.clone();
                                                }
                                            }
                                            BackendEvent::SettingsUpdated { new_settings } => {
                                                {
                                                    let mut model_lock = model_clone.write().await;
                                                    model_lock.settings = new_settings.deref().clone();
                                                }
                                            }
                                            _ => {}
                                        }
                                        // No receiver is normal: the UI subscribes only
                                        // after it has connected. It must not end the
                                        // connection.
                                        if event_tx.send(*ui_event).is_err() {
                                            log::trace!("No one is listening to backend events.");
                                        }
                                    },
                                    WsFeedback::AssetList(file_list) => {
                                        if asset_list_tx.send(file_list).is_err() {
                                            log::error!("Failed to send asset list to channel.");
                                        }
                                    }
                                    WsFeedback::FullShowState(full_state) => {
                                        while let Some(responder) = full_state_responders.pop_front() {
                                            // Do not log an error if the item has already been dropped (e.g., due to a timeout).
                                            let _ = responder.send((*full_state).clone());
                                        }

                                        {
                                            let mut show_model = model_clone.write().await;
                                            *show_model = full_state.show_model;
                                        }
                                        {
                                            let mut project_status = project_status_clone.write().await;
                                            *project_status = full_state.project_status;
                                        }
                                    }
                                    WsFeedback::Error(error) => {
                                        match error {
                                            WsError::AuthenticationFailed => {
                                                let _ = event_tx.send(BackendEvent::OperationFailed {
                                                    error: BackendError::Custom {
                                                        id: 1,
                                                        message: "Authentication Failed".to_string(),
                                                    }
                                                });
                                            },
                                            WsError::AuthenticationRateLimitExceeded => {
                                                let _ = event_tx.send(BackendEvent::OperationFailed {
                                                    error: BackendError::Custom {
                                                        id: 2,
                                                        message: "Authentication rate limit exceeded".to_string(),
                                                    }
                                                });
                                            },
                                            WsError::PermissionDenied => {
                                                let _ = event_tx.send(BackendEvent::OperationFailed {
                                                    error: BackendError::Custom {
                                                        id: 3,
                                                        message: "Permission denied.".to_string(),
                                                    }
                                                });
                                            },
                                        }
                                    }
                                    WsFeedback::Level { left, right } => {
                                        if !std::mem::replace(&mut level_seen, true) {
                                            log::info!("Receiving the host's output level.");
                                        }
                                        level_clone.set(left, right);
                                    }
                                    WsFeedback::Hello { .. } => {},
                                    WsFeedback::Authenticated { .. } => {},
                                }
                            } else {
                                log::error!("Invalid command received.")
                            }
                        }
                        Message::Close{ .. } => {
                            log::info!("WebSocket server sent close message.");
                            break;
                        }
                        Message::Ping(bytes) if websocket.send(Message::Pong(bytes.clone())).await.is_err() => {
                            log::info!("WebSocket client disconnected (send error).");
                            break;
                        }
                        _ => {}
                    }
                }
                Some(model_command) = model_rx.recv() => {
                    let api_command = WsCommand::Model(Box::new(model_command));
                    if let Ok(payload) = serde_json::to_string(&api_command)
                    && websocket.send(Message::Text(payload.into())).await.is_err() {
                        log::info!("WebSocket client disconnected (send error).");
                        break;
                    }
                }
                Some(controller_command) = controller_rx.recv() => {
                    let api_command = WsCommand::Control(controller_command);
                    if let Ok(payload) = serde_json::to_string(&api_command)
                    && websocket.send(Message::Text(payload.into())).await.is_err() {
                        log::info!("WebSocket client disconnected (send error).");
                        break;
                    }
                }
                Some(asset_processor_command) = asset_rx.recv() => {
                    let api_command = WsCommand::AssetProcessor(asset_processor_command);
                    if let Ok(payload) = serde_json::to_string(&api_command)
                    && websocket.send(Message::Text(payload.into())).await.is_err() {
                        log::info!("WebSocket client disconnected (send error).");
                        break;
                    }
                }
                Some(_) = asset_list_command_rx.recv() => {
                    if let Ok(payload) = serde_json::to_string(&WsCommand::RequestAssetList) && websocket.send(Message::Text(payload.into())).await.is_err() {
                        log::info!("WebSocket client disconnected (send error).");
                        break;
                    }
                }
                Some(_) = request_state_sync_rx.recv() => {
                    if let Ok(payload) = serde_json::to_string(&WsCommand::RequestSyncState) && websocket.send(Message::Text(payload.into())).await.is_err() {
                        log::info!("WebSocket client disconnected (send error).");
                        break;
                    }
                }
                Some(responder) = request_full_state_rx.recv() => {
                    if !responder.is_closed() {
                        full_state_responders.push_back(responder);
                        if let Ok(payload) = serde_json::to_string(&WsCommand::RequestFullShowState)
                            && websocket.send(Message::Text(payload.into())).await.is_err()
                        {
                            log::info!("WebSocket client disconnected (send error).");
                            break;
                        }
                    }
                }
                Some(enabled) = level_stream_rx.recv() => {
                    log::info!("Asking the host to {} its output level.", if enabled { "send" } else { "stop sending" });
                    if let Ok(payload) = serde_json::to_string(&WsCommand::SubscribeLevel { enabled })
                    && websocket.send(Message::Text(payload.into())).await.is_err() {
                        log::info!("WebSocket client disconnected (send error).");
                        break;
                    }
                }
                _ = shutdown_rx.recv() => {
                    if let Err(e) = websocket.send(Message::Close(None)).await {
                        log::warn!("Failed to send Close message to client: {}", e);
                    }
                    break;
                }
            }
        }
    });

    let full_state = if permission.contains(Permissions::READ) {
        let state = match tokio::time::timeout(FULL_STATE_TIMEOUT, first_state_rx).await {
            Ok(Ok(state)) => state,
            Ok(Err(_)) => return Err(ConnectError::DisconnectedBeforeState),
            Err(_) => {
                // Ends the connection that was made.
                let _ = shutdown_tx.try_send(());
                return Err(ConnectError::StateTimeout { address });
            }
        };
        // The state is as it was when the host made it. Where the cues are
        // now follows from the sync the host answers this with.
        let _ = request_state_sync_tx.try_send(());
        state
    } else {
        FullShowState::empty()
    };

    Ok((
        BackendHandle {
            model_handle: ShowModelHandle::new(
                model,
                model_tx,
                project_status,
                Arc::new(AtomicBool::new(false)), // Behave as saved in client
            ),
            asset_processor_handle: AssetProcessorHandle {
                command_tx: asset_tx,
            },
            controller_handle: CueControllerHandle {
                command_tx: controller_tx,
            },
            level_meter: Some(level),
            request_state_sync_tx,
            request_full_state_tx,
            level_stream_tx: Some(level_stream_tx),
        },
        event_rx,
        asset_list_handle,
        shutdown_tx,
        permission,
        full_state,
    ))
}

pub fn start_discovery() -> anyhow::Result<watch::Receiver<Vec<ServiceEntry>>> {
    let (services_tx, services_rx) = watch::channel(Vec::new());
    let service_type = "_sbsp._tcp.local.";
    let mdns = match ServiceDaemon::new() {
        Ok(mdns) => mdns,
        Err(e) => {
            anyhow::bail!("Failed to initialize mdns deamon: {}", e);
        }
    };
    let receiver = match mdns.browse(service_type) {
        Ok(receiver) => receiver,
        Err(e) => {
            anyhow::bail!("Failed to start mdns discovery: {}", e);
        }
    };
    tokio::spawn(async move {
        loop {
            tokio::select! {
                recv_result = receiver.recv_async() => {
                    let event = match recv_result {
                        Ok(event) => event,
                        Err(e) => {
                            log::error!("Failed to receive mdns browser results: {}", e);
                            break;
                        },
                    };
                    match event {
                        ServiceEvent::ServiceResolved(resolved) => {
                            let fullname: String = resolved.get_fullname().into();
                            let mut server_name = fullname.replace(service_type, "");
                            server_name.pop();
                            let entry = ServiceEntry {
                                fullname,
                                server_name,
                                host: resolved.get_hostname().into(),
                                port: resolved.get_port(),
                            };
                            services_tx.send_modify(|services| {
                                if !services.contains(&entry) {
                                    services.push(entry);
                                }
                            });
                        }
                        ServiceEvent::ServiceRemoved(_, fullname) => {
                            services_tx.send_modify(|services| {
                                services.retain(|sv| sv.fullname != fullname);
                            });
                        }
                        _ => {}
                    }
                },
                _ = services_tx.closed() => break,
            }
        }
        while let Err(mdns_sd::Error::Again) = mdns.shutdown() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    });
    Ok(services_rx)
}
