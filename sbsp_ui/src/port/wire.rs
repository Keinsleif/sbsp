// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! What the web build says to the host, and how it reads the answer.
//!
//! The native remote reuses the backend's handles, which send the host's
//! protocol messages as a side effect. The browser cannot link the backend
//! (audio and file code), so this does the same translation directly:
//! the UI's `Control` and `ModelEdit` become the protocol's `WsCommand`s,
//! in the order they must arrive. No I/O here; the socket is elsewhere.

use std::path::PathBuf;

use sbsp_backend::{
    api::{
        AuthInfo, WsCommand, WsFeedback,
        auth::{generate_authentication_string, generate_secret},
    },
    asset_processor::AssetProcessorCommand,
    controller::ControllerCommand,
    manager::ModelCommand,
};

/// The commands for playback controls, in order.
pub fn controls(controls: Vec<ControllerCommand>) -> Vec<WsCommand> {
    controls
        .into_iter()
        .map(|control| {
            WsCommand::Control(control)
        })
        .collect()
}

/// The commands for a model edit, in order (a new group is added first and
/// then takes its members, so it is two).
pub fn edit(edit: ModelCommand) -> Vec<WsCommand> {
    vec![WsCommand::Model(Box::new(edit))]
}

/// Asks the host to analyze an audio file.
pub fn request_asset(path: PathBuf) -> WsCommand {
    WsCommand::AssetProcessor(AssetProcessorCommand::RequestFileAssetData { path })
}

/// The answer to the host's challenge (none when no password was given).
pub fn authenticate(password: Option<&str>, auth: &AuthInfo) -> WsCommand {
    let response = password.map(|password| {
        let secret = generate_secret(&password.to_string(), &auth.salt);
        generate_authentication_string(&secret, &auth.challenge)
    });
    WsCommand::Authenticate { response }
}

pub fn encode(command: &WsCommand) -> Option<String> {
    serde_json::to_string(command).ok()
}

pub fn decode(text: &str) -> Result<WsFeedback, serde_json::Error> {
    serde_json::from_str(text)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

use super::*;
    use sbsp_backend::{manager::InsertPosition, model::cue::{Uuid, audio::Decibels}};
    use serde_json::{Value, json};

    fn a_cue() -> sbsp_backend::model::cue::Cue {
        crate::settings::TemplateSettings::default().wait
    }

    fn value(command: &WsCommand) -> Value {
        serde_json::from_str(&encode(command).unwrap()).unwrap()
    }

    #[test]
    fn controls_go_out_in_order_in_the_hosts_wire_form() {
        let id = Uuid::nil();
        let commands = controls(vec![
            ControllerCommand::Load(id),
            ControllerCommand::Execute(id),
            ControllerCommand::StopAll,
        ]);
        assert_eq!(commands.len(), 3);

        let first = value(&commands[0]);
        assert_eq!(first["type"], "control");
        assert_eq!(first["command"], "load");
        assert_eq!(first["params"], json!(id));
        assert_eq!(value(&commands[1])["command"], "execute");
        assert_eq!(value(&commands[2])["command"], "stopAll");
    }

    #[test]
    fn volume_and_repeat_are_cue_actions() {
        let id = Uuid::nil();
        let commands = controls(vec![
            ControllerCommand::set_volume(id, Decibels(-6.0)),
            ControllerCommand::toggle_repeat(id),
        ]);
        assert_eq!(value(&commands[0])["command"], "performAction");
        assert_eq!(value(&commands[1])["command"], "performAction");
    }

    #[test]
    fn a_new_group_is_added_and_then_filled() {
        let group = a_cue();
        let group_id = group.id;
        let member = Uuid::new_v4();
        let commands = edit(ModelCommand::AddGroupWithChildren {
            cue: group,
            position: InsertPosition::LAST,
            children: HashSet::from([member]),
        });
        assert_eq!(commands.len(), 2);
        assert_eq!(value(&commands[0])["command"], "addCue");
        let fill = value(&commands[1]);
        assert_eq!(fill["command"], "moveCues");
        assert_eq!(fill["params"]["position"]["target"], json!(group_id));
    }

    #[test]
    fn adding_nothing_sends_nothing_and_one_cue_is_not_a_batch() {
        let none = edit(ModelCommand::AddCues {
            cues: Vec::new(),
            position: InsertPosition::LAST,
        });
        assert!(none.is_empty());

        let one = edit(ModelCommand::AddCues {
            cues: vec![a_cue()],
            position: InsertPosition::LAST,
        });
        assert_eq!(value(&one[0])["command"], "addCue");
    }

    #[test]
    fn the_password_answers_the_challenge_the_way_the_host_checks_it() {
        let auth = AuthInfo {
            challenge: "challenge".into(),
            salt: "salt".into(),
        };
        let WsCommand::Authenticate { response } = authenticate(Some("pass"), &auth) else {
            panic!("not an authenticate command");
        };
        let secret = generate_secret(&"pass".to_string(), &auth.salt);
        assert_eq!(
            response,
            Some(generate_authentication_string(&secret, &auth.challenge))
        );

        let WsCommand::Authenticate { response } = authenticate(None, &auth) else {
            panic!("not an authenticate command");
        };
        assert_eq!(response, None);
    }

    #[test]
    fn what_the_host_sends_reads_back() {
        let text = r#"{"type":"level","data":{"left":0.5,"right":0.25}}"#;
        assert!(matches!(
            decode(text),
            Ok(WsFeedback::Level { left, right }) if left == 0.5 && right == 0.25
        ));
        assert!(decode("not json").is_err());
    }
}
