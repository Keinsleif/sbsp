// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! What the native client hands [`connection`](super::connection): a
//! tokio-tungstenite WebSocket as a [`Socket`](super::connection::Socket),
//! and tokio's timer as its [`Clock`].

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use futures_util::{Sink, Stream};
use tokio::time::{Instant, Sleep};
use tokio_tungstenite::tungstenite::{Error, Message};

use super::connection::Clock;
use crate::api::codec::Payload;

/// How long a connection may stay silent before it is considered dead. The
/// host pings every 10 seconds.
const IDLE_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone)]
pub(super) struct TokioClock;

impl Clock for TokioClock {
    type Sleep = Sleep;

    fn sleep(&self, duration: Duration) -> Self::Sleep {
        tokio::time::sleep(duration)
    }
}

/// A WebSocket that gives and takes the payloads of text and binary frames.
/// It answers the host's pings, and ends the stream with an error when
/// nothing (a ping too) has come for [`IDLE_TIMEOUT`].
pub(super) struct NativeSocket<S> {
    inner: S,
    idle: Pin<Box<Sleep>>,
    /// The pong owed to the last ping, until it has been handed to `inner`.
    pong: Option<Message>,
    /// Whether `inner` has been handed something it has not flushed.
    unflushed: bool,
}

impl<S> NativeSocket<S>
where
    S: Stream<Item = Result<Message, Error>> + Sink<Message, Error = Error> + Unpin,
{
    pub(super) fn new(inner: S) -> Self {
        Self {
            inner,
            idle: Box::pin(tokio::time::sleep(IDLE_TIMEOUT)),
            pong: None,
            unflushed: false,
        }
    }

    /// Sends the pong that is owed, and flushes. What cannot go yet is left
    /// for the next call, which `cx` wakes.
    fn send_pong(&mut self, cx: &mut Context<'_>) -> Result<(), String> {
        if let Some(pong) = self.pong.take() {
            match Pin::new(&mut self.inner).poll_ready(cx) {
                Poll::Ready(Ok(())) => {
                    Pin::new(&mut self.inner)
                        .start_send(pong)
                        .map_err(|e| e.to_string())?;
                    self.unflushed = true;
                }
                Poll::Ready(Err(e)) => return Err(e.to_string()),
                Poll::Pending => self.pong = Some(pong),
            }
        }
        if self.unflushed {
            match Pin::new(&mut self.inner).poll_flush(cx) {
                Poll::Ready(Ok(())) => self.unflushed = false,
                Poll::Ready(Err(e)) => return Err(e.to_string()),
                Poll::Pending => {}
            }
        }
        Ok(())
    }
}

impl<S> Stream for NativeSocket<S>
where
    S: Stream<Item = Result<Message, Error>> + Sink<Message, Error = Error> + Unpin,
{
    type Item = Result<Payload, String>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if let Err(e) = this.send_pong(cx) {
                return Poll::Ready(Some(Err(e)));
            }
            match Pin::new(&mut this.inner).poll_next(cx) {
                Poll::Ready(Some(Ok(message))) => {
                    // Any frame, a ping too, shows the host is there.
                    this.idle.as_mut().reset(Instant::now() + IDLE_TIMEOUT);
                    match message {
                        Message::Text(text) => {
                            return Poll::Ready(Some(Ok(Payload::Text(text.as_str().to_owned()))));
                        }
                        Message::Binary(bytes) => {
                            return Poll::Ready(Some(Ok(Payload::Binary(bytes.to_vec()))));
                        }
                        Message::Ping(bytes) => this.pong = Some(Message::Pong(bytes)),
                        Message::Pong(_) | Message::Frame(_) => {}
                        Message::Close(_) => {
                            log::info!("WebSocket server sent close message.");
                            return Poll::Ready(None);
                        }
                    }
                }
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Some(Err(e.to_string()))),
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => {
                    if this.idle.as_mut().poll(cx).is_ready() {
                        log::info!(
                            "The host has been silent too long; the connection is taken for lost."
                        );
                        return Poll::Ready(Some(Err("The host has been silent too long".into())));
                    }
                    return Poll::Pending;
                }
            }
        }
    }
}

impl<S> Sink<Payload> for NativeSocket<S>
where
    S: Stream<Item = Result<Message, Error>> + Sink<Message, Error = Error> + Unpin,
{
    type Error = String;

    fn poll_ready(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), String>> {
        let this = self.get_mut();
        this.send_pong(cx)?;
        Pin::new(&mut this.inner)
            .poll_ready(cx)
            .map_err(|e| e.to_string())
    }

    fn start_send(self: Pin<&mut Self>, item: Payload) -> Result<(), String> {
        let message = match item {
            Payload::Text(text) => Message::Text(text.into()),
            Payload::Binary(bytes) => Message::Binary(bytes.into()),
        };
        Pin::new(&mut self.get_mut().inner)
            .start_send(message)
            .map_err(|e| e.to_string())
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), String>> {
        let this = self.get_mut();
        this.send_pong(cx)?;
        Pin::new(&mut this.inner)
            .poll_flush(cx)
            .map_err(|e| e.to_string())
    }

    fn poll_close(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), String>> {
        Pin::new(&mut self.get_mut().inner)
            .poll_close(cx)
            .map_err(|e| e.to_string())
    }
}
