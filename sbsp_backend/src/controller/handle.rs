// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::{action::CueAction, controller::command::SeekByDirection};

use super::ControllerCommand;

#[derive(Clone)]
pub struct CueControllerHandle {
    pub(crate) command_tx: mpsc::Sender<ControllerCommand>,
}

impl CueControllerHandle {
    pub async fn send_command(&self, command: ControllerCommand) -> anyhow::Result<()> {
        self.command_tx.send(command).await?;
        Ok(())
    }

    pub async fn execute(&self, uuid: Uuid) -> anyhow::Result<()> {
        self.command_tx
            .send(ControllerCommand::Execute(uuid))
            .await?;
        Ok(())
    }

    pub async fn load(&self, uuid: Uuid) -> anyhow::Result<()> {
        self.command_tx.send(ControllerCommand::Load(uuid)).await?;
        Ok(())
    }

    pub async fn pause(&self, uuid: Uuid) -> anyhow::Result<()> {
        self.command_tx.send(ControllerCommand::Pause(uuid)).await?;
        Ok(())
    }

    pub async fn resume(&self, uuid: Uuid) -> anyhow::Result<()> {
        self.command_tx
            .send(ControllerCommand::Resume(uuid))
            .await?;
        Ok(())
    }

    pub async fn stop(&self, uuid: Uuid) -> anyhow::Result<()> {
        self.command_tx.send(ControllerCommand::Stop(uuid)).await?;
        Ok(())
    }

    pub async fn soft_stop(&self, uuid: Uuid) -> anyhow::Result<()> {
        self.command_tx
            .send(ControllerCommand::SoftStop(uuid))
            .await?;
        Ok(())
    }

    pub async fn hard_stop(&self, uuid: Uuid) -> anyhow::Result<()> {
        self.command_tx
            .send(ControllerCommand::HardStop(uuid))
            .await?;
        Ok(())
    }

    pub async fn seek_to(&self, uuid: Uuid, position: Duration) -> anyhow::Result<()> {
        self.command_tx
            .send(ControllerCommand::SeekTo(uuid, position))
            .await?;
        Ok(())
    }

    pub async fn seek_by(
        &self,
        uuid: Uuid,
        amount: Duration,
        direction: SeekByDirection,
    ) -> anyhow::Result<()> {
        self.command_tx
            .send(ControllerCommand::SeekBy(uuid, amount, direction))
            .await?;
        Ok(())
    }

    pub async fn pause_all(&self) -> anyhow::Result<()> {
        self.command_tx.send(ControllerCommand::PauseAll).await?;
        Ok(())
    }

    pub async fn resume_all(&self) -> anyhow::Result<()> {
        self.command_tx.send(ControllerCommand::ResumeAll).await?;
        Ok(())
    }

    pub async fn stop_all(&self) -> anyhow::Result<()> {
        self.command_tx.send(ControllerCommand::StopAll).await?;
        Ok(())
    }

    pub async fn soft_stop_all(&self) -> anyhow::Result<()> {
        self.command_tx.send(ControllerCommand::SoftStopAll).await?;
        Ok(())
    }

    pub async fn hard_stop_all(&self) -> anyhow::Result<()> {
        self.command_tx.send(ControllerCommand::HardStopAll).await?;
        Ok(())
    }

    pub async fn perform_action(&self, uuid: Uuid, action: CueAction) -> anyhow::Result<()> {
        self.command_tx
            .send(ControllerCommand::PerformAction(uuid, action))
            .await?;
        Ok(())
    }
}
