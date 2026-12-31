// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The client side of the API protocol, over a socket of any kind.
//!
//! The native client (tokio-tungstenite) and the web client (gloo-net) talk
//! the same protocol; what differs is the socket, the clock and the runtime.
//! This does everything else: the handshake, the timeouts, encoding and
//! decoding (with [`codec`]), and putting what the host sends where the UI
//! reads it ([`Output`]). A client gives it a [`Socket`] of [`Payload`]s,
//! which also tells when the connection has gone silent, and a [`Clock`].
//! Opening the socket, spawning, and what a client's UI is made of stay in
//! each client.

use std::{
    pin::{Pin, pin},
    time::Duration,
};

use futures_util::{
    Sink, SinkExt as _, Stream, StreamExt as _, TryStreamExt as _,
    future::{self, Either},
};
use tokio::sync::{broadcast, watch};

use crate::{
    FullShowState,
    api::{
        FileList, Role, VERSION, WireFormat, WsCommand, WsError, WsFeedback,
        auth::{generate_authentication_string, generate_secret},
        client::{ClientEvent, ConnectError},
        codec::{self, Payload, decode_payload},
        is_compatible,
    },
    event::{BackendError, BackendEvent},
    level::SharedLevel,
};

/// Connecting and authenticating, up to the host's confirmation.
const AUTH_TIMEOUT: Duration = Duration::from_secs(15);
/// How long to wait for the host's full state once authenticated.
const FULL_STATE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a requested snapshot may take. A host that is there and does not
/// answer is not following the protocol, and the connection is ended (to be
/// made again) rather than waited on.
const RESYNC_TIMEOUT: Duration = Duration::from_secs(30);
/// How long one frame may take to go out. A host that stops reading leaves
/// a send pending, and while it is, the loop looks at nothing else; this
/// keeps that short.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// How many events the broadcast to the UI keeps for a UI that is slow to
/// take them; one that falls further behind is given a new snapshot.
const EVENT_CHANNEL_CAPACITY: usize = 256;

/// Waiting for a time to pass, as the client's runtime does it.
pub trait Clock {
    type Sleep: Future<Output = ()>;

    fn sleep(&self, duration: Duration) -> Self::Sleep;
}

/// What a client's socket is to this: the payloads of the data frames, in
/// both directions. What else a WebSocket carries (pings, closing) and
/// whether the host has gone silent are the socket's to deal with; a
/// silent host is an `Err` of the stream, and a closed connection its end.
pub trait Socket:
    Stream<Item = Result<Payload, String>> + Sink<Payload, Error = String> + Unpin
{
}

impl<T> Socket for T where
    T: Stream<Item = Result<Payload, String>> + Sink<Payload, Error = String> + Unpin
{
}

async fn with_timeout<C: Clock, T, E>(
    clock: &C,
    duration: Duration,
    work: impl Future<Output = Result<T, E>>,
    timeout_error: E,
) -> Result<T, E> {
    match future::select(Box::pin(work), Box::pin(clock.sleep(duration))).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(timeout_error),
    }
}

/// Sends one payload within [`SEND_TIMEOUT`]. `false`: it did not go out,
/// and the connection is to be ended (a send cut short leaves the socket
/// half-written, so it is not used again).
async fn send_payload<S: Socket, C: Clock>(socket: &mut S, clock: &C, payload: Payload) -> bool {
    let sending = async {
        socket
            .send(payload)
            .await
            .map_err(|e| format!("WebSocket client disconnected (send error): {e}"))
    };
    let timed_out = format!(
        "A send did not complete within {SEND_TIMEOUT:?}; the connection is taken for lost."
    );
    match with_timeout(clock, SEND_TIMEOUT, sending, timed_out).await {
        Ok(()) => true,
        Err(message) => {
            log::info!("{message}");
            false
        }
    }
}

