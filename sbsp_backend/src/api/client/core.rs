// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;

use futures_util::{SinkExt, TryStreamExt};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::{connect_async, tungstenite::Message};

use super::{ClientEvent, FileListHandle, ServiceEntry};
use crate::api::{
    WsCommand, WsError, WsFeedback,
    session::{Handshake, HandshakeError, HandshakeStep, Received, Session},
};
use crate::{
    BackendHandle, FullShowState,
    api::Permissions,
    asset_processor::{AssetProcessorCommand, AssetProcessorHandle},
    controller::{ControllerCommand, CueControllerHandle},
    engine::audio_engine::level_meter::SharedLevel,
    live::Timestamp,
    manager::{ModelCommand, ShowModelHandle},
};

type ConnectionHandles = (
    BackendHandle,
    broadcast::Receiver<ClientEvent>,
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

impl From<HandshakeError> for ConnectError {
    fn from(error: HandshakeError) -> Self {
        match error {
            HandshakeError::Rejected(error) => Self::AuthRejected(error),
            HandshakeError::Unexpected(reason) => Self::protocol(reason),
        }
    }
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
/// How long a requested snapshot may take. A host that is there and does not
/// answer is not following the protocol, and the connection is ended (to be
/// made again) rather than waited on.
const RESYNC_TIMEOUT: Duration = Duration::from_secs(30);
/// How often the silence is looked at.
const IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// How long one frame may take to go out. A host that stops reading leaves
/// a send pending, and while it is, the loop looks at neither the silence
/// nor the shutdown request; this keeps that short next to the idle
/// timeout.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// Sends one frame within [`SEND_TIMEOUT`]. `false`: it did not go out, and
/// the connection is to be ended (a send cut short leaves the socket
/// half-written, so it is not used again).
async fn send_frame<S>(websocket: &mut S, message: Message) -> bool
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    match tokio::time::timeout(SEND_TIMEOUT, websocket.send(message)).await {
        Ok(Ok(())) => true,
        Ok(Err(e)) => {
            log::info!("WebSocket client disconnected (send error): {e}");
            false
        }
        Err(_) => {
            log::info!(
                "A send did not complete within {SEND_TIMEOUT:?}; the connection is taken for lost."
            );
            false
        }
    }
}

/// Encodes a command and sends it as [`send_frame`] does. A command that
/// cannot be encoded is dropped, and the connection goes on.
async fn send_command<S>(websocket: &mut S, command: &WsCommand) -> bool
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    match serde_json::to_string(command) {
        Ok(payload) => send_frame(websocket, Message::Text(payload.into())).await,
        Err(e) => {
            log::error!("Failed to encode a command: {e}");
            true
        }
    }
}

