// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

pub mod hotkey;
#[cfg(any(feature = "host", feature = "remote"))]
pub mod manager;
#[cfg(all(client, not(feature = "remote")))]
pub mod web_manager;
#[cfg(all(client, not(feature = "remote")))]
pub mod manager {
    pub use super::web_manager::*;
}

use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};
use unic_langid::LanguageIdentifier;

use hotkey::HotkeySettings;
use sbsp_backend::{
    BackendAudioSettings, BackendSettings,
    model::{
        cue::{
            Cue, CueChain, CueColor, CueCursorAdvanceTriggerOverride, CueParam, FadeCueParam,
            LoadCueParam, PauseCueParam, StartCueParam, StopCueParam, Uuid, WaitCueParam,
            audio::{AudioCueParam, Easing, FadeParam, SoundType},
            group::{GroupCueParamBase, GroupMode},
        },
        de_compat::de_duration_or_f64_secs,
        units::{Decibels, EasingPower, Pan},
    },
};

use crate::theme::ThemeMode;

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GlobalHostSettings {
    pub general: GeneralSettings,
    #[serde(default)]
    pub audio: AudioHardwareSettings,
    pub appearance: AppearanceSettings,
    pub hotkey: HotkeySettings,
    pub template: TemplateSettings,
    pub name_format: NameFormatSettings,
}

impl From<&GlobalHostSettings> for BackendSettings {
    fn from(from: &GlobalHostSettings) -> BackendSettings {
        BackendSettings {
            copy_assets_when_add: from.general.copy_assets_when_add,
            audio: BackendAudioSettings {
                device_id: from.audio.device_id.clone(),
                channel_count: from.audio.channel_count,
                sample_rate: from.audio.sample_rate,
                buffer_size: from.audio.buffer_size,
            },
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct GlobalRemoteSettings {
    pub general: GeneralSettings,
    pub appearance: AppearanceSettings,
    pub hotkey: HotkeySettings,
    pub template: TemplateSettings,
    pub name_format: NameFormatSettings,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GeneralSettings {
    pub lock_cursor_to_selection: bool,
    pub copy_assets_when_add: bool,
    #[serde(deserialize_with = "de_duration_or_f64_secs")]
    pub seek_amount: Duration,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            lock_cursor_to_selection: true,
            copy_assets_when_add: false,
            seek_amount: Duration::from_secs(5),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AudioHardwareSettings {
    pub device_id: Option<String>,
    pub channel_count: Option<u16>,
    pub sample_rate: Option<u32>,
    pub buffer_size: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AppearanceSettings {
    pub language: Option<LanguageIdentifier>,
    pub dark_mode: ThemeMode,
    pub hide_controls: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TemplateSettings {
    pub audio: Cue,
    pub wait: Cue,
    pub fade: Cue,
    pub start: Cue,
    pub stop: Cue,
    pub pause: Cue,
    pub load: Cue,
    pub group: Cue,
}

fn template_with_params(params: CueParam) -> Cue {
    Cue {
        id: Uuid::nil(),
        number: "".to_string(),
        name: None,
        notes: "".to_string(),
        color: CueColor::None,
        pre_wait: Duration::ZERO,
        chain: CueChain::DoNotChain,
        treat_stop_as_completed: false,
        cursor_advance_trigger_override: CueCursorAdvanceTriggerOverride::None,
        parent_id: None,
        params,
    }
}

impl Default for TemplateSettings {
    fn default() -> Self {
        Self {
            audio: template_with_params(CueParam::Audio(AudioCueParam {
                target: PathBuf::new(),
                start_time: None,
                fade_in_param: None,
                end_time: None,
                fade_out_param: None,
                volume: Decibels::IDENTITY,
                pan: Pan::CENTER,
                repeat: false,
                sound_type: SoundType::Streaming,
                envelope: Vec::new(),
            })),
            wait: template_with_params(CueParam::Wait(WaitCueParam {
                duration: Duration::from_secs(5),
            })),
            fade: template_with_params(CueParam::Fade(FadeCueParam {
                target: Uuid::nil(),
                volume: Decibels::IDENTITY,
                fade_param: FadeParam {
                    duration: Duration::from_secs(3),
                    easing: Easing::InOutPow(EasingPower::QUAD),
                },
                stop_target_on_complete: false,
            })),
            start: template_with_params(CueParam::Start(StartCueParam {
                target: Uuid::nil(),
            })),
            stop: template_with_params(CueParam::Stop(StopCueParam {
                target: Uuid::nil(),
                hard: false,
            })),
            pause: template_with_params(CueParam::Pause(PauseCueParam {
                target: Uuid::nil(),
            })),
            load: template_with_params(CueParam::Load(LoadCueParam {
                target: Uuid::nil(),
            })),
            group: template_with_params(CueParam::Group {
                base: GroupCueParamBase {
                    mode: GroupMode::Playlist { repeat: true },
                },
                children: Vec::new(),
            }),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct NameFormatSettings {
    pub audio: String,
    pub wait: String,
    pub fade: String,
    pub start: String,
    pub stop: String,
    pub pause: String,
    pub load: String,
    pub group: String,
}

impl Default for NameFormatSettings {
    fn default() -> Self {
        Self {
            audio: "{filename}".into(),
            wait: "Wait {duration}".into(),
            fade: "Fade {targetName}".into(),
            start: "Start {targetName}".into(),
            stop: "Stop {targetName}".into(),
            pause: "Pause {targetName}".into(),
            load: "Load {targetName}".into(),
            group: "Group".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_numeric_seek_amount_is_read() {
        let general: GeneralSettings = serde_json::from_str(r#"{"seekAmount": 5.5}"#).unwrap();
        assert_eq!(general.seek_amount, Duration::from_millis(5500));
    }
}
