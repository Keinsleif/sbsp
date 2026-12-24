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

use gloo_net::websocket::{Message, WebSocketError, futures::WebSocket};
use gloo_timers::future::TimeoutFuture;
use iced::futures::{
    FutureExt, SinkExt, StreamExt,
    channel::{mpsc, oneshot},
    future::{self, Either, Shared},
};
use sbsp_backend::{
    FullShowState,
    api::{
        FileList, Role, VERSION, WireFormat, WsCommand, WsError, WsFeedback,
        client::ServiceEntry,
        codec::{self, CodecError, Payload},
        session::{Handshake, HandshakeError, HandshakeStep, Received, Session},
    },
    event::BackendEvent,
    live::Timestamp,
};

use super::{PREFERRED_FORMAT, Retry};
use crate::platform::time::{Instant, stamp};
use crate::port::Link;
use crate::port::link::{Handoff, Levels, subscribe};

/// Numbers the connections, so each has its own event subscription.
static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// Connecting and authenticating (the browser reports a failed connection
/// only as a closed socket), then the first state.
const AUTH_TIMEOUT_MS: u32 = 15_000;
const STATE_TIMEOUT_MS: u32 = 10_000;
/// How long one frame may take to go out. A host that stops reading leaves
/// a send pending, and while it is, `pump` looks at neither the silence nor
/// a request to disconnect.
const SEND_TIMEOUT_MS: u32 = 5_000;

/// The app's clock, as the session counts time.
fn clock() -> Timestamp {
    stamp(Instant::now())
}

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

    #[error(
        "Incompatible host version ({}), this client is {}",
        .host.as_deref().unwrap_or("unknown"),
        VERSION
    )]
    IncompatibleVersion { host: Option<String> },

    #[error("Connection closed unexpectedly during authentication")]
    DisconnectedDuringAuth,

    #[error("Protocol error: {0}")]
    Protocol(String),

    #[error("The host did not send its state within the time allowed ({address})")]
    StateTimeout { address: String },

    #[error("Connection closed before the host sent its state")]
    DisconnectedBeforeState,

    #[error("The host refused to send its state: {0}")]
    Refused(WsError),
}

impl From<HandshakeError> for ConnectError {
    fn from(error: HandshakeError) -> Self {
        match error {
            HandshakeError::Rejected(error) => Self::AuthRejected(error),
            HandshakeError::IncompatibleVersion { host } => Self::IncompatibleVersion { host },
            HandshakeError::Unexpected(reason) => Self::Protocol(reason.to_string()),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RemotePortConnectError {
    #[error("Error while connecting to server: {0}")]
    Connect(ConnectError),
}

impl From<&RemotePortConnectError> for Retry {
    fn from(value: &RemotePortConnectError) -> Self {
        use sbsp_backend::api::WsError;

        let RemotePortConnectError::Connect(con_err) = value;
        match con_err {
            ConnectError::AuthRejected(WsError::AuthenticationFailed)
            | ConnectError::AuthRejected(WsError::IncompatibleVersion { .. })
            | ConnectError::IncompatibleVersion { .. } => Retry::GiveUp,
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
    role: Role,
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

        let mut handshake = Handshake::new(password, PREFERRED_FORMAT);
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
                        let feedback = codec::decode_text(&text)
                            .map_err(|e| ConnectError::Protocol(e.to_string()))?;
                        match handshake.on_feedback(feedback)? {
                            HandshakeStep::Wait => {}
                            HandshakeStep::Send(command) => {
                                let payload = WireFormat::Json.encode(&command).map_err(|_| {
                                    ConnectError::Protocol("Failed to encode Authenticate".into())
                                })?;
                                write.send(to_message(payload)).await?;
                            }
                            HandshakeStep::Done { role, format } => return Ok((role, format)),
                        }
                    }
                },
                ConnectError::AuthTimeout {
                    address: address.clone(),
                },
            )
            .await
        };

        let (role, format) = auth_fn.await.map_err(RemotePortConnectError::Connect)?;
        log::info!("Authenticated with {address}; messages are in {format:?}.");

        // The host sends its full state first, before anything else.
        let mut session = Session::new(clock());
        let state = with_timeout(
            STATE_TIMEOUT_MS,
            async {
                loop {
                    let message = read
                        .next()
                        .await
                        .ok_or(ConnectError::DisconnectedBeforeState)??;
                    let feedback = decode_feedback(&message)
                        .map_err(|e| ConnectError::Protocol(e.to_string()))?;
                    if let WsFeedback::Error(error) = feedback {
                        return Err(ConnectError::Refused(error));
                    }
                    if let Some(Received::FullState(state)) = session.on_feedback(feedback, clock())
                    {
                        return Ok(*state);
                    }
                }
            },
            ConnectError::StateTimeout {
                address: address.clone(),
            },
        )
        .await
        .map_err(RemotePortConnectError::Connect)?;

        let (commands_tx, commands_rx) = mpsc::unbounded::<WsCommand>();
        let (events_tx, events_rx) = mpsc::unbounded::<BackendEvent>();
        let (files_tx, files_rx) = mpsc::unbounded::<Vec<FileList>>();
        let (disconnect_tx, disconnect_rx) = mpsc::unbounded::<()>();
        let (closed_tx, closed_rx) = oneshot::channel::<()>();
        let level = Arc::new(Levels::default());

        for command in Session::initial_commands() {
            let _ = commands_tx.unbounded_send(command);
        }

        wasm_bindgen_futures::spawn_local(pump(
            write,
            read,
            session,
            commands_rx,
            disconnect_rx,
            events_tx,
            files_tx,
            level.clone(),
            closed_tx,
            format,
        ));

        let id = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
        let port = Self {
            link: Link::new(commands_tx, events_rx, level, id),
            address,
            role,
            files: Arc::new(Mutex::new(Some(files_rx))),
            disconnect_tx,
            closed: closed_rx.shared(),
        };
        Ok((port, state))
    }

