// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;

use futures_util::{StreamExt, stream};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::connect_async;

use super::{
    ClientEvent, ConnectError, FileListHandle, ServiceEntry,
    connection::{Output, establish},
    socket::{NativeSocket, TokioClock},
};
use crate::{
    BackendHandle, FullShowState,
    api::{Role, WireFormat, WsCommand},
    asset_processor::{AssetProcessorCommand, AssetProcessorHandle},
    controller::{ControllerCommand, CueControllerHandle},
    manager::{ModelCommand, ShowModelHandle},
};

type ConnectionHandles = (
    BackendHandle,
    broadcast::Receiver<ClientEvent>,
    FileListHandle,
    mpsc::Sender<()>,
    Role,
    FullShowState,
);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(25);

/// What comes through `rx`, as commands for the host.
fn commands<T: Send + 'static>(
    rx: mpsc::Receiver<T>,
    to_command: impl Fn(T) -> WsCommand + Send + 'static,
) -> stream::BoxStream<'static, WsCommand> {
    stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    })
    .map(to_command)
    .boxed()
}

pub async fn create_remote_backend(
    address: String,
    password: Option<String>,
    preferred: WireFormat,
) -> Result<ConnectionHandles, ConnectError> {
    let (output, subscriptions) = Output::channel();
    let (model_tx, model_rx) = mpsc::channel::<ModelCommand>(32);
    let (controller_tx, controller_rx) = mpsc::channel::<ControllerCommand>(32);
    let (asset_tx, asset_rx) = mpsc::channel::<AssetProcessorCommand>(32);

    let (asset_list_command_tx, asset_list_command_rx) = mpsc::channel::<()>(8);
    let asset_list_handle = FileListHandle::new(subscriptions.files, asset_list_command_tx);

    let (request_state_sync_tx, request_state_sync_rx) = mpsc::channel::<()>(8);
    let (request_resync_tx, request_resync_rx) = mpsc::channel::<()>(2);
    let (level_stream_tx, level_stream_rx) = mpsc::channel::<bool>(4);

    let (shutdown_tx, mut shutdown_rx) = mpsc::channel::<()>(1);

    // This server not supports TLS. Use proxy to support secure connection.
    let (websocket, _) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        connect_async(format!("ws://{}/ws", address)),
    )
    .await
    .map_err(|_| ConnectError::ConnectTimeout {
        address: address.clone(),
    })?
    .map_err(|e| ConnectError::Transport(e.to_string()))?;

    let mut established = establish(
        NativeSocket::new(websocket),
        TokioClock,
        password,
        preferred,
    )
    .await?;
    log::info!(
        "Authenticated with {address}; messages are in {:?}.",
        established.format()
    );
    let role = established.role();
    let full_state = established.take_state();

    let input = stream::select_all([
        commands(model_rx, |command| WsCommand::Model(Box::new(command))),
        commands(controller_rx, WsCommand::Control),
        commands(asset_rx, WsCommand::AssetProcessor),
        commands(asset_list_command_rx, |()| WsCommand::RequestAssetList),
        commands(request_state_sync_rx, |()| WsCommand::RequestSyncState),
        // One request at a time is the connection's to see to.
        commands(request_resync_rx, |()| WsCommand::RequestFullShowState),
        commands(level_stream_rx, |enabled| {
            log::info!(
                "Asking the host to {} its output level.",
                if enabled { "send" } else { "stop sending" }
            );
            WsCommand::SubscribeLevel { enabled }
        }),
    ]);
    // Whether it is asked to or its senders are gone, this ends.
    let shutdown = async move {
        shutdown_rx.recv().await;
    };
    tokio::spawn(established.run(TokioClock, input, shutdown, output));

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
            level_meter: Some(subscriptions.level),
            request_state_sync_tx: Some(request_state_sync_tx),
            state_rx: None,
            request_resync_tx: Some(request_resync_tx),
            level_stream_tx: Some(level_stream_tx),
        },
        subscriptions.events,
        asset_list_handle,
        shutdown_tx,
        role,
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