pub async fn create_remote_backend(
    address: String,
    password: Option<String>,
) -> Result<ConnectionHandles, ConnectError> {
    let (event_tx, event_rx) = broadcast::channel::<ClientEvent>(32);
    let (model_tx, mut model_rx) = mpsc::channel::<ModelCommand>(32);
    let (controller_tx, mut controller_rx) = mpsc::channel::<ControllerCommand>(32);
    let (asset_tx, mut asset_rx) = mpsc::channel::<AssetProcessorCommand>(32);

    let (asset_list_tx, asset_list_rx) = watch::channel(Vec::new());
    let (asset_list_command_tx, mut asset_list_command_rx) = mpsc::channel(8);
    let asset_list_handle = FileListHandle::new(asset_list_rx, asset_list_command_tx);

    let (request_state_sync_tx, mut request_state_sync_rx) = mpsc::channel(8);
    let (request_resync_tx, mut request_resync_rx) = mpsc::channel::<()>(2);

    let (shutdown_tx, mut shutdown_rx) = mpsc::channel(1);

    // The host's output level, as it arrives, for the UI to read like the
    // host reads the engine's.
    let level = SharedLevel::default();
    let level_clone = level.clone();
    let (level_stream_tx, mut level_stream_rx) = mpsc::channel::<bool>(4);
    let mut level_seen = false;

    // This server not supports TLS. Use proxy to support secure connection.
    let (mut websocket, _) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        connect_async(format!("ws://{}/ws", address)),
    )
    .await
    .map_err(|_| ConnectError::ConnectTimeout {
        address: address.clone(),
    })??;

    let mut handshake = Handshake::new(password);
    let permission = tokio::time::timeout(AUTH_TIMEOUT, async {
        loop {
            let message = websocket
                .try_next()
                .await?
                .ok_or(ConnectError::DisconnectedDuringAuth)?;
            match &message {
                Message::Text(text) => {
                    let feedback =
                        serde_json::from_str::<WsFeedback>(text).map_err(ConnectError::parse)?;
                    match handshake.on_feedback(feedback)? {
                        HandshakeStep::Wait => {}
                        HandshakeStep::Send(command) => {
                            let payload =
                                serde_json::to_string(&command).map_err(ConnectError::parse)?;
                            websocket.send(Message::Text(payload.into())).await?;
                        }
                        HandshakeStep::Done(permission) => return Ok(permission),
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

    let clock_origin = std::time::Instant::now();
    let now = move || Timestamp::from_duration(clock_origin.elapsed());
    let mut session = Session::new(permission, now());

    // The host sends its state without being asked, right after
    // authenticating, to a connection that may read it, and nothing before
    // it. A connection that may not read has none to wait for, and can
    // still send commands.
    let full_state = if session.expects_state() {
        let state = tokio::time::timeout(FULL_STATE_TIMEOUT, async {
            loop {
                let message = websocket
                    .try_next()
                    .await?
                    .ok_or(ConnectError::DisconnectedBeforeState)?;
                session.received(now());
                match message {
                    Message::Text(text) => {
                        let feedback = serde_json::from_str::<WsFeedback>(&text)
                            .map_err(ConnectError::parse)?;
                        if let Some(Received::FullState(state)) =
                            session.on_feedback(feedback, now())
                        {
                            return Ok(*state);
                        }
                    }
                    Message::Close { .. } => return Err(ConnectError::DisconnectedBeforeState),
                    _ => {}
                }
            }
        })
        .await
        .map_err(|_| ConnectError::StateTimeout {
            address: address.clone(),
        })??;
        // The state is as it was when the host made it. Where the cues are
        // now follows from the sync the host answers this with.
        for command in session.initial_commands() {
            if !send_command(&mut websocket, &command).await {
                return Err(ConnectError::DisconnectedBeforeState);
            }
        }
        state
    } else {
        FullShowState::empty()
    };

    tokio::spawn(async move {
        // Since when a requested snapshot has been awaited.
        let mut resync_since: Option<std::time::Instant> = None;
        let mut idle_check = tokio::time::interval(IDLE_CHECK_INTERVAL);
        idle_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                _ = idle_check.tick() => {
                    if session.is_idle(now()) {
                        log::info!("The host has been silent too long; the connection is taken for lost.");
                        break;
                    }
                    if resync_since.is_some_and(|since| since.elapsed() > RESYNC_TIMEOUT) {
                        log::warn!("The host did not answer the request for its state; the connection is taken for lost.");
                        break;
                    }
                }
                websock_result = websocket.try_next() => {
                    let message = match websock_result {
                        Ok(Some(message)) => {
                            // Any frame, a ping too, shows the host is there.
                            session.received(now());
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
                            let Ok(ws_message) = serde_json::from_str::<WsFeedback>(&text) else {
                                log::error!("Invalid command received.");
                                continue;
                            };
                            match session.on_feedback(ws_message, now()) {
                                Some(Received::Event(ui_event)) => {
                                    // No receiver is normal: the UI subscribes only
                                    // after it has connected. It must not end the
                                    // connection.
                                    if event_tx.send(ClientEvent::Event(*ui_event)).is_err() {
                                        log::trace!("No one is listening to backend events.");
                                    }
                                }
                                Some(Received::AssetList(file_list)) => {
                                    if asset_list_tx.send(file_list).is_err() {
                                        log::error!("Failed to send asset list to channel.");
                                    }
                                }
                                Some(Received::FullState(full_state)) => {
                                    resync_since = None;
                                    if event_tx.send(ClientEvent::Snapshot(full_state)).is_err() {
                                        log::trace!("No one is listening to backend events.");
                                    }
                                }
                                Some(Received::Level { left, right }) => {
                                    if !std::mem::replace(&mut level_seen, true) {
                                        log::info!("Receiving the host's output level.");
                                    }
                                    level_clone.set(left, right);
                                }
                                None => {}
                            }
                        }
                        Message::Close{ .. } => {
                            log::info!("WebSocket server sent close message.");
                            break;
                        }
                        Message::Ping(bytes) => {
                            if !send_frame(&mut websocket, Message::Pong(bytes)).await {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                Some(model_command) = model_rx.recv() => {
                    let api_command = WsCommand::Model(Box::new(model_command));
                    if !send_command(&mut websocket, &api_command).await {
                        break;
                    }
                }
                Some(controller_command) = controller_rx.recv() => {
                    let api_command = WsCommand::Control(controller_command);
                    if !send_command(&mut websocket, &api_command).await {
                        break;
                    }
                }
                Some(asset_processor_command) = asset_rx.recv() => {
                    let api_command = WsCommand::AssetProcessor(asset_processor_command);
                    if !send_command(&mut websocket, &api_command).await {
                        break;
                    }
                }
                Some(_) = asset_list_command_rx.recv() => {
                    if !send_command(&mut websocket, &WsCommand::RequestAssetList).await {
                        break;
                    }
                }
                Some(_) = request_state_sync_rx.recv() => {
                    if !send_command(&mut websocket, &WsCommand::RequestSyncState).await {
                        break;
                    }
                }
                Some(_) = request_resync_rx.recv() => {
                    // One request at a time: the answer to the one on its way
                    // is as new as a second would get. Without `READ`, the host
                    // has no state to give.
                    if resync_since.is_none() && permission.contains(Permissions::READ) {
                        resync_since = Some(std::time::Instant::now());
                        if !send_command(&mut websocket, &WsCommand::RequestFullShowState).await {
                            break;
                        }
                    }
                }
                Some(enabled) = level_stream_rx.recv() => {
                    log::info!("Asking the host to {} its output level.", if enabled { "send" } else { "stop sending" });
                    if !send_command(&mut websocket, &WsCommand::SubscribeLevel { enabled }).await {
                        break;
                    }
                }
                _ = shutdown_rx.recv() => {
                    // Whether the Close goes out or not, this ends.
                    send_frame(&mut websocket, Message::Close(None)).await;
                    break;
                }
            }
        }
    });

    Ok((
        BackendHandle {
            // The show is not kept here: what the client follows of it is
            // its own (`LiveShowState`), made from the state and the events
            // this connection hands over.
            model_handle: ShowModelHandle::commands_only(model_tx),
            asset_processor_handle: AssetProcessorHandle {
                command_tx: asset_tx,
            },
            controller_handle: CueControllerHandle {
                command_tx: controller_tx,
            },
            level_meter: Some(level),
            request_state_sync_tx,
            request_full_state_tx: None,
            request_resync_tx: Some(request_resync_tx),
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
