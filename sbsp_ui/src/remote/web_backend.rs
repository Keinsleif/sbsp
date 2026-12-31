// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The browser's side of the backend boundary: a WebSocket to the host that
//! served the page (or any host, by address), with the same names as the
//! native remote's `backend.rs` so the app uses either the same way.
//!
//! The connection procedure is the one the native remote runs
//! (`sbsp_backend::api::client::connection`); this supplies the browser's
//! WebSocket and timers, and puts what the host sends where the UI reads it
//! (`port::Link`).

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use gloo_net::websocket::{Message, futures::WebSocket};
use gloo_timers::future::TimeoutFuture;
use iced::futures::{
    FutureExt, Sink, Stream, StreamExt,
    channel::{mpsc, oneshot},
    future::Shared,
};
use sbsp_backend::{
    FullShowState,
    api::{
        FileList, Role, WsCommand,
        client::{
            ConnectError, ServiceEntry,
            connection::{Clock, Output, establish},
        },
        codec::Payload,
    },
};
use tokio::sync::watch;

use super::PREFERRED_FORMAT;
pub use super::RemotePortConnectError;
use crate::port::Link;
use crate::port::link::Handoff;

/// Numbers the connections, so each has its own event subscription.
static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// How long the host may send nothing before the connection is taken for
/// lost. The browser shows only data frames, not pings, so this has to be
/// well above the host's sync tick (at most 10 s), which keeps it alive.
const IDLE_TIMEOUT_MS: u32 = 25_000;

struct WebClock;

impl Clock for WebClock {
    type Sleep = TimeoutFuture;

    fn sleep(&self, duration: Duration) -> TimeoutFuture {
        TimeoutFuture::new(u32::try_from(duration.as_millis()).unwrap_or(u32::MAX))
    }
}

/// The browser's WebSocket as the connection procedure's socket.
struct WebSocketAdapter {
    socket: Pin<Box<WebSocket>>,
    idle: Pin<Box<TimeoutFuture>>,
}

impl WebSocketAdapter {
    fn new(socket: WebSocket) -> Self {
        Self {
            socket: Box::pin(socket),
            idle: Box::pin(TimeoutFuture::new(IDLE_TIMEOUT_MS)),
        }
    }
}

impl Stream for WebSocketAdapter {
    type Item = Result<Payload, String>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.socket.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(message))) => {
                self.idle = Box::pin(TimeoutFuture::new(IDLE_TIMEOUT_MS));
                Poll::Ready(Some(Ok(match message {
                    Message::Text(text) => Payload::Text(text),
                    Message::Bytes(bytes) => Payload::Binary(bytes),
                })))
            }
            Poll::Ready(Some(Err(e))) => Poll::Ready(Some(Err(e.to_string()))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => match self.idle.as_mut().poll(cx) {
                Poll::Ready(()) => {
                    Poll::Ready(Some(Err("The host has been silent too long".to_string())))
                }
                Poll::Pending => Poll::Pending,
            },
        }
    }
}

impl Sink<Payload> for WebSocketAdapter {
    type Error = String;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), String>> {
        self.socket
            .as_mut()
            .poll_ready(cx)
            .map_err(|e| e.to_string())
    }

    fn start_send(mut self: Pin<&mut Self>, payload: Payload) -> Result<(), String> {
        let message = match payload {
            Payload::Text(text) => Message::Text(text),
            Payload::Binary(bytes) => Message::Bytes(bytes),
        };
        self.socket
            .as_mut()
            .start_send(message)
            .map_err(|e| e.to_string())
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), String>> {
        self.socket
            .as_mut()
            .poll_flush(cx)
            .map_err(|e| e.to_string())
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), String>> {
        self.socket
            .as_mut()
            .poll_close(cx)
            .map_err(|e| e.to_string())
    }
}

#[derive(Clone)]
pub struct RemotePort {
    link: Link,
    address: String,
    role: Role,
    files: Handoff<watch::Receiver<Vec<FileList>>>,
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
        let socket = WebSocket::open(&url).map_err(|e| {
            RemotePortConnectError::Connect(ConnectError::Transport(format!(
                "Failed to open WebSocket connection to {url}: {e}"
            )))
        })?;

        let mut established = establish(
            WebSocketAdapter::new(socket),
            WebClock,
            password,
            PREFERRED_FORMAT,
        )
        .await
        .map_err(RemotePortConnectError::Connect)?;
        let role = established.role();
        log::info!(
            "Authenticated with {address}; messages are in {:?}.",
            established.format()
        );
        let state = established.take_state();

        let (commands_tx, commands_rx) = mpsc::unbounded::<WsCommand>();
        let (disconnect_tx, mut disconnect_rx) = mpsc::unbounded::<()>();
        let (closed_tx, closed_rx) = oneshot::channel::<()>();
        let (output, subscriptions) = Output::channel();

        wasm_bindgen_futures::spawn_local(async move {
            let shutdown = async move {
                disconnect_rx.next().await;
            };
            established
                .run(WebClock, commands_rx, shutdown, output)
                .await;
            let _ = closed_tx.send(());
        });

        let id = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
        let port = Self {
            link: Link::new(commands_tx, subscriptions.events, subscriptions.level, id),
            address,
            role,
            files: Arc::new(Mutex::new(Some(subscriptions.files))),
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
        crate::port::link::file_lists(self.files.clone(), self.link.id())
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

/// There is no looking for hosts from a browser.
pub fn discovery() -> iced::Subscription<Vec<ServiceEntry>> {
    iced::Subscription::none()
}
