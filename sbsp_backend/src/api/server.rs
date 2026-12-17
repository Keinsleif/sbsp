// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Router,
    extract::{
        ConnectInfo, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::HeaderMap,
    response::IntoResponse,
    routing::get,
};
use gethostname::gethostname;
use mdns_sd::{ServiceDaemon, ServiceInfo};
use tokio::{
    sync::{Mutex, broadcast, watch},
    time::{MissedTickBehavior, interval},
};

use super::{WsCommand, WsFeedback};
use crate::{
    BackendHandle, FullShowState,
    api::{
        ApiServerOptions, AuthInfo, FileList, Permissions, WsError,
        auth::{check_authentication_string, generate_salt, generate_secret},
    },
    asset_processor::AssetProcessorCommand,
    controller::state::ShowState,
    event::{BackendEvent, SyncData},
    manager::{
        ModelCommand,
        project::{ProjectStatus, ProjectType},
    },
};

const SMOOTH_FACTOR: f64 = 0.2;

/// How long a client may stay silent (no frame at all, a Pong included)
/// before its connection is closed. The pings are 10 seconds apart, so this
/// is three of them. A client whose network went away without a word
/// would otherwise stay until a send fails.
const PEER_TIMEOUT: Duration = Duration::from_secs(30);

const MAX_ATTEMPTS: u32 = 5;
const WINDOW_DURATION: Duration = Duration::from_secs(60);

/// How often a client that asked for the output level is sent it (at most;
/// it is not sent while the output is silent).
const LEVEL_INTERVAL: Duration = Duration::from_millis(50);
/// Peaks at or below this are silence (the same threshold the host's own
/// meter uses).
const LEVEL_SILENCE: f32 = 0.001;

#[derive(Clone)]
struct ApiState {
    backend_handle: BackendHandle,
    state_rx: watch::Receiver<ShowState>,
    event_rx_factory: broadcast::Sender<BackendEvent>,
    shutdown_tx: broadcast::Sender<()>,
    secret_map: Vec<(Option<String>, Permissions)>,
    salt: String,
    rate_limit: Arc<Mutex<HashMap<String, AttemptInfo>>>,
    trust_ip_headers: bool,
}

#[derive(Clone)]
struct AttemptInfo {
    count: u32,
    window_start: Instant,
}

pub async fn start_apiserver_with<F>(
    backend_handle: BackendHandle,
    state_rx: watch::Receiver<ShowState>,
    event_tx: broadcast::Sender<BackendEvent>,
    options: ApiServerOptions,
    router_extender: F,
) -> anyhow::Result<broadcast::Sender<()>>
where
    F: FnOnce(Router) -> Router + Send + 'static,
{
    log::info!(
        "Starting server with port: {}, discovery: {:?}",
        options.port,
        options.discoverry
    );
    let (shutdown_tx, mut shutdown_rx) = broadcast::channel(1);
    let salt = generate_salt();

    let secret_map = {
        options
            .auth_map
            .into_iter()
            .map(|pi| {
                if !pi.password.is_empty() {
                    let secret = generate_secret(&pi.password, &salt);
                    (Some(secret), pi.permission)
                } else {
                    (None, pi.permission)
                }
            })
            .collect()
    };

    let state = ApiState {
        backend_handle,
        state_rx,
        event_rx_factory: event_tx,
        shutdown_tx: shutdown_tx.clone(),
        secret_map,
        salt,
        rate_limit: Arc::new(Mutex::new(HashMap::new())),
        trust_ip_headers: options.trust_ip_headers,
    };

    let mut app = Router::new()
        .route("/ws", get(websocket_handler))
        .with_state(state);

    app = router_extender(app);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", options.port)).await?;
    log::info!("ApiServer listening on 0.0.0.0:{}", options.port);

    if let Some(server_name) = options.discoverry {
        let mut shutdown_rx_clone = shutdown_tx.subscribe();
        let hostname = get_mdns_hostname()?;
        let mdns = ServiceDaemon::new()?;
        let properties: HashMap<String, String> = HashMap::new();
        let sv_info = ServiceInfo::new(
            "_sbsp._tcp.local.",
            &server_name,
            &hostname,
            "",
            options.port,
            properties,
        )
        .unwrap()
        .enable_addr_auto();
        let fullname = sv_info.get_fullname().to_string();
        mdns.register(sv_info).unwrap();

        tokio::spawn(async move {
            let _ = shutdown_rx_clone.recv().await;
            // Say goodbye first, so browsers drop this server now instead
            // of when its record expires.
            match mdns.unregister(&fullname) {
                Ok(status) => {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(1),
                        status.recv_async(),
                    )
                    .await;
                }
                Err(e) => log::warn!("Failed to unregister the mdns service: {e}"),
            }
            let mut result = mdns.shutdown();
            while let Err(mdns_sd::Error::Again) = result {
                result = mdns.shutdown();
            }
        });
    }
    // let shutdown_tx_clone = shutdown_tx.clone();
    tokio::spawn(
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = shutdown_rx.recv().await;
        })
        .into_future(),
    );
    Ok(shutdown_tx)
}

