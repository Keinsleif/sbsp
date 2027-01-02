// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use std::{path::PathBuf, time::Duration};

use uuid::Uuid;

use crate::{
    action::AudioAction,
    model::{
        cue::audio::{EnvelopeSegment, FadeParam, SoundType},
        settings::ShowAudioSettings,
        units::{Decibels, Pan},
    },
};

#[derive(Debug, Clone)]
pub enum AudioCommand {
    Load {
        id: Uuid,
        data: AudioCommandData,
    },
    Play {
        id: Uuid,
        data: AudioCommandData,
    },
    Pause {
        id: Uuid,
    },
    Resume {
        id: Uuid,
    },
    SoftStop {
        id: Uuid,
    },
    HardStop {
        id: Uuid,
    },
    SeekTo {
        id: Uuid,
        position: Duration,
    },
    SeekBy {
        id: Uuid,
        amount: Duration,
        is_forward: bool,
    },
    FadeVolume {
        id: Uuid,
        volume: Decibels,
        fade_param: FadeParam,
        stop_on_complete: bool,
    },
    PerformAction {
        id: Uuid,
        action: AudioAction,
    },
    Reconfigure(ShowAudioSettings),
}

impl AudioCommand {
    pub(super) fn id(&self) -> Uuid {
        match self {
            AudioCommand::Load { id, .. } => *id,
            AudioCommand::Play { id, .. } => *id,
            AudioCommand::Pause { id } => *id,
            AudioCommand::Resume { id } => *id,
            AudioCommand::SoftStop { id } => *id,
            AudioCommand::HardStop { id } => *id,
            AudioCommand::SeekTo { id, .. } => *id,
            AudioCommand::SeekBy { id, .. } => *id,
            AudioCommand::PerformAction { id, .. } => *id,
            AudioCommand::FadeVolume { id, .. } => *id,
            AudioCommand::Reconfigure(_) => Uuid::nil(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AudioCommandData {
    pub sound_type: SoundType,
    pub filepath: PathBuf,
    pub volume: Decibels,
    pub pan: Pan,
    pub start_time: Option<Duration>,
    pub fade_in_param: Option<FadeParam>,
    pub end_time: Option<Duration>,
    pub fade_out_param: Option<FadeParam>,
    pub repeat: bool,
    pub envelope: Vec<EnvelopeSegment>,
}
