// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The browser's side of the backend boundary: a WebSocket to the host that
//! served the page (or any host, by address), with the same names as the
//! native remote's `backend.rs` so the app uses either the same way.
//!
//! The browser cannot link the backend, so this speaks the host's protocol
//! itself (`port::wire`): it authenticates, asks for the full state, and
//! then runs one task that writes the queued commands and reads what the
//! host sends, putting events, file lists and levels where the UI reads
//! them (`port::Link`).

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use gloo_net::websocket::{Message, WebSocketError, futures::WebSocket};
use gloo_timers::future::TimeoutFuture;
use iced::futures::{
    FutureExt, SinkExt, StreamExt,
    channel::{mpsc, oneshot},
    future::{self, Either, Shared},
};
use sbsp_backend::{
    FullShowState, StateRequestError,
    api::{FileList, Permissions, WsCommand, WsError, WsFeedback, client::ServiceEntry},
    event::{BackendError, BackendEvent},
};

use super::Retry;
use crate::platform::time::Instant;
use crate::port::link::{Handoff, Levels, subscribe};
use crate::port::{Link, wire};

/// Numbers the connections, so each has its own event subscription.
static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// Connecting and authenticating (the browser reports a failed connection
/// only as a closed socket), then the first state.
const AUTH_TIMEOUT_MS: u32 = 15_000;
const STATE_TIMEOUT_MS: u32 = 10_000;