/// Runs the handshake on `socket`: authenticates, and takes the full state
/// the host sends first.
pub async fn establish<S: Socket, C: Clock>(
    mut socket: S,
    clock: C,
    password: Option<String>,
    preferred: WireFormat,
) -> Result<Established<S>, ConnectError> {
    let mut handshake = Handshake::new(password, preferred);

    let (role, format) = with_timeout(
        &clock,
        AUTH_TIMEOUT,
        async {
            loop {
                let payload = socket
                    .try_next()
                    .await
                    .map_err(ConnectError::Transport)?
                    .ok_or(ConnectError::Disconnected)?;
                // The handshake is in JSON, and the format of what follows
                // is settled by it.
                let Payload::Text(text) = &payload else {
                    return Err(ConnectError::protocol("Unexpected binary message"));
                };
                let feedback =
                    codec::decode_text::<WsFeedback>(text).map_err(ConnectError::parse)?;
                match handshake.on_feedback(feedback)? {
                    HandshakeStep::Wait => {}
                    HandshakeStep::Send(command) => {
                        let payload = WireFormat::Json
                            .encode(&command)
                            .map_err(ConnectError::parse)?;
                        socket
                            .send(payload)
                            .await
                            .map_err(ConnectError::Transport)?;
                    }
                    HandshakeStep::Done { role, format } => return Ok((role, format)),
                }
            }
        },
        ConnectError::AuthTimeout,
    )
    .await?;

    // The host sends its full state first, before anything else.
    let state = with_timeout(
        &clock,
        FULL_STATE_TIMEOUT,
        async {
            loop {
                let payload = socket
                    .try_next()
                    .await
                    .map_err(ConnectError::Transport)?
                    .ok_or(ConnectError::Disconnected)?;
                let feedback =
                    decode_payload::<WsFeedback>(&payload).map_err(ConnectError::parse)?;
                match feedback {
                    WsFeedback::FullShowState(state) => return Ok(*state),
                    WsFeedback::Error(error) => return Err(ConnectError::Refused(error)),
                    _ => {}
                }
            }
        },
        ConnectError::StateTimeout,
    )
    .await?;

    Ok(Established {
        socket,
        role,
        format,
        state,
    })
}

/// Where a connection puts what the host sends, for the UI to read.
pub struct Output {
    events: broadcast::Sender<ClientEvent>,
    files: watch::Sender<Vec<FileList>>,
    level: SharedLevel,
}

/// The UI's ends of an [`Output`].
pub struct Subscriptions {
    /// Every event, in the order the host sent them, and the snapshots it
    /// was asked for among them.
    pub events: broadcast::Receiver<ClientEvent>,
    /// The latest list of files the host offers.
    pub files: watch::Receiver<Vec<FileList>>,
    /// The host's output level, as it last arrived.
    pub level: SharedLevel,
}

impl Output {
    pub fn channel() -> (Self, Subscriptions) {
        let (events_tx, events_rx) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (files_tx, files_rx) = watch::channel(Vec::new());
        let level = SharedLevel::default();

        (
            Self {
                events: events_tx,
                files: files_tx,
                level: level.clone(),
            },
            Subscriptions {
                events: events_rx,
                files: files_rx,
                level,
            },
        )
    }

    fn publish(&self, event: ClientEvent) {
        // No receiver is normal: the UI subscribes only after it has
        // connected. It must not end the connection.
        if self.events.send(event).is_err() {
            log::trace!("No one is listening to backend events.");
        }
    }

    fn put(&self, feedback: WsFeedback, level_seen: &mut bool) {
        match feedback {
            WsFeedback::Event(event) => self.publish(ClientEvent::Event(*event)),
            WsFeedback::Error(error) => self.publish(ClientEvent::Event(error_event(error))),
            WsFeedback::FullShowState(state) => self.publish(ClientEvent::FullState(state)),
            WsFeedback::SyncState(sync) => self.publish(ClientEvent::SyncState(sync)),
            WsFeedback::AssetList(list) => {
                self.files.send_replace(list);
            }
            WsFeedback::Level { left, right } => {
                if !std::mem::replace(level_seen, true) {
                    log::info!("Receiving the host's output level.");
                }
                self.level.set(left, right);
            }
            WsFeedback::Hello { .. } | WsFeedback::Authenticated { .. } => {}
        }
    }
}

