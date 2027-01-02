// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;

use uuid::Uuid;

#[derive(Debug)]
pub enum WaitEvent {
    Loaded {
        instance_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Started {
        instance_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Progress {
        instance_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Paused {
        instance_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Resumed {
        instance_id: Uuid,
    },
    Seeked {
        instance_id: Uuid,
        position: Duration,
    },
    Stopped {
        instance_id: Uuid,
    },
    Completed {
        instance_id: Uuid,
    },
}

impl WaitEvent {
    pub fn id(&self) -> Uuid {
        match self {
            WaitEvent::Loaded { instance_id, .. } => *instance_id,
            WaitEvent::Started { instance_id, .. } => *instance_id,
            WaitEvent::Progress { instance_id, .. } => *instance_id,
            WaitEvent::Paused { instance_id, .. } => *instance_id,
            WaitEvent::Resumed { instance_id } => *instance_id,
            WaitEvent::Seeked { instance_id, .. } => *instance_id,
            WaitEvent::Stopped { instance_id } => *instance_id,
            WaitEvent::Completed { instance_id } => *instance_id,
        }
    }
}
