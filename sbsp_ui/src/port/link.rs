// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! What the host's and the remote's backends have in common: a
//! `BackendHandle` (the host's in-process one, or the remote's, which sends
//! the same calls over the websocket) and the broadcast of its events. The
//! UI sends playback commands and model edits and listens to events through
//! this, whichever side it runs on.

use std::sync::{Arc, Mutex};

use super::LinkEvent;
use sbsp_backend::{
    BackendHandle, api::client::ClientEvent, controller::ControllerCommand, event::BackendEvent,
    manager::ModelCommand,
};
use tokio::sync::broadcast;

/// Where a link's events come from. The host's are the backend's own; a
/// remote's are what the connection passes on, which include the snapshots
/// it asked the host for.
pub enum EventSource {
    Host(broadcast::Receiver<BackendEvent>),
    Remote(broadcast::Receiver<ClientEvent>),
}

pub struct Link {
    handle: BackendHandle,
    event_rx_slot: Arc<Mutex<Option<EventSource>>>,
    /// Which connection this is (0 for the host's one backend). A remote
    /// connects more than once; the event subscription is keyed on this.
    id: u64,
}

impl Link {
    pub fn new(handle: BackendHandle, events: EventSource, id: u64) -> Self {
        Self {
            handle,
            event_rx_slot: Arc::new(Mutex::new(Some(events))),
            id,
        }
    }

    /// Which connection this is (see `new`).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// A cloned handle for issuing calls from a detached `Task`, since
    /// the port itself usually lives behind `&self`/`&mut self` on `App`.
    pub fn handle(&self) -> BackendHandle {
        self.handle.clone()
    }

    /// Sends playback commands in order. Stops at the first failure, since
    /// a failed send means the controller is gone and the rest would fail
    /// the same way.
    ///
    /// The returned future owns what it needs (a cloned handle), so it can
    /// be handed straight to `Task::perform` without borrowing `self`.
    pub fn send(
        &self,
        controls: Vec<ControllerCommand>,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static {
        let handle = self.handle.controller_handle.clone();
        async move {
            for control in controls {
                handle.send_command(control).await?;
            }
            Ok(())
        }
    }

    /// Applies a model edit. The result comes back as `CueListUpdated`
    /// (and `CueRemoved`), like any other change; this only reports
    /// whether the backend took the command.
    pub fn edit(
        &self,
        edit: ModelCommand,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static {
        let handle = self.handle.clone();
        async move {
            let model = &handle.model_handle;
            model.send_command(edit).await
        }
    }

    /// Whether the show has changes that were not saved.
    pub fn is_modified(&self) -> bool {
        self.handle.model_handle.is_modified()
    }

    /// Asks the asset processor to analyze `path` (metadata, waveform,
    /// peak). The answer comes back later as `AssetMetadata`/`AssetResult`
    /// events, so this only reports whether the request was queued.
    pub fn request_asset(
        &self,
        path: std::path::PathBuf,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static {
        let processor = self.handle.asset_processor_handle.clone();
        async move { processor.request_file_asset_data(path).await }
    }

    /// Asks for a `SyncState` event (where every playing cue is now), which
    /// corrects the positions the UI works out in between.
    pub fn request_state_sync(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let handle = self.handle.clone();
        async move { handle.request_state_sync().await }
    }

    /// Asks the host to send its output level (a remote's; the host reads
    /// its own engine, so for it this does nothing).
    pub fn stream_level(
        &self,
        enabled: bool,
    ) -> impl std::future::Future<Output = ()> + Send + 'static {
        let handle = self.handle.clone();
        async move { handle.stream_level(enabled).await }
    }

    /// The engine's current peak level per channel, if there is an audio
    /// output to measure. Cheap (two atomic loads), so the UI can poll it
    /// every frame.
    pub fn level(&self) -> Option<(f32, f32)> {
        self.handle.level_meter.as_ref().map(|level| level.get())
    }

    /// A `Subscription` streaming every backend event. Safe to return
    /// (recomputed) from `subscription()` on every call: `Source`'s `Hash`
    /// impl is a constant, so iced treats every call as the same logical
    /// subscription and only spawns the listener once.
    pub fn events(&self) -> iced::Subscription<LinkEvent> {
        struct Source(Arc<Mutex<Option<EventSource>>>, u64, BackendHandle);

        // Deliberately hashes the connection's number rather than the
        // sender itself: it only needs to say "the same logical
        // subscription as last time", and to differ after a reconnect, so
        // the new connection's events are listened to.
        impl std::hash::Hash for Source {
            fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
                "sbsp-backend-events".hash(state);
                self.1.hash(state);
            }
        }

        iced::Subscription::run_with(
            Source(self.event_rx_slot.clone(), self.id, self.handle.clone()),
            |Source(rx_slot, _, handle)| {
                let rx_slot = rx_slot.clone();
                let handle = handle.clone();
                iced::stream::channel(64, async move |mut output| {
                    use iced::futures::SinkExt;

                    let Some(source) = rx_slot.lock().unwrap().take() else {
                        return;
                    };

                    match source {
                        EventSource::Host(mut rx) => loop {
                            match rx.recv().await {
                                Ok(event) => {
                                    if output.send(LinkEvent::Event(event)).await.is_err() {
                                        break;
                                    }
                                }
                                Err(broadcast::error::RecvError::Closed) => break,
                                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                    log::warn!(
                                        "Backend event subscriber lagged, skipped {skipped} events"
                                    );
                                    // The show is in this process: read it as it is.
                                    match handle.get_full_state().await {
                                        Ok(state) => {
                                            if output
                                                .send(LinkEvent::Snapshot(Box::new(state)))
                                                .await
                                                .is_err()
                                            {
                                                break;
                                            }
                                        }
                                        Err(e) => {
                                            log::warn!("Could not read the show after lag: {e}");
                                            break;
                                        }
                                    }
                                }
                            }
                        },
                        EventSource::Remote(mut rx) => loop {
                            match rx.recv().await {
                                Ok(ClientEvent::Event(event)) => {
                                    if output.send(LinkEvent::Event(event)).await.is_err() {
                                        break;
                                    }
                                }
                                Ok(ClientEvent::Snapshot(state)) => {
                                    if output.send(LinkEvent::Snapshot(state)).await.is_err() {
                                        break;
                                    }
                                }
                                Err(broadcast::error::RecvError::Closed) => break,
                                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                    log::warn!(
                                        "Backend event subscriber lagged, skipped {skipped} events"
                                    );
                                    // The host's answer comes among the events, so
                                    // reading goes on. If this snapshot is itself
                                    // dropped, the lag shows again and asks again.
                                    handle.request_resync().await;
                                }
                            }
                        },
                    }
                })
            },
        )
    }
}