/// How long the host may stay silent before the connection is taken for
/// lost. The browser does not show the host's pings, but the UI asks for a
/// sync every 5 or 10 seconds, and the answer is a frame.
const IDLE_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("Failed to open WebSocket connection to {url}: {reason}")]
    OpenFailed { url: String, reason: String },

    #[error("WebSocket transport error: {0}")]
    Transport(#[from] WebSocketError),

    #[error("Authentication timed out with {address}")]
    AuthTimeout { address: String },

    #[error("Host rejected request: {0}")]
    AuthRejected(#[from] WsError),

    #[error("Connection closed unexpectedly during authentication")]
    DisconnectedDuringAuth,

    #[error("Protocol error: {0}")]
    Protocol(String),
}

#[derive(Debug, thiserror::Error)]
pub enum RemotePortConnectError {
    #[error("Error while connecting to server: {0}")]
    Connect(ConnectError),
    #[error("Error while fetching FullState from server: {0}")]
    FullStateFetch(StateRequestError),
}

impl From<&RemotePortConnectError> for Retry {
    fn from(value: &RemotePortConnectError) -> Self {
        use sbsp_backend::api::WsError;

        let RemotePortConnectError::Connect(con_err) = value else {
            return Retry::Later;
        };
        match con_err {
            ConnectError::AuthRejected(WsError::AuthenticationFailed) => Retry::GiveUp,
            ConnectError::AuthRejected(WsError::AuthenticationRateLimitExceeded) => {
                Retry::RateLimited
            }
            _ => Retry::Later,
        }
    }
}

#[derive(Clone)]
pub struct RemotePort {
    link: Link,
    address: String,
    permission: Permissions,
    files: Handoff<Vec<FileList>>,
    disconnect_tx: mpsc::UnboundedSender<()>,
    closed: Shared<oneshot::Receiver<()>>,
}

impl std::ops::Deref for RemotePort {
    type Target = Link;

    fn deref(&self) -> &Link {
        &self.link
    }
}

impl RemotePort {
    /// Connects to `address` (`host:port`), authenticates with `password`
    /// and fetches the host's full state.
    pub async fn connect(
        address: String,
        password: Option<String>,
    ) -> Result<(Self, FullShowState), RemotePortConnectError> {
        let url = format!("{}://{address}/ws", scheme());
        let socket = WebSocket::open(&url)
            .map_err(|e| ConnectError::OpenFailed {
                url: url.clone(),
                reason: e.to_string(),
            })
            .map_err(RemotePortConnectError::Connect)?;
        let (mut write, mut read) = socket.split();

        let auth_fn = async {
            with_timeout(
                AUTH_TIMEOUT_MS,
                async {
                    loop {
                        let message = read
                            .next()
                            .await
                            .ok_or(ConnectError::DisconnectedDuringAuth)??;
                        let Message::Text(text) = message else {
                            continue;
                        };
                        match wire::decode(&text)
                            .map_err(|e| ConnectError::Protocol(e.to_string()))?
                        {
                            WsFeedback::Hello { auth } => {
                                let command = wire::authenticate(password.as_deref(), &auth);
                                let text = wire::encode(&command).ok_or_else(|| {
                                    ConnectError::Protocol("Failed to encode Authenticate".into())
                                })?;
                                write.send(Message::Text(text)).await?;
                            }
                            WsFeedback::Authenticated { perm } => return Ok(perm),
                            WsFeedback::Error(error) => {
                                return Err(ConnectError::AuthRejected(error));
                            }
                            _ => {
                                return Err(ConnectError::Protocol(
                                    "Unexpected message during authentication".into(),
                                ));
                            }
                        }
                    }
                },
                ConnectError::AuthTimeout {
                    address: address.clone(),
                },
            )
            .await
        };

        let permission = auth_fn.await.map_err(RemotePortConnectError::Connect)?;

        // The host sends its state without being asked, right after
        // authenticating, to a connection that may read it. One that may
        // not is sent none, and can still send commands.
        let readable = permission.contains(Permissions::READ);
        let state = if readable {
            with_timeout(
                STATE_TIMEOUT_MS,
                async {
                    loop {
                        let message = read
                            .next()
                            .await
                            .ok_or(StateRequestError::Disconnected)?
                            .map_err(|_| StateRequestError::Disconnected)?;
                        let Message::Text(text) = message else {
                            continue;
                        };
                        match wire::decode(&text).map_err(|_| StateRequestError::Disconnected)? {
                            WsFeedback::FullShowState(state) => return Ok(*state),
                            WsFeedback::Error(_) => return Err(StateRequestError::Disconnected),
                            // Events before the snapshot are older than it.
                            _ => {}
                        }
                    }
                },
                StateRequestError::Timeout(Duration::from_secs(STATE_TIMEOUT_MS as u64)),
            )
            .await
            .map_err(RemotePortConnectError::FullStateFetch)?
        } else {
            FullShowState::empty()
        };

        let (commands_tx, commands_rx) = mpsc::unbounded::<String>();
        let (events_tx, events_rx) = mpsc::unbounded::<BackendEvent>();
        let (files_tx, files_rx) = mpsc::unbounded::<Vec<FileList>>();
        let (disconnect_tx, disconnect_rx) = mpsc::unbounded::<()>();
        let (closed_tx, closed_rx) = oneshot::channel::<()>();
        let level = Arc::new(Levels::default());

        // The state above is as it was when the host made it. Where the
        // cues are now follows from the sync the host answers this with.
        if readable && let Some(text) = wire::encode(&WsCommand::RequestSyncState) {
            let _ = commands_tx.unbounded_send(text);
        }

        wasm_bindgen_futures::spawn_local(pump(
            write,
            read,
            commands_rx,
            disconnect_rx,
            events_tx,
            files_tx,
            level.clone(),
            closed_tx,
        ));

        let id = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
        let port = Self {
            link: Link::new(commands_tx, events_rx, level, id),
            address,
            permission,
            files: Arc::new(Mutex::new(Some(files_rx))),
            disconnect_tx,
            closed: closed_rx.shared(),
        };
        Ok((port, state))
    }

    /// What the host lets this connection do.
    pub fn permission(&self) -> Permissions {
        self.permission
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    /// Asks the connection to close.
    pub fn disconnect(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let tx = self.disconnect_tx.clone();
        async move {
            let _ = tx.unbounded_send(());
        }
    }

    /// Finishes when the connection has ended, whoever ended it.
    pub fn closed(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let closed = self.closed.clone();
        async move {
            let _ = closed.await;
        }
    }

    /// Asks the host for the list of files it can offer.
    pub fn request_file_list(
        &self,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static {
        let result = self.link.push(vec![WsCommand::RequestAssetList]);
        async move { result }
    }

    /// The lists of files the host sends after `request_file_list`.
    pub fn file_lists(&self) -> iced::Subscription<Vec<FileList>> {
        subscribe(self.files.clone(), self.link.id(), "sbsp-web-file-lists")
    }
}

/// `ws` on a page served over HTTP, `wss` over HTTPS (the browser refuses
/// the other mix).
fn scheme() -> &'static str {
    let secure = web_sys::window()
        .and_then(|window| window.location().protocol().ok())
        .is_some_and(|protocol| protocol == "https:");
    if secure { "wss" } else { "ws" }
}

async fn with_timeout<T, E>(
    millis: u32,
    work: impl std::future::Future<Output = Result<T, E>>,
    timeout_error: E,
) -> Result<T, E> {
    match future::select(Box::pin(work), Box::pin(TimeoutFuture::new(millis))).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(timeout_error),
    }
}

enum Wake {
    Frame(Option<Result<Message, WebSocketError>>),
    Command(Option<String>),
    Disconnect,
    /// The silence timer ran out.
    Silent,
}

/// The `Wake` of whichever of two `select`ed futures came first.
fn first<A, B>(either: Either<(Wake, A), (Wake, B)>) -> Wake {
    match either {
        Either::Left((wake, _)) | Either::Right((wake, _)) => wake,
    }
}

/// Runs for as long as the connection does: writes what the UI queued,
/// reads what the host sends.
#[allow(clippy::too_many_arguments)]
async fn pump(
    mut write: iced::futures::stream::SplitSink<WebSocket, Message>,
    mut read: iced::futures::stream::SplitStream<WebSocket>,
    mut commands: mpsc::UnboundedReceiver<String>,
    mut disconnect: mpsc::UnboundedReceiver<()>,
    events: mpsc::UnboundedSender<BackendEvent>,
    files: mpsc::UnboundedSender<Vec<FileList>>,
    level: Arc<Levels>,
    closed: oneshot::Sender<()>,
) {
    // When the last frame came from the host.
    let mut last_received = Instant::now();

    loop {
        let until_timeout = IDLE_TIMEOUT.saturating_sub(last_received.elapsed());
        let queued_or_silent = future::select(
            future::select(
                commands.next().map(Wake::Command),
                disconnect.next().map(|_| Wake::Disconnect),
            )
            .map(first),
            Box::pin(TimeoutFuture::new(until_timeout.as_millis() as u32 + 1))
                .map(|_| Wake::Silent),
        )
        .map(first);
        let wake = future::select(read.next().map(Wake::Frame), queued_or_silent)
            .map(first)
            .await;

        match wake {
            Wake::Frame(Some(Ok(Message::Text(text)))) => {
                last_received = Instant::now();
                feed(&text, &events, &files, &level)
            }
            Wake::Frame(Some(Ok(Message::Bytes(_)))) => last_received = Instant::now(),
            Wake::Silent => {
                if last_received.elapsed() > IDLE_TIMEOUT {
                    log::info!(
                        "The host has been silent too long; the connection is taken for lost."
                    );
                    break;
                }
            }
            Wake::Frame(Some(Err(e))) => {
                log::info!("WebSocket closed: {e}");
                break;
            }
            Wake::Frame(None) => {
                log::info!("WebSocket closed by the host.");
                break;
            }
            Wake::Command(Some(text)) => {
                if let Err(e) = write.send(Message::Text(text)).await {
                    log::info!("WebSocket send failed: {e}");
                    break;
                }
            }
            // Every handle to the connection is gone.
            Wake::Command(None) => break,
            Wake::Disconnect => {
                let _ = write.close().await;
                break;
            }
        }
    }
    let _ = closed.send(());
}

/// Puts one message from the host where the UI reads it.
fn feed(
    text: &str,
    events: &mpsc::UnboundedSender<BackendEvent>,
    files: &mpsc::UnboundedSender<Vec<FileList>>,
    level: &Levels,
) {
    let failed = |id: usize, message: &str| {
        let _ = events.unbounded_send(BackendEvent::OperationFailed {
            error: BackendError::Custom {
                id,
                message: message.to_string(),
            },
        });
    };

    match wire::decode(text) {
        Ok(WsFeedback::Event(event)) => {
            let _ = events.unbounded_send(*event);
        }
        Ok(WsFeedback::AssetList(list)) => {
            let _ = files.unbounded_send(list);
        }
        Ok(WsFeedback::Level { left, right }) => level.set(left, right),
        Ok(WsFeedback::Error(WsError::AuthenticationFailed)) => failed(1, "Authentication Failed"),
        Ok(WsFeedback::Error(WsError::AuthenticationRateLimitExceeded)) => {
            failed(2, "Authentication rate limit exceeded.")
        }
        Ok(WsFeedback::Error(WsError::PermissionDenied)) => failed(3, "Permission denied."),
        // The snapshot is only asked for at connect time.
        Ok(_) => {}
        Err(e) => log::error!("Invalid message received: {e}"),
    }
}

/// There is no looking for hosts from a browser.
pub fn discovery() -> iced::Subscription<Vec<ServiceEntry>> {
    iced::Subscription::none()
}