/// An authenticated connection, with the host's full state taken.
pub struct Established<S> {
    socket: S,
    role: Role,
    format: WireFormat,
    state: FullShowState,
}

enum Wake {
    Frame(Result<Option<Payload>, String>),
    Command(Option<WsCommand>),
    ResyncTimedOut,
    Shutdown,
}

impl<S: Socket> Established<S> {
    /// What the host lets this connection do.
    pub fn role(&self) -> Role {
        self.role
    }

    /// The format of the messages after the handshake.
    pub fn format(&self) -> WireFormat {
        self.format
    }

    /// The host's state when the connection was made. It is taken once; what
    /// is left is an empty show.
    pub fn take_state(&mut self) -> FullShowState {
        std::mem::replace(&mut self.state, FullShowState::empty())
    }

    /// Encodes a command and sends it as [`send_payload`] does. A command
    /// that cannot be encoded is dropped, and the connection goes on.
    async fn send_command<C: Clock>(&mut self, clock: &C, command: &WsCommand) -> bool {
        match self.format.encode(command) {
            Ok(payload) => send_payload(&mut self.socket, clock, payload).await,
            Err(e) => {
                log::error!("Failed to encode a command: {e}");
                true
            }
        }
    }

    /// Runs the connection: sends what comes from `input`, and puts what the
    /// host sends into `output`. It ends when the socket does, when the
    /// host does not answer a request for its state, when `shutdown` is
    /// ready, or when `input` ends.
    ///
    /// A `WsCommand::RequestFullShowState` asks for a snapshot, which comes
    /// among the events. One request is on its way at a time: the answer to
    /// that one is as new as a second would get.
    pub async fn run<C, I>(
        mut self,
        clock: C,
        mut input: I,
        shutdown: impl Future<Output = ()>,
        output: Output,
    ) where
        C: Clock,
        I: Stream<Item = WsCommand> + Unpin,
    {
        let mut shutdown = pin!(shutdown);
        let mut resync: Option<Pin<Box<C::Sleep>>> = None;
        let mut level_seen = false;

        loop {
            let wake = {
                tokio::select! {
                    biased;
                    _ = &mut shutdown => Wake::Shutdown,
                    frame = self.socket.try_next() => Wake::Frame(frame),
                    command = input.next() => Wake::Command(command),
                    _ = async { resync.as_mut().unwrap().as_mut().await }, if resync.is_some() => {
                        Wake::ResyncTimedOut
                    }
                }
            };

            match wake {
                Wake::Frame(Ok(Some(payload))) => {
                    let feedback = match decode_payload::<WsFeedback>(&payload) {
                        Ok(feedback) => feedback,
                        Err(e) => {
                            log::error!("Invalid message received: {e}");
                            continue;
                        }
                    };
                    if matches!(feedback, WsFeedback::FullShowState(_)) {
                        resync = None;
                    }
                    output.put(feedback, &mut level_seen);
                }
                Wake::Frame(Ok(None)) => {
                    log::info!("WebSocket closed by the host.");
                    break;
                }
                Wake::Frame(Err(e)) => {
                    log::info!("WebSocket closed: {e}");
                    break;
                }
                Wake::Command(Some(command)) => {
                    if matches!(command, WsCommand::RequestFullShowState) {
                        if resync.is_some() {
                            continue;
                        }
                        resync = Some(Box::pin(clock.sleep(RESYNC_TIMEOUT)));
                    }
                    if !self.send_command(&clock, &command).await {
                        break;
                    }
                }
                // Every handle to the connection is gone.
                Wake::Command(None) => break,
                Wake::ResyncTimedOut => {
                    log::warn!(
                        "The host did not answer the request for its state; the connection is taken for lost."
                    );
                    break;
                }
                Wake::Shutdown => {
                    // Whether it closes in time or not, this ends.
                    let closing = async { self.socket.close().await };
                    if let Err(e) =
                        with_timeout(&clock, SEND_TIMEOUT, closing, "timed out".to_string()).await
                    {
                        log::debug!("The socket did not close cleanly: {e}");
                    }
                    break;
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum HandshakeError {
    /// The host refused the authentication.
    #[error("Authentication rejected: {0}")]
    Rejected(WsError),

    /// The host's version does not work with this client's.
    #[error("Incompatible host version: {}", .host.as_deref().unwrap_or("unknown"))]
    IncompatibleVersion { host: Option<String> },

    /// The host sent something that does not belong to the handshake.
    #[error("Protocol error: {0}")]
    Unexpected(&'static str),
}

impl From<HandshakeError> for ConnectError {
    fn from(error: HandshakeError) -> Self {
        match error {
            HandshakeError::Rejected(error) => Self::AuthRejected(error),
            HandshakeError::IncompatibleVersion { host } => Self::IncompatibleVersion { host },
            HandshakeError::Unexpected(reason) => Self::protocol(reason),
        }
    }
}

/// What the client does after a message of the handshake.
enum HandshakeStep {
    /// Nothing yet; wait for the next message.
    Wait,
    /// Send this, then wait for the next message.
    Send(WsCommand),
    /// Authenticated with this role; the handshake is over, and what follows
    /// is in this format.
    Done { role: Role, format: WireFormat },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandshakeStage {
    AwaitHello,
    AwaitResult,
    Finished,
}

/// Hello → Authenticate → Authenticated.
struct Handshake {
    password: Option<String>,
    preferred: WireFormat,
    format: WireFormat,
    stage: HandshakeStage,
}

impl Handshake {
    /// `preferred` is used if the host offers it, JSON otherwise.
    fn new(password: Option<String>, preferred: WireFormat) -> Self {
        Self {
            password,
            preferred,
            format: WireFormat::Json,
            stage: HandshakeStage::AwaitHello,
        }
    }

    fn on_feedback(&mut self, feedback: WsFeedback) -> Result<HandshakeStep, HandshakeError> {
        match (self.stage, feedback) {
            (_, WsFeedback::Error(error)) => Err(HandshakeError::Rejected(error)),
            (
                HandshakeStage::AwaitHello,
                WsFeedback::Hello {
                    auth,
                    version,
                    formats,
                },
            ) => {
                if !is_compatible(version.as_deref()) {
                    return Err(HandshakeError::IncompatibleVersion { host: version });
                }
                let response = self.password.as_ref().map(|password| {
                    let secret = generate_secret(password, &auth.salt);
                    generate_authentication_string(&secret, &auth.challenge)
                });
                if formats.contains(&self.preferred) {
                    self.format = self.preferred;
                }
                self.stage = HandshakeStage::AwaitResult;
                Ok(HandshakeStep::Send(WsCommand::Authenticate {
                    response,
                    version: Some(VERSION.to_string()),
                    format: self.format,
                }))
            }
            (HandshakeStage::AwaitHello, _) => Ok(HandshakeStep::Wait),
            (HandshakeStage::AwaitResult, WsFeedback::Authenticated { perm }) => {
                self.stage = HandshakeStage::Finished;
                Ok(HandshakeStep::Done {
                    role: perm,
                    format: self.format,
                })
            }
            (HandshakeStage::AwaitResult, _) => {
                Err(HandshakeError::Unexpected("Expected Authenticated message"))
            }
            (HandshakeStage::Finished, _) => Err(HandshakeError::Unexpected(
                "Message after the handshake finished",
            )),
        }
    }
}

/// What the user is told about an error the host reported.
fn error_event(error: WsError) -> BackendEvent {
    let (id, message) = match error {
        WsError::AuthenticationFailed => (1, "Authentication Failed"),
        WsError::AuthenticationRateLimitExceeded => (2, "Authentication rate limit exceeded"),
        WsError::PermissionDenied => (3, "Permission denied."),
        WsError::IncompatibleVersion { .. } => (4, "Incompatible version"),
    };
    BackendEvent::OperationFailed {
        error: BackendError::Custom {
            id,
            message: message.to_string(),
        },
    }
}

#[cfg(all(test, feature = "backend"))]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        task::{Context, Poll},
    };

    use futures_util::stream;

    use super::*;
    use crate::api::AuthInfo;

    fn hello() -> WsFeedback {
        hello_of(Some(VERSION))
    }

    fn hello_of(version: Option<&str>) -> WsFeedback {
        hello_with(version, WireFormat::ALL.to_vec())
    }

    fn hello_with(version: Option<&str>, formats: Vec<WireFormat>) -> WsFeedback {
        WsFeedback::Hello {
            auth: AuthInfo {
                challenge: "challenge".to_string(),
                salt: "salt".to_string(),
            },
            version: version.map(str::to_string),
            formats,
        }
    }

    #[test]
    fn the_handshake_answers_the_challenge_with_the_password() {
        let mut handshake = Handshake::new(Some("pass".to_string()), WireFormat::Json);
        let step = handshake.on_feedback(hello()).ok().unwrap();
        let HandshakeStep::Send(WsCommand::Authenticate {
            response, version, ..
        }) = step
        else {
            panic!("expected Authenticate");
        };
        let secret = generate_secret(&"pass".to_string(), &"salt".to_string());
        let expected = generate_authentication_string(&secret, &"challenge".to_string());
        assert_eq!(response, Some(expected));
        assert_eq!(version.as_deref(), Some(VERSION));

        let step = handshake
            .on_feedback(WsFeedback::Authenticated {
                perm: Role::new(true, false),
            })
            .ok()
            .unwrap();
        assert!(matches!(
            step,
            HandshakeStep::Done { role, .. } if role == Role::new(true, false)
        ));
    }

    #[test]
    fn the_handshake_without_a_password_sends_no_response() {
        let mut handshake = Handshake::new(None, WireFormat::Json);
        let step = handshake.on_feedback(hello()).ok().unwrap();
        assert!(matches!(
            step,
            HandshakeStep::Send(WsCommand::Authenticate { response: None, .. })
        ));
    }

    #[test]
    fn the_handshake_stops_at_a_host_of_another_version() {
        for version in [None, Some("0.0.1"), Some("999.0.0")] {
            let mut handshake = Handshake::new(None, WireFormat::Json);
            let error = handshake.on_feedback(hello_of(version)).err().unwrap();
            assert!(matches!(
                error,
                HandshakeError::IncompatibleVersion { host } if host.as_deref() == version
            ));
        }
    }

    #[test]
    fn the_handshake_takes_the_preferred_format_if_the_host_offers_it() {
        let cases = [
            (WireFormat::ALL.to_vec(), WireFormat::MessagePack),
            (vec![WireFormat::Json], WireFormat::Json),
            (Vec::new(), WireFormat::Json),
        ];
        for (offered, expected) in cases {
            let mut handshake = Handshake::new(None, WireFormat::MessagePack);
            let step = handshake
                .on_feedback(hello_with(Some(VERSION), offered))
                .ok()
                .unwrap();
            assert!(matches!(
                step,
                HandshakeStep::Send(WsCommand::Authenticate { format, .. }) if format == expected
            ));
            let step = handshake
                .on_feedback(WsFeedback::Authenticated { perm: Role::FULL })
                .ok()
                .unwrap();
            assert!(matches!(
                step,
                HandshakeStep::Done { format, .. } if format == expected
            ));
        }
    }

    #[test]
    fn the_handshake_waits_for_hello() {
        let mut handshake = Handshake::new(None, WireFormat::Json);
        let step = handshake
            .on_feedback(WsFeedback::AssetList(Vec::new()))
            .ok()
            .unwrap();
        assert!(matches!(step, HandshakeStep::Wait));
        let step = handshake.on_feedback(hello()).ok().unwrap();
        assert!(matches!(step, HandshakeStep::Send(_)));
    }

    #[test]
    fn the_handshake_reports_a_rejection() {
        let mut handshake = Handshake::new(None, WireFormat::Json);
        handshake.on_feedback(hello()).ok().unwrap();
        let error = handshake
            .on_feedback(WsFeedback::Error(WsError::AuthenticationFailed))
            .err()
            .unwrap();
        assert_eq!(
            error,
            HandshakeError::Rejected(WsError::AuthenticationFailed)
        );
    }

    #[test]
    fn the_handshake_refuses_other_messages_after_authenticate() {
        let mut handshake = Handshake::new(None, WireFormat::Json);
        handshake.on_feedback(hello()).ok().unwrap();
        let error = handshake
            .on_feedback(WsFeedback::AssetList(Vec::new()))
            .err()
            .unwrap();
        assert!(matches!(error, HandshakeError::Unexpected(_)));
    }

    #[test]
    fn an_error_becomes_an_operation_failed_event() {
        let cases = [
            (WsError::AuthenticationFailed, 1),
            (WsError::AuthenticationRateLimitExceeded, 2),
            (WsError::PermissionDenied, 3),
            (
                WsError::IncompatibleVersion {
                    host: String::new(),
                },
                4,
            ),
        ];
        for (error, expected_id) in cases {
            assert!(matches!(
                error_event(error),
                BackendEvent::OperationFailed {
                    error: BackendError::Custom { id, .. }
                } if id == expected_id
            ));
        }
    }

    #[derive(Clone)]
    struct TestClock;

    impl Clock for TestClock {
        type Sleep = tokio::time::Sleep;

        fn sleep(&self, duration: Duration) -> Self::Sleep {
            tokio::time::sleep(duration)
        }
    }

    /// A socket that yields `incoming` and then stays silent (or ends), and
    /// keeps what is sent.
    struct FakeSocket {
        incoming: Pin<Box<dyn Stream<Item = Result<Payload, String>> + Send>>,
        sent: Arc<Mutex<Vec<Payload>>>,
    }

    impl Stream for FakeSocket {
        type Item = Result<Payload, String>;

        fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            self.get_mut().incoming.as_mut().poll_next(cx)
        }
    }

    impl Sink<Payload> for FakeSocket {
        type Error = String;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), String>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, item: Payload) -> Result<(), String> {
            self.get_mut().sent.lock().unwrap().push(item);
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), String>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), String>> {
            Poll::Ready(Ok(()))
        }
    }

    fn fake_socket(incoming: Vec<Payload>, ends: bool) -> (FakeSocket, Arc<Mutex<Vec<Payload>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let items = stream::iter(incoming.into_iter().map(Ok));
        let incoming: Pin<Box<dyn Stream<Item = Result<Payload, String>> + Send>> = if ends {
            Box::pin(items)
        } else {
            Box::pin(items.chain(stream::pending()))
        };
        (
            FakeSocket {
                incoming,
                sent: sent.clone(),
            },
            sent,
        )
    }

    fn text(feedback: &WsFeedback) -> Payload {
        WireFormat::Json.encode(feedback).ok().unwrap()
    }

    /// What the host sends from its hello to the state.
    fn connect_script() -> Vec<Payload> {
        vec![
            text(&hello()),
            text(&WsFeedback::Authenticated { perm: Role::FULL }),
            text(&WsFeedback::FullShowState(Box::new(FullShowState::empty()))),
        ]
    }

    async fn connected(
        after: Vec<WsFeedback>,
        ends: bool,
    ) -> (Established<FakeSocket>, Arc<Mutex<Vec<Payload>>>) {
        let mut script = connect_script();
        script.extend(after.iter().map(text));
        let (socket, sent) = fake_socket(script, ends);
        let established = establish(socket, TestClock, None, WireFormat::Json)
            .await
            .ok()
            .unwrap();
        (established, sent)
    }

    fn sent_commands(sent: &Arc<Mutex<Vec<Payload>>>) -> Vec<WsCommand> {
        sent.lock()
            .unwrap()
            .iter()
            .map(|payload| decode_payload::<WsCommand>(payload).ok().unwrap())
            .collect()
    }

    fn count_state_requests(sent: &Arc<Mutex<Vec<Payload>>>) -> usize {
        sent_commands(sent)
            .into_iter()
            .filter(|command| matches!(command, WsCommand::RequestFullShowState))
            .count()
    }

    #[tokio::test(start_paused = true)]
    async fn establishing_takes_the_role_the_format_and_the_state() {
        let (mut established, sent) = connected(Vec::new(), false).await;
        assert!(established.role() == Role::FULL);
        assert!(established.format() == WireFormat::Json);
        established.take_state();

        let commands = sent_commands(&sent);
        assert!(matches!(
            commands.as_slice(),
            [WsCommand::Authenticate { .. }]
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn establishing_refuses_a_binary_message_before_the_format_is_settled() {
        let (socket, _) = fake_socket(vec![text(&hello()), Payload::Binary(vec![1, 2, 3])], false);
        let error = establish(socket, TestClock, None, WireFormat::Json)
            .await
            .err()
            .unwrap();
        assert!(matches!(error, ConnectError::Protocol { .. }));
    }

    #[tokio::test(start_paused = true)]
    async fn establishing_times_out_without_an_answer() {
        let (socket, _) = fake_socket(Vec::new(), false);
        let error = establish(socket, TestClock, None, WireFormat::Json)
            .await
            .err()
            .unwrap();
        assert!(matches!(error, ConnectError::AuthTimeout));

        let (socket, _) = fake_socket(connect_script()[..2].to_vec(), false);
        let error = establish(socket, TestClock, None, WireFormat::Json)
            .await
            .err()
            .unwrap();
        assert!(matches!(error, ConnectError::StateTimeout));
    }

    #[tokio::test(start_paused = true)]
    async fn establishing_reports_a_refusal_to_send_the_state() {
        let mut script = connect_script()[..2].to_vec();
        script.push(text(&WsFeedback::Error(WsError::PermissionDenied)));
        let (socket, _) = fake_socket(script, false);
        let error = establish(socket, TestClock, None, WireFormat::Json)
            .await
            .err()
            .unwrap();
        assert!(matches!(
            error,
            ConnectError::Refused(WsError::PermissionDenied)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn establishing_reports_a_host_that_hangs_up() {
        let (socket, _) = fake_socket(connect_script()[..1].to_vec(), true);
        let error = establish(socket, TestClock, None, WireFormat::Json)
            .await
            .err()
            .unwrap();
        assert!(matches!(error, ConnectError::Disconnected));
    }

    #[tokio::test(start_paused = true)]
    async fn what_the_host_sends_is_put_where_the_ui_reads_it() {
        let failure = BackendEvent::OperationFailed {
            error: BackendError::Custom {
                id: 9,
                message: "failed".to_string(),
            },
        };
        let (established, _) = connected(
            vec![
                WsFeedback::Event(Box::new(failure)),
                WsFeedback::Level {
                    left: 0.5,
                    right: 0.25,
                },
                WsFeedback::AssetList(Vec::new()),
                WsFeedback::FullShowState(Box::new(FullShowState::empty())),
                WsFeedback::Error(WsError::PermissionDenied),
            ],
            true,
        )
        .await;
        let (output, mut subscriptions) = Output::channel();

        established
            .run(
                TestClock,
                stream::pending::<WsCommand>(),
                future::pending::<()>(),
                output,
            )
            .await;

        assert!(matches!(
            subscriptions.events.try_recv(),
            Ok(ClientEvent::Event(BackendEvent::OperationFailed {
                error: BackendError::Custom { id: 9, .. }
            }))
        ));
        assert!(matches!(
            subscriptions.events.try_recv(),
            Ok(ClientEvent::FullState(_))
        ));
        assert!(matches!(
            subscriptions.events.try_recv(),
            Ok(ClientEvent::Event(BackendEvent::OperationFailed {
                error: BackendError::Custom { id: 3, .. }
            }))
        ));
        assert!(subscriptions.events.try_recv().is_err());
        assert_eq!(subscriptions.level.get(), (0.5, 0.25));
        assert!(subscriptions.files.changed().await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_that_cannot_be_read_does_not_end_the_connection() {
        let mut script = connect_script();
        script.push(Payload::Text("not json".to_string()));
        script.push(text(&WsFeedback::Level {
            left: 1.0,
            right: 1.0,
        }));
        let (socket, _) = fake_socket(script, true);
        let established = establish(socket, TestClock, None, WireFormat::Json)
            .await
            .ok()
            .unwrap();
        let (output, subscriptions) = Output::channel();

        established
            .run(
                TestClock,
                stream::pending::<WsCommand>(),
                future::pending::<()>(),
                output,
            )
            .await;

        assert_eq!(subscriptions.level.get(), (1.0, 1.0));
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_for_the_state_is_sent_once_while_it_is_on_its_way() {
        let (established, sent) = connected(Vec::new(), false).await;
        let (output, _subscriptions) = Output::channel();
        let input = stream::iter(vec![
            WsCommand::RequestFullShowState,
            WsCommand::RequestFullShowState,
        ])
        .chain(stream::pending());

        established
            .run(
                TestClock,
                input,
                TestClock.sleep(Duration::from_secs(1)),
                output,
            )
            .await;

        assert_eq!(count_state_requests(&sent), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_for_the_state_can_be_made_again_once_it_is_answered() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let answer = text(&WsFeedback::FullShowState(Box::new(FullShowState::empty())));
        let incoming = stream::iter(connect_script().into_iter().map(Ok))
            .chain(stream::once(async move {
                tokio::time::sleep(Duration::from_millis(500)).await;
                Ok(answer)
            }))
            .chain(stream::pending());
        let socket = FakeSocket {
            incoming: Box::pin(incoming),
            sent: sent.clone(),
        };
        let established = establish(socket, TestClock, None, WireFormat::Json)
            .await
            .ok()
            .unwrap();
        let (output, _subscriptions) = Output::channel();
        let input = Box::pin(
            stream::iter(vec![WsCommand::RequestFullShowState])
                .chain(stream::once(async {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    WsCommand::RequestFullShowState
                }))
                .chain(stream::pending()),
        );

        established
            .run(
                TestClock,
                input,
                TestClock.sleep(Duration::from_secs(5)),
                output,
            )
            .await;

        assert_eq!(count_state_requests(&sent), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_host_that_does_not_answer_the_request_for_the_state_is_given_up() {
        let (established, _) = connected(Vec::new(), false).await;
        let (output, _subscriptions) = Output::channel();
        let input = stream::iter(vec![WsCommand::RequestFullShowState]).chain(stream::pending());

        let ended = tokio::time::timeout(
            Duration::from_secs(60),
            established.run(TestClock, input, future::pending::<()>(), output),
        )
        .await;

        assert!(ended.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn the_connection_ends_with_its_input() {
        let (established, _) = connected(Vec::new(), false).await;
        let (output, _subscriptions) = Output::channel();

        let ended = tokio::time::timeout(
            Duration::from_secs(60),
            established.run(
                TestClock,
                stream::empty::<WsCommand>(),
                future::pending::<()>(),
                output,
            ),
        )
        .await;

        assert!(ended.is_ok());
    }
}