pub async fn start_apiserver(
    backend_handle: BackendHandle,
    state_rx: watch::Receiver<ShowState>,
    event_tx: broadcast::Sender<BackendEvent>,
    options: ApiServerOptions,
) -> anyhow::Result<broadcast::Sender<()>> {
    start_apiserver_with(backend_handle, state_rx, event_tx, options, |app| app).await
}

pub fn get_mdns_hostname() -> anyhow::Result<String> {
    let hostname_os = gethostname();
    let hostname_str = hostname_os
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("failed to get hostname."))?;

    Ok(normalize_hostname(hostname_str))
}

fn normalize_hostname(hostname_str: &str) -> String {
    let lower = hostname_str.to_lowercase();
    let base = lower
        .trim_end_matches('.')
        .strip_suffix(".local")
        .unwrap_or(lower.trim_end_matches('.'));
    format!("{}.local.", base)
}

async fn websocket_handler(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<ApiState>,
) -> impl IntoResponse {
    let client_ip = if state.trust_ip_headers {
        extract_client_ip(&headers).unwrap_or_else(|| addr.ip().to_string())
    } else {
        addr.ip().to_string()
    };

    ws.on_upgrade(move |socket| handle_socket(socket, state, client_ip))
}

fn extract_client_ip(headers: &HeaderMap) -> Option<String> {
    if let Some(xff) = headers.get("x-forwarded-for")
        && let Ok(xff_str) = xff.to_str()
        && let Some(last) = xff_str.rsplit(',').next()
        && let Ok(ip) = last.trim().parse::<std::net::IpAddr>()
    {
        return Some(ip.to_string());
    }

    if let Some(x_real_ip) = headers.get("x-real-ip")
        && let Ok(ip_str) = x_real_ip.to_str()
        && let Ok(ip) = ip_str.trim().parse::<std::net::IpAddr>()
    {
        return Some(ip.to_string());
    }

    None
}

/// The show as it is now, for a client that follows it by events.
///
/// What the client is sent after this is the events that come after it, and
/// none that this already holds: the locks the model is changed under are
/// taken first, so a change that is under way is finished, and its event is
/// out (the model's events are sent before its locks are let go); then what
/// the client's subscription has gathered up to here is dropped, since all
/// of it is in what is read next. (An event sent between this and the
/// reading of the playback state is let through; it is told again by the
/// next sync.)
async fn full_show_state(
    state: &ApiState,
    event_rx: &mut broadcast::Receiver<BackendEvent>,
) -> FullShowState {
    let model_handle = &state.backend_handle.model_handle;
    // The order of the locks everywhere in the manager: the project status,
    // then the model.
    let project_status = model_handle.get_project_state().await;
    let show_model = model_handle.read().await;

    while let Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) = event_rx.try_recv() {}

    FullShowState {
        project_status: project_status.clone(),
        show_model: show_model.clone(),
        show_state: state.state_rx.borrow().clone(),
    }
}

