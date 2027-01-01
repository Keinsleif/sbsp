// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The browser's counterpart of `link.rs`: the same calls for the UI, but
//! each one is turned into the host's commands and queued for the
//! connection, instead of going to a `BackendHandle`. The connection
//! itself (`remote::web_backend`) writes the queue to the WebSocket and
//! puts what the host sends into the event queue and the level here.

use std::sync::{Arc, Mutex};

use iced::futures::channel::mpsc::UnboundedSender;
use sbsp_backend::{
    api::{FileList, WsCommand, client::ClientEvent},
    asset_processor::AssetProcessorCommand,
    controller::ControllerCommand,
    level::SharedLevel,
    manager::ModelCommand,
};
use tokio::sync::{broadcast, watch};

use super::PortEvent;

/// A receiving end that is handed to its subscription once, and comes back
/// when the subscription ends.
pub type Handoff<R> = Arc<Mutex<Option<R>>>;

#[derive(Clone)]
pub struct Link {
    /// Commands for the host, in order.
    commands: UnboundedSender<WsCommand>,
    events: Handoff<broadcast::Receiver<ClientEvent>>,
    level: SharedLevel,
    /// Which connection this is; the event subscription is keyed on it.
    id: u64,
}

impl Link {
    pub fn new(
        commands: UnboundedSender<WsCommand>,
        events: broadcast::Receiver<ClientEvent>,
        level: SharedLevel,
        id: u64,
    ) -> Self {
        Self {
            commands,
            events: Arc::new(Mutex::new(Some(events))),
            level,
            id,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// Queues the commands, in order. Fails when the connection is gone.
    pub(crate) fn push(&self, commands: Vec<WsCommand>) -> anyhow::Result<()> {
        for command in commands {
            self.commands
                .unbounded_send(command)
                .map_err(|_| anyhow::anyhow!("The connection is closed."))?;
        }
        Ok(())
    }

    pub fn send(
        &self,
        controls: Vec<ControllerCommand>,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static {
        let result = self.push(controls.into_iter().map(WsCommand::Control).collect());
        async move { result }
    }

    pub fn edit(
        &self,
        edit: ModelCommand,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static {
        let result = self.push(vec![WsCommand::Model(Box::new(edit))]);
        async move { result }
    }

    pub fn request_asset(
        &self,
        path: std::path::PathBuf,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static {
        let result = self.push(vec![WsCommand::AssetProcessor(
            AssetProcessorCommand::RequestFileAssetData { path },
        )]);
        async move { result }
    }

    pub fn request_state_sync(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        if let Err(e) = self.push(vec![WsCommand::RequestSyncState]) {
            log::debug!("state sync request dropped: {e}");
        }
        async {}
    }

    pub fn stream_level(
        &self,
        enabled: bool,
    ) -> impl std::future::Future<Output = ()> + Send + 'static {
        if let Err(e) = self.push(vec![WsCommand::SubscribeLevel { enabled }]) {
            log::debug!("level stream request dropped: {e}");
        }
        async {}
    }

    pub fn level(&self) -> Option<(f32, f32)> {
        Some(self.level.get())
    }

    /// The browser only follows a show; the host owns it, and there is
    /// nothing here to save.
    pub fn is_modified(&self) -> bool {
        false
    }

    /// Every event the host sends, as they arrive, with the number of the
    /// connection it is from. When events were dropped on the way, the host
    /// is asked for its state again, and the answer comes among them.
    pub fn events(&self) -> iced::Subscription<(u64, PortEvent)> {
        struct Source(
            Handoff<broadcast::Receiver<ClientEvent>>,
            u64,
            UnboundedSender<WsCommand>,
        );

        // Keyed on the connection, so a new one is listened to anew.
        impl std::hash::Hash for Source {
            fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
                "sbsp-web-events".hash(state);
                self.1.hash(state);
            }
        }

        iced::Subscription::run_with(
            Source(self.events.clone(), self.id, self.commands.clone()),
            |Source(slot, id, commands)| {
                let slot = slot.clone();
                let id = *id;
                let commands = commands.clone();
                let receiver = slot.lock().ok().and_then(|mut slot| slot.take());
                iced::stream::channel(64, async move |mut output| {
                    use iced::futures::SinkExt;

                    let Some(receiver) = receiver else {
                        // Already listened to; nothing more to hand out.
                        return std::future::pending::<()>().await;
                    };
                    let mut guard = Restore(slot, Some(receiver));
                    loop {
                        let received = guard.1.as_mut().unwrap().recv().await;
                        match received {
                            Ok(event) => {
                                if output
                                    .send((id, PortEvent::from_client_event(event)))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                log::warn!(
                                    "Backend event subscriber lagged, skipped {skipped} events"
                                );
                                // The host's answer comes among the events, so
                                // reading goes on.
                                if commands
                                    .unbounded_send(WsCommand::RequestFullShowState)
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                    }
                })
            },
        )
    }
}

/// Puts a receiving end back where it was handed from, when the
/// subscription that had it ends.
struct Restore<R>(Handoff<R>, Option<R>);

impl<R> Drop for Restore<R> {
    fn drop(&mut self) {
        if let (Ok(mut slot), Some(receiver)) = (self.0.lock(), self.1.take()) {
            *slot = Some(receiver);
        }
    }
}

/// The lists of files the host sends, as they arrive, with the number of
/// the connection they are from. Keyed on it, so a new connection is
/// listened to anew.
pub fn file_lists(
    slot: Handoff<watch::Receiver<Vec<FileList>>>,
    id: u64,
) -> iced::Subscription<Vec<FileList>> {
    struct Source(Handoff<watch::Receiver<Vec<FileList>>>, u64);

    impl std::hash::Hash for Source {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            "sbsp-web-file-lists".hash(state);
            self.1.hash(state);
        }
    }

    iced::Subscription::run_with(Source(slot, id), |Source(slot, _)| {
        let slot = slot.clone();
        let receiver = slot.lock().ok().and_then(|mut slot| slot.take());
        iced::stream::channel(8, async move |mut output| {
            use iced::futures::SinkExt;

            let Some(receiver) = receiver else {
                // Already listened to; nothing more to hand out.
                return std::future::pending::<()>().await;
            };
            let mut guard = Restore(slot, Some(receiver));
            while guard.1.as_mut().unwrap().changed().await.is_ok() {
                let list = guard.1.as_mut().unwrap().borrow_and_update().clone();
                if output.send(list).await.is_err() {
                    break;
                }
            }
        })
    })
}
