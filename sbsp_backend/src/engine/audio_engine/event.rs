// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;
use uuid::Uuid;

use crate::controller::state::AudioStateParam;

#[derive(Debug)]
pub enum AudioEngineEvent {
    Loaded {
        instance_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Started {
        instance_id: Uuid,
        position: Duration,
        duration: Duration,
        initial_params: AudioStateParam,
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
    Stopping {
        instance_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Stopped {
        instance_id: Uuid,
    },
    Completed {
        instance_id: Uuid,
    },
    StateParamUpdated {
        instance_id: Uuid,
        params: AudioStateParam,
    },
    Error {
        instance_id: Uuid,
        error: String,
    },
    AudioOutputFallback {
        device: bool,
        config: bool,
    },
}
