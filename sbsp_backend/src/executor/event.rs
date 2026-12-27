// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;
use uuid::Uuid;

use crate::controller::state::StateParam;

#[derive(Debug, Clone)]
pub enum ExecutorEvent {
    Loaded {
        cue_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Triggered {
        cue_id: Uuid,
    },
    PreWaitStarted {
        cue_id: Uuid,
        duration: Duration,
    },
    PreWaitProgress {
        cue_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    PreWaitPaused {
        cue_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    PreWaitResumed {
        cue_id: Uuid,
    },
    PreWaitCompleted {
        cue_id: Uuid,
    },
    Started {
        cue_id: Uuid,
        position: Duration,
        duration: Duration,
        initial_params: StateParam,
    },
    Progress {
        cue_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Paused {
        cue_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Resumed {
        cue_id: Uuid,
    },
    Seeked {
        cue_id: Uuid,
        position: Duration,
    },
    Stopping {
        cue_id: Uuid,
        position: Duration,
        duration: Duration,
    },
    Stopped {
        cue_id: Uuid,
    },
    Completed {
        cue_id: Uuid,
    },
    StateParamUpdated {
        cue_id: Uuid,
        params: StateParam,
    },
    Error {
        cue_id: Uuid,
        error: String,
    },
    AudioOutputFallback {
        device: bool,
        config: bool,
    },
}