async fn handle_socket(mut socket: WebSocket, state: ApiState, ip: String) {
    let base_time = Instant::now();
    let mut latency = 0.0;
    // When the last frame of any kind came from the client.
    let mut last_received = Instant::now();
    let challenge = generate_salt();
    let auth_info = AuthInfo {
        challenge: challenge.clone(),
        salt: state.salt.clone(),
    };

    if let Ok(payload) = serde_json::to_string(&WsFeedback::Hello {
        auth: auth_info.clone(),
    }) && socket.send(Message::Text(payload.into())).await.is_err()
    {
        log::info!("WebSocket client disconnected (send error).");
        return;
    }

    let mut permission;

    'auth: loop {
        if let Some(Ok(msg)) = socket.recv().await {
            last_received = Instant::now();
            if let Message::Text(text) = msg {
                if let Ok(command) = serde_json::from_str::<WsCommand>(&text)
                    && let WsCommand::Authenticate { response } = command
                {
                    let rate_exceeded = {
                        let mut limits = state.rate_limit.lock().await;
                        let now = Instant::now();
                        limits.retain(|_, info| {
                            now.duration_since(info.window_start) <= WINDOW_DURATION
                        });

                        let info = limits.entry(ip.clone()).or_insert(AttemptInfo {
                            count: 0,
                            window_start: now,
                        });

                        if info.count + 1 > MAX_ATTEMPTS {
                            true
                        } else {
                            info.count += 1;
                            false
                        }
                    };
                    if rate_exceeded {
                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(
                            WsError::AuthenticationRateLimitExceeded,
                        )) && let Err(e) = socket.send(Message::Text(payload.into())).await
                        {
                            log::error!("Error on responding error. e={}", e);
                            return;
                        }
                        if let Err(e) = socket.send(Message::Close(None)).await {
                            log::error!("Error on closing socket. e={}", e);
                            return;
                        }
                        return;
                    }
                    for (secret, perm) in &state.secret_map {
                        match (secret, &response) {
                            (Some(secret), Some(auth_str)) => {
                                if check_authentication_string(secret, &challenge, auth_str) {
                                    permission = *perm;
                                    break 'auth;
                                }
                            }
                            (None, None) => {
                                permission = *perm;
                                break 'auth;
                            }
                            _ => {}
                        }
                    }
                    if let Ok(payload) =
                        serde_json::to_string(&WsFeedback::Error(WsError::AuthenticationFailed))
                        && let Err(e) = socket.send(Message::Text(payload.into())).await
                    {
                        log::error!("Error on responding error. e={}", e);
                        return;
                    }
                    if let Err(e) = socket.send(Message::Close(None)).await {
                        log::error!("Error on closing socket. e={}", e);
                        return;
                    }
                    log::warn!("Failed to authenticate, connection closed.");
                    return;
                } else {
                    continue;
                }
            } else if let Message::Close(_) = msg {
                log::info!("WebSocket client sent close message.");
                return;
            }
        }
    }

    if let Some(entry) = state.rate_limit.lock().await.get_mut(&ip) {
        entry.count = entry.count.saturating_sub(1);
    }

    if let Ok(payload) = serde_json::to_string(&WsFeedback::Authenticated { perm: permission })
        && socket.send(Message::Text(payload.into())).await.is_err()
    {
        log::info!("WebSocket client disconnected (send error).");
        return;
    }

    let state_rx = state.state_rx.clone();
    let mut event_rx = state.event_rx_factory.subscribe();

    // The client's starting point, sent without being asked, as the first
    // thing after authenticating. The subscription above comes first, so
    // nothing that happens from here on is missed: what is sent is either
    // in this state or in the events that follow it.
    if permission.contains(Permissions::READ) {
        let snapshot =
            WsFeedback::FullShowState(Box::new(full_show_state(&state, &mut event_rx).await));
        if let Ok(payload) = serde_json::to_string(&snapshot)
            && socket.send(Message::Text(payload.into())).await.is_err()
        {
            log::info!("WebSocket client disconnected (send error).");
            return;
        }
    }

    let mut ping_timer = interval(Duration::from_secs(10));
    ping_timer.set_missed_tick_behavior(MissedTickBehavior::Delay);

    log::info!("New WebSocket client connected.");

    let mut shutdown_rx = state.shutdown_tx.subscribe();

    // The output level goes out on its own timer, not through the event
    // broadcast: it must not be able to crowd real events out of the
    // channel, and a tick that comes while the connection is busy is
    // skipped, not queued, so a slow client never builds up a backlog.
    let mut level_timer = interval(LEVEL_INTERVAL);
    level_timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut level_enabled = false;
    let mut level_silent = false;
    let mut level_sent = false;

    loop {
        tokio::select! {
            result = event_rx.recv() => {
                match result {
                    Ok(event) => {
                        if permission.contains(Permissions::READ) {
                            let ws_message = WsFeedback::Event(Box::new(event));

                            if let Ok(payload) = serde_json::to_string(&ws_message)
                                && socket.send(Message::Text(payload.into())).await.is_err() {
                                log::info!("WebSocket client disconnected (send error).");
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                    Err(e) => {
                        // Events were dropped, and the client works from
                        // events: closing the connection makes it connect
                        // again, which starts from the full state.
                        log::warn!("Event serving receiver lagged ({e}); closing the connection.");
                        break;
                    },
                }
            }
            _ = level_timer.tick(), if level_enabled => {
                if let Some((left, right)) = state.backend_handle.level_meter.as_ref().map(|level| level.get()) {
                    let silent = left <= LEVEL_SILENCE && right <= LEVEL_SILENCE;
                    // Silence is sent once, so the client's meter settles,
                    // and then not at all until sound returns.
                    if !(silent && level_silent) {
                        level_silent = silent;
                        if !std::mem::replace(&mut level_sent, true) {
                            log::info!("Sending the output level to a client.");
                        }
                        let (left, right) = if silent { (0.0, 0.0) } else { (left, right) };
                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Level { left, right })
                            && socket.send(Message::Text(payload.into())).await.is_err() {
                            log::info!("WebSocket client disconnected (send error).");
                            break;
                        }
                    }
                }
            }
            _ = ping_timer.tick() => {
                if last_received.elapsed() > PEER_TIMEOUT {
                    log::info!("WebSocket client timed out.");
                    break;
                }
                let time_bytes = base_time.elapsed().as_secs_f64().to_le_bytes();
                if socket.send(Message::Ping(time_bytes.to_vec().into())).await.is_err() {
                    log::info!("WebSocket client disconnected (send error).");
                    break;
                }
            }
            Some(Ok(msg)) = socket.recv() => {
                last_received = Instant::now();
                match msg {
                    Message::Text(text) => {
                        if let Ok(command_request) = serde_json::from_str::<WsCommand>(&text) {
                            match command_request {
                                WsCommand::Control(controller_command) => {
                                    if permission.contains(Permissions::CONTROL) {
                                        if state.backend_handle.controller_handle.send_command(controller_command).await.is_err() {
                                            log::error!("Failed to send Go command to CueController.");
                                            break;
                                        }
                                    } else {
                                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::PermissionDenied))
                                        && let Err(e) = socket.send(Message::Text(payload.into())).await {
                                            log::error!("Error on responding error. e={}", e);
                                            return;
                                        }
                                        log::warn!("Permission denied.");
                                    }
                                },
                                WsCommand::Model(model_command) => {
                                    match model_command.as_ref() {
                                        ModelCommand::Reset |
                                        ModelCommand::Save |
                                        ModelCommand::SaveToFile(_)|
                                        ModelCommand::ExportToFolder(_) |
                                        ModelCommand::LoadFromFile(_) => {
                                            if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::PermissionDenied))
                                            && let Err(e) = socket.send(Message::Text(payload.into())).await {
                                                log::error!("Error on responding error. e={}", e);
                                                return;
                                            }
                                            log::warn!("File related operation not permitted.");
                                        },
                                        _ => {
                                            if permission.contains(Permissions::EDIT) {
                                                if state.backend_handle.model_handle.send_command(*model_command).await.is_err() {
                                                    log::error!("Failed to send Model command to ShowModelManager.");
                                                    break;
                                                }
                                            } else {
                                                if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::PermissionDenied))
                                                && let Err(e) = socket.send(Message::Text(payload.into())).await {
                                                    log::error!("Error on responding error. e={}", e);
                                                    return;
                                                }
                                                log::warn!("Permission denied.");
                                            }
                                        }
                                    }
                                },
                                WsCommand::AssetProcessor(asset_processor_command) => {
                                    match asset_processor_command {
                                        AssetProcessorCommand::RequestFileAssetData { path } => {
                                            if permission.contains(Permissions::READ) {
                                                if state.backend_handle.asset_processor_handle.request_file_asset_data(path.clone()).await.is_err() {
                                                    log::error!("Failed to request process asset.");
                                                    break;
                                                }
                                            } else {
                                                if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::PermissionDenied))
                                                && let Err(e) = socket.send(Message::Text(payload.into())).await {
                                                    log::error!("Error on responding error. e={}", e);
                                                    return;
                                                }
                                                log::warn!("Permission denied.");
                                            }
                                        },
                                    }
                                },
                                WsCommand::RequestAssetList => {
                                    if permission.contains(Permissions::READ) {
                                        log::info!("Asset List reqested.");
                                        if let ProjectStatus::Saved{ project_type, path } = state.backend_handle.model_handle.get_project_state().await.clone()
                                        && project_type == ProjectType::ProjectFolder
                                        && let Some(parent) = path.parent()
                                        && let Ok(file_list) = get_dirs(parent.to_path_buf()).await {
                                            let ws_message = WsFeedback::AssetList(file_list);
                                            if let Ok(payload) = serde_json::to_string(&ws_message) && socket.send(Message::Text(payload.into())).await.is_err() {
                                                log::info!("WebSocket client disconnected (send error).");
                                                break;
                                            }
                                        }
                                    } else {
                                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::PermissionDenied))
                                        && let Err(e) = socket.send(Message::Text(payload.into())).await {
                                            log::error!("Error on responding error. e={}", e);
                                            return;
                                        }
                                        log::warn!("Permission denied.");
                                    }
                                }
                                WsCommand::RequestFullShowState => {
                                    if permission.contains(Permissions::READ) {
                                        let ws_message = WsFeedback::FullShowState(Box::new(full_show_state(&state, &mut event_rx).await));
                                        if let Ok(payload) = serde_json::to_string(&ws_message) && socket.send(Message::Text(payload.into())).await.is_err() {
                                            log::info!("WebSocket client disconnected (send error).");
                                            break;
                                        }
                                    } else {
                                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::PermissionDenied))
                                        && let Err(e) = socket.send(Message::Text(payload.into())).await {
                                            log::error!("Error on responding error. e={}", e);
                                            return;
                                        }
                                        log::warn!("Permission denied.");
                                    }
                                }
                                WsCommand::SubscribeLevel { enabled } => {
                                    if permission.contains(Permissions::READ) {
                                        level_enabled = enabled;
                                        level_sent = false;
                                        log::info!("Output level stream {} for a client.", if enabled { "on" } else { "off" });
                                        if enabled && state.backend_handle.level_meter.is_none() {
                                            log::warn!("The output level was requested, but this backend has no level meter.");
                                        }
                                        // The first frame after subscribing
                                        // is sent whatever the level is.
                                        level_silent = false;
                                    } else {
                                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::PermissionDenied))
                                        && let Err(e) = socket.send(Message::Text(payload.into())).await {
                                            log::error!("Error on responding error. e={}", e);
                                            return;
                                        }
                                        log::warn!("Permission denied.");
                                    }
                                }
                                WsCommand::RequestSyncState => {
                                    if permission.contains(Permissions::READ) {
                                        let cues = state_rx.borrow().active_cues.values().cloned().collect();

                                        let ws_message = WsFeedback::Event(Box::new(BackendEvent::SyncState(SyncData { latency, cues})));
                                        if let Ok(payload) = serde_json::to_string(&ws_message) && socket.send(Message::Text(payload.into())).await.is_err() {
                                            log::info!("WebSocket client disconnected (send error).");
                                            break;
                                        }
                                    } else {
                                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::PermissionDenied))
                                        && let Err(e) = socket.send(Message::Text(payload.into())).await {
                                            log::error!("Error on responding error. e={}", e);
                                            return;
                                        }
                                        log::warn!("Permission denied.");
                                    }
                                },
                                WsCommand::Authenticate { response } => {
                                    let rate_exceeded = {
                                        let mut limits = state.rate_limit.lock().await;
                                        let now = Instant::now();
                                        limits.retain(|_, info| now.duration_since(info.window_start) <= WINDOW_DURATION);

                                        let info = limits.entry(ip.clone()).or_insert(AttemptInfo {
                                            count: 0,
                                            window_start: now,
                                        });

                                        if info.count + 1 > MAX_ATTEMPTS {
                                            true
                                        } else {
                                            info.count += 1;
                                            false
                                        }
                                    };
                                    if rate_exceeded {
                                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::AuthenticationRateLimitExceeded))
                                        && socket.send(Message::Text(payload.into())).await.is_err()
                                        {
                                            log::info!("WebSocket client disconnected (send error).");
                                            return;
                                        }
                                        continue;
                                    }
                                    let mut reauth = false;
                                    for (secret, perm) in &state.secret_map {
                                        match (secret, &response) {
                                            (Some(secret), Some(auth_str)) => {
                                                if check_authentication_string(secret, &challenge, auth_str) {
                                                    permission = *perm;
                                                    reauth = true;
                                                    break;
                                                }
                                            }
                                            (None, None) => {
                                                permission = *perm;
                                                reauth = true;
                                                break;
                                            }
                                            _ => {},
                                        }
                                    }
                                    if reauth {
                                        if !permission.contains(Permissions::READ) {
                                            level_enabled = false;
                                        }
                                        if let Some(entry) = state.rate_limit.lock().await.get_mut(&ip) {
                                            entry.count = entry.count.saturating_sub(1);
                                        }
                                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Authenticated { perm: permission })
                                        && socket.send(Message::Text(payload.into())).await.is_err()
                                        {
                                            log::info!("WebSocket client disconnected (send error).");
                                            return;
                                        }
                                    } else {
                                        if let Ok(payload) = serde_json::to_string(&WsFeedback::Error(WsError::AuthenticationFailed))
                                        && socket.send(Message::Text(payload.into())).await.is_err()
                                        {
                                            log::info!("WebSocket client disconnected (send error).");
                                            return;
                                        }
                                    }
                                },
                            }
                        } else {
                            log::error!("Invalid command received.")
                        }
                    }
                    Message::Ping(bytes) if socket.send(Message::Pong(bytes.clone())).await.is_err() => {
                        log::info!("WebSocket client disconnected (send error).");
                        break;
                    }
                    Message::Pong(bytes) => {
                        if let Ok(time_bytes) = bytes.to_vec().try_into() {
                            let start = Duration::from_secs_f64(f64::from_le_bytes(time_bytes));
                            let now = base_time.elapsed();
                            let current_latency = (now - start).as_secs_f64();
                            latency = (SMOOTH_FACTOR * current_latency) + ((1.0 - SMOOTH_FACTOR) * latency);
                        }
                    }
                    Message::Close(_) => {
                        log::info!("WebSocket client sent close message.");
                        break;
                    }
                    _ => {},
                }
            }
            _ = shutdown_rx.recv() => {
                if let Err(e) = socket.send(Message::Close(None)).await {
                    log::warn!("Failed to send Close message to client: {}", e);
                }
                break;
            }
            else => {
                if let Err(e) = socket.send(Message::Close(None)).await {
                    log::warn!("Failed to send Close message to client: {}", e);
                }
                break;
            },
        }
    }
}

