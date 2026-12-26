// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::time::Duration;

use uuid::Uuid;

use super::WaitType;

#[derive(Debug)]
pub enum WaitCommand {
    Load {
        wait_type: WaitType,
        instance_id: Uuid,
        duration: Duration,
    },
    Start {
        wait_type: WaitType,
        instance_id: Uuid,
        duration: Duration,
    },
    Pause {
        wait_type: WaitType,
        instance_id: Uuid,
    },
    Resume {
        wait_type: WaitType,
        instance_id: Uuid,
    },
    SeekTo {
        wait_type: WaitType,
        instance_id: Uuid,
        position: Duration,
    },
    SeekBy {
        wait_type: WaitType,
        instance_id: Uuid,
        amount: Duration,
        is_forward: bool,
    },
    Stop {
        wait_type: WaitType,
        instance_id: Uuid,
    },
}