    /// What the host lets this connection do.
    pub fn role(&self) -> Role {
        self.role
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
        subscribe(self.files.clone(), self.link.id(), "sbsp-web-file-lists").map(|(_, files)| files)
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
    Command(Option<WsCommand>),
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
    mut session: Session,
    mut commands: mpsc::UnboundedReceiver<WsCommand>,
    mut disconnect: mpsc::UnboundedReceiver<()>,
    events: mpsc::UnboundedSender<BackendEvent>,
    files: mpsc::UnboundedSender<Vec<FileList>>,
    level: Arc<Levels>,
    closed: oneshot::Sender<()>,
    format: WireFormat,
) {
    loop {
        let until_timeout = session.until_idle(clock());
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
            Wake::Frame(Some(Ok(message))) => feed(&message, &mut session, &events, &files, &level),
            Wake::Silent => {
                if session.is_idle(clock()) {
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
            Wake::Command(Some(command)) => {
                let message = match format.encode(&command) {
                    Ok(payload) => to_message(payload),
                    Err(e) => {
                        log::error!("Failed to encode a command: {e}");
                        continue;
                    }
                };
                // A send cut short leaves the socket half-written, so a
                // failure ends the connection.
                if let Err(e) = with_timeout(
                    SEND_TIMEOUT_MS,
                    async { write.send(message).await.map_err(|e| e.to_string()) },
                    "timed out".to_string(),
                )
                .await
                {
                    log::info!("WebSocket send failed: {e}");
                    break;
                }
            }
            // Every handle to the connection is gone.
            Wake::Command(None) => break,
            Wake::Disconnect => {
                // Whether it closes in time or not, this ends.
                let _ = with_timeout(
                    SEND_TIMEOUT_MS,
                    async { write.close().await.map_err(|e| e.to_string()) },
                    "timed out".to_string(),
                )
                .await;
                break;
            }
        }
    }
    let _ = closed.send(());
}

fn to_message(payload: Payload) -> Message {
    match payload {
        Payload::Text(text) => Message::Text(text),
        Payload::Binary(bytes) => Message::Bytes(bytes),
    }
}

/// The message in a text (JSON) or binary (MessagePack) frame.
fn decode_feedback(message: &Message) -> Result<WsFeedback, CodecError> {
    match message {
        Message::Text(text) => codec::decode_text(text),
        Message::Bytes(bytes) => codec::decode_binary(bytes),
    }
}

/// Puts one message from the host where the UI reads it.
fn feed(
    message: &Message,
    session: &mut Session,
    events: &mpsc::UnboundedSender<BackendEvent>,
    files: &mpsc::UnboundedSender<Vec<FileList>>,
    level: &Levels,
) {
    // Anything from the host shows it is there, even what cannot be read.
    session.received(clock());
    let feedback = match decode_feedback(message) {
        Ok(feedback) => feedback,
        Err(e) => {
            log::error!("Invalid message received: {e}");
            return;
        }
    };
    match session.on_feedback(feedback, clock()) {
        Some(Received::Event(event)) => {
            let _ = events.unbounded_send(*event);
        }
        Some(Received::AssetList(list)) => {
            let _ = files.unbounded_send(list);
        }
        Some(Received::Level { left, right }) => level.set(left, right),
        // The snapshot is only asked for at connect time.
        Some(Received::FullState(_)) | None => {}
    }
}

/// There is no looking for hosts from a browser.
pub fn discovery() -> iced::Subscription<Vec<ServiceEntry>> {
    iced::Subscription::none()
}