async fn get_dirs(root_dir: PathBuf) -> anyhow::Result<Vec<FileList>> {
    tokio::task::spawn_blocking(move || {
        let root_canonical = std::fs::canonicalize(&root_dir)?;
        let mut stack = HashSet::from([root_canonical]);
        get_dirs_recursive(&root_dir, &mut stack)
    })
    .await?
}

fn get_dirs_recursive(
    root_dir: &Path,
    stack: &mut HashSet<PathBuf>,
) -> anyhow::Result<Vec<FileList>> {
    let entries = std::fs::read_dir(root_dir)?;
    let mut root_list = vec![];
    for entry_result in entries {
        let Ok(entry) = entry_result else { continue };
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let path = entry.path();

        let Some(entry_name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        let canonical = match std::fs::canonicalize(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        if metadata.is_dir() {
            if !stack.insert(canonical.clone()) {
                continue;
            }
            let file_list = get_dirs_recursive(&canonical, stack)?;
            stack.remove(&canonical);
            root_list.push(FileList::Dir {
                name: entry_name,
                files: file_list,
            });
            continue;
        }
        if metadata.is_file() {
            let extension = path
                .extension()
                .map(|ext| ext.to_string_lossy().into_owned())
                .unwrap_or_default();
            root_list.push(FileList::File {
                name: entry_name.clone(),
                path: canonical,
                extension,
            });
            continue;
        }

        if let Ok(symlink) = std::fs::read_link(&path) {
            let resolved = if symlink.is_relative() {
                path.parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(symlink)
            } else {
                symlink
            };
            let canonical = match std::fs::canonicalize(&resolved) {
                Ok(c) => c,
                Err(_) => continue,
            };
            if canonical.is_dir() {
                if !stack.insert(canonical.clone()) {
                    continue;
                }
                let file_list = get_dirs_recursive(&canonical, stack)?;
                stack.remove(&canonical);
                root_list.push(FileList::Dir {
                    name: entry_name,
                    files: file_list,
                });
            } else {
                let extension = path
                    .extension()
                    .map(|ext| ext.to_string_lossy().into_owned())
                    .unwrap_or_default();
                root_list.push(FileList::File {
                    name: entry_name.clone(),
                    path: canonical,
                    extension,
                });
            }
        }
    }
    Ok(root_list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mdns_hostname() {
        // without .local.
        assert_eq!(normalize_hostname("testpc"), "testpc.local.");
        // with .local
        assert_eq!(normalize_hostname("testpc.local"), "testpc.local.");
        // with .local.
        assert_eq!(normalize_hostname("testpc.local."), "testpc.local.");

        // case insensitivity
        assert_eq!(normalize_hostname("TEST-PC.LOCAL."), "test-pc.local.");
        assert_eq!(normalize_hostname("TEST-PC.LOCAL"), "test-pc.local.");

        // edge cases
        assert_eq!(normalize_hostname("testpc..."), "testpc.local.");
        assert_eq!(normalize_hostname(""), ".local.");

        // multibyte
        assert_eq!(normalize_hostname("テストPC"), "テストpc.local.");
        assert_eq!(normalize_hostname("テストPC.local"), "テストpc.local.");
        assert_eq!(normalize_hostname("テストPC.local."), "テストpc.local.");
    }
}
