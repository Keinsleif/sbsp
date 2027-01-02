// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use super::*;
use crate::controller::state::AudioStateParam;
use std::time::Duration;

const fn ms(s: u64) -> Duration {
    Duration::from_millis(s)
}

fn synced(position: u64, status: PlaybackStatus, last_synced_at: Timestamp) -> SyncedCue {
    SyncedCue {
        position: Duration::from_millis(position),
        status,
        last_synced_at,
    }
}

fn active(
    cue_id: Uuid,
    position: u64,
    duration: u64,
    status: PlaybackStatus,
    params: StateParam,
) -> ActiveCue {
    ActiveCue {
        cue_id,
        position: Duration::from_millis(position),
        duration: Duration::from_millis(duration),
        status,
        params,
    }
}

#[test]
fn stopped_cue_reports_last_synced_position_unchanged() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(5000, PlaybackStatus::Paused, t0));
    state.active_cues.insert(
        id,
        active(id, 5000, 10000, PlaybackStatus::Paused, StateParam::None),
    );

    let later = t0 + Duration::from_secs(3);
    assert_eq!(state.get_position(id, later), Some(ms(5000)));
}

#[test]
fn playing_cue_extrapolates_elapsed_time() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(2000, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        id,
        active(id, 2000, 10000, PlaybackStatus::Playing, StateParam::None),
    );

    let later = t0 + Duration::from_secs(1);
    assert_eq!(state.get_position(id, later), Some(ms(3000)));
}

#[test]
fn playing_cue_clamps_to_duration_when_not_repeating() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(9500, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        id,
        active(id, 9500, 1000, PlaybackStatus::Playing, StateParam::None),
    );

    let later = t0 + Duration::from_secs(5);
    assert_eq!(state.get_position(id, later), Some(ms(1000)));
}

#[test]
fn repeating_audio_cue_wraps_around_duration() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(9000, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        id,
        active(
            id,
            9000,
            10000,
            PlaybackStatus::Playing,
            StateParam::Audio(AudioStateParam {
                repeating: true,
                volume: Default::default(),
            }),
        ),
    );

    // 9.0 + 3.0 elapsed = 12.0, wraps to 2.0 over a 10.0 duration.
    let later = t0 + Duration::from_secs(3);
    assert_eq!(state.get_position(id, later), Some(ms(2000)));
}

#[test]
fn latency_is_halved_and_added() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    let sync = SyncData {
        latency: ms(200),
        cues: vec![active(
            id,
            0,
            10000,
            PlaybackStatus::Playing,
            StateParam::None,
        )],
    };
    state.handle_sync_event(&sync, t0);

    assert_eq!(state.get_position(id, t0), Some(ms(100)));
}

#[test]
fn zero_duration_does_not_extrapolate() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(1000, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        id,
        active(id, 1000, 0, PlaybackStatus::Playing, StateParam::None),
    );

    let later = t0 + Duration::from_secs(5);
    assert_eq!(state.get_position(id, later), Some(ms(1000)));
}

#[test]
fn get_position_none_when_not_synced() {
    let state = PlaybackState::new();
    assert_eq!(state.get_position(Uuid::new_v4(), Timestamp::ZERO), None);
}

#[test]
fn calculate_position_creates_missing_active_cue() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(4000, PlaybackStatus::Paused, t0));

    let positions = state.calculate_position(true, t0);

    assert_eq!(positions.get(&id), Some(&ms(4000)));
    assert!(state.active_cues.contains_key(&id));
}

#[test]
fn calculate_position_updates_active_cue_when_requested() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(2000, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        id,
        active(id, 2000, 10000, PlaybackStatus::Playing, StateParam::None),
    );

    let later = t0 + Duration::from_secs(1);
    state.calculate_position(true, later);

    assert_eq!(state.active_cues[&id].position, ms(3000));
}

#[test]
fn calculate_position_leaves_active_cue_when_not_requested() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(2000, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        id,
        active(id, 2000, 10000, PlaybackStatus::Playing, StateParam::None),
    );

    let later = t0 + Duration::from_secs(1);
    state.calculate_position(false, later);

    assert_eq!(state.active_cues[&id].position, ms(2000));
}

#[test]
fn update_replaces_from_show_state_snapshot() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(Uuid::new_v4(), synced(1000, PlaybackStatus::Playing, t0));

    let mut show_state = ShowState::new();
    show_state.active_cues.insert(
        id,
        active(id, 7000, 20000, PlaybackStatus::Paused, StateParam::None),
    );

    state.update(&show_state, t0);

    assert_eq!(state.synced_data.len(), 1);
    assert!(state.synced_data.contains_key(&id));
    assert_eq!(state.synced_data[&id].position, ms(7000));
}

/// A state with one cue playing from `position` at `t0`.
fn playing(id: Uuid, position: u64, t0: Timestamp) -> PlaybackState {
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(position, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        id,
        active(
            id,
            position,
            10000,
            PlaybackStatus::Playing,
            StateParam::None,
        ),
    );
    state
}

fn sync_of(cues: Vec<ActiveCue>) -> SyncData {
    SyncData {
        latency: Duration::ZERO,
        cues,
    }
}

#[test]
fn a_resync_is_planned_by_the_size_of_the_difference() {
    assert_eq!(
        plan_resync(ms(3000), ms(3100), ms(10000), false),
        Resync::Keep
    );
    assert_eq!(
        plan_resync(ms(3000), ms(2900), ms(10000), false),
        Resync::Keep
    );
    assert_eq!(
        plan_resync(ms(3000), ms(3500), ms(10000), false),
        Resync::Slew {
            offset: ms(500),
            is_ahead: false
        }
    );
    assert_eq!(
        plan_resync(ms(3000), ms(4000), ms(10000), false),
        Resync::Snap
    );
    assert_eq!(
        plan_resync(ms(3000), ms(1000), ms(10000), false),
        Resync::Snap
    );
    assert_eq!(
        plan_resync(ms(3000), ms(2500), ms(10000), false),
        Resync::Slew {
            offset: ms(500),
            is_ahead: true
        }
    );
}

#[test]
fn a_repeating_cue_is_compared_the_short_way_around() {
    // 9.9 shown, the host at 0.1 of a 10.0 loop: 0.2 apart, not 9.8.
    let res = plan_resync(ms(9900), ms(100), ms(10000), true);
    assert!(
        matches!(res, Resync::Slew { offset, is_ahead: false } if offset == ms(200)),
        "expected Slew {{ offset: 200ms, is_ahead: false }}, got {res:?}"
    );

    // Not repeating, the same numbers are far apart.
    assert_eq!(
        plan_resync(ms(9900), ms(100), ms(10000), false),
        Resync::Snap
    );

    // The other way across the end of the loop.
    assert_eq!(
        plan_resync(ms(100), ms(9900), ms(10000), true),
        Resync::Slew {
            offset: ms(200),
            is_ahead: true
        }
    );
}

#[test]
fn a_sync_makes_the_active_cues_what_the_host_has() {
    let (gone, kept, new) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let t0 = Timestamp::ZERO;
    let mut state = playing(gone, 1000, t0);
    state
        .synced_data
        .insert(kept, synced(2000, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        kept,
        active(kept, 2000, 10000, PlaybackStatus::Playing, StateParam::None),
    );

    let sync = sync_of(vec![
        active(kept, 2000, 10000, PlaybackStatus::Paused, StateParam::None),
        active(new, 4000, 8000, PlaybackStatus::Loaded, StateParam::None),
    ]);
    state.handle_sync_event(&sync, t0);

    assert!(!state.active_cues.contains_key(&gone));
    assert!(!state.synced_data.contains_key(&gone));
    assert_eq!(state.active_cues[&kept].status, PlaybackStatus::Paused);
    assert_eq!(state.synced_data[&kept].status, PlaybackStatus::Paused);
    assert_eq!(state.active_cues[&new].duration, ms(8000));
    assert_eq!(state.synced_data[&new].position, ms(4000));
}

#[test]
fn a_sync_with_no_cues_still_takes_in_the_latency() {
    let mut state = PlaybackState::new();
    state.handle_sync_event(
        &SyncData {
            latency: ms(300),
            cues: Vec::new(),
        },
        Timestamp::ZERO,
    );
    assert_eq!(state.latency, ms(300));
}

#[test]
fn a_close_sync_leaves_the_position_shown_alone() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = playing(id, 2000, t0);
    let t1 = t0 + Duration::from_secs(1);

    // 3.0 is shown; the host says 3.05.
    let sync = sync_of(vec![active(
        id,
        3050,
        10000,
        PlaybackStatus::Playing,
        StateParam::None,
    )]);
    state.handle_sync_event(&sync, t1);

    assert_eq!(state.get_position(id, t1).unwrap(), ms(3000));
    assert_eq!(
        state.get_position(id, t1 + Duration::from_secs(1)).unwrap(),
        ms(4000),
    );
}

#[test]
fn a_middling_difference_fades_out_without_going_back() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = playing(id, 2000, t0);
    let t1 = t0 + ms(1000);

    // 3.0 is shown; the host says 3.5.
    let sync = sync_of(vec![active(
        id,
        3500,
        10000,
        PlaybackStatus::Playing,
        StateParam::None,
    )]);
    state.handle_sync_event(&sync, t1);

    // What was shown does not jump.
    assert_eq!(state.get_position(id, t1).unwrap(), ms(3000));
    // Half-way through the fade: 3.5 + 1.0 elapsed - 0.5 * 0.5.
    let half = state.get_position(id, t1 + ms(1000)).unwrap();
    assert_eq!(half, ms(4250));
    // After it, the host's position and the time since.
    let after = state.get_position(id, t1 + Duration::from_secs(2)).unwrap();
    assert_eq!(after, ms(5500));
    // Never back.
    assert!(ms(3000) < half && half < after);
}

#[test]
fn a_big_difference_is_taken_at_once() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = playing(id, 2000, t0);
    let t1 = t0 + Duration::from_secs(1);

    let sync = sync_of(vec![active(
        id,
        6000,
        10000,
        PlaybackStatus::Playing,
        StateParam::None,
    )]);
    state.handle_sync_event(&sync, t1);

    assert_eq!(state.get_position(id, t1).unwrap(), ms(6000));
    assert!(state.corrections.is_empty());
}

#[test]
fn a_new_base_cancels_what_was_left_of_a_fade() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = playing(id, 2000, t0);
    let t1 = t0 + Duration::from_secs(1);
    let sync = sync_of(vec![active(
        id,
        3500,
        10000,
        PlaybackStatus::Playing,
        StateParam::None,
    )]);
    state.handle_sync_event(&sync, t1);

    // A seek takes a new base a moment later.
    let t2 = t1 + Duration::from_millis(500);
    state.handle_cue_state_event(
        &CueStatusEventParam::Seeked {
            cue_id: id,
            position: ms(8000),
        },
        t2,
    );

    assert_eq!(state.get_position(id, t2).unwrap(), ms(8000));
}

fn audio(repeating: bool) -> StateParam {
    StateParam::Audio(AudioStateParam {
        repeating,
        volume: Default::default(),
    })
}

/// A 10 second cue playing from 1.0 at `t0`, repeating.
fn repeating_from_one(id: Uuid, t0: Timestamp) -> PlaybackState {
    let mut state = PlaybackState::new();
    state
        .synced_data
        .insert(id, synced(1000, PlaybackStatus::Playing, t0));
    state.active_cues.insert(
        id,
        active(id, 1000, 10000, PlaybackStatus::Playing, audio(true)),
    );
    state
}

#[test]
fn turning_repeat_off_keeps_the_position_when_a_fade_crosses_the_end() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = repeating_from_one(id, t0);
    state.synced_data.get_mut(&id).unwrap().position = ms(9000);
    state.corrections.insert(
        id,
        Correction {
            offset: ms(1600),
            is_ahead: true,
            synced_at: t0,
        },
    );

    // Half a second in, 1.2 of the 1.6 is left: 9.5 + 1.2 wraps to 0.7.
    let t1 = t0 + ms(500);
    assert_eq!(state.get_position(id, t1).unwrap(), ms(700));

    state.handle_cue_state_event(
        &CueStatusEventParam::StateParamUpdated {
            cue_id: id,
            params: audio(false),
        },
        t1,
    );
    assert_eq!(state.get_position(id, t1).unwrap(), ms(700));
    assert_eq!(state.get_position(id, t1 + ms(500)).unwrap(), ms(1200));
}

#[test]
fn turning_repeat_off_drops_a_fade_without_moving() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = repeating_from_one(id, t0);
    state.corrections.insert(
        id,
        Correction {
            offset: ms(500),
            is_ahead: false,
            synced_at: t0,
        },
    );

    // A second in, half of the fade (SLEW is 2 s) is left: -0.25.
    let t1 = t0 + Duration::from_secs(1);
    assert_eq!(state.get_position(id, t1).unwrap(), ms(1750));

    state.handle_cue_state_event(
        &CueStatusEventParam::StateParamUpdated {
            cue_id: id,
            params: audio(false),
        },
        t1,
    );
    assert!(state.corrections.is_empty());
    assert_eq!(state.get_position(id, t1).unwrap(), ms(1750));
    assert_eq!(state.get_position(id, t1 + ms(500)).unwrap(), ms(2250));
}

#[test]
fn a_volume_change_leaves_the_base_alone() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = repeating_from_one(id, t0);

    let t1 = t0 + Duration::from_secs(21);
    state.handle_cue_state_event(
        &CueStatusEventParam::StateParamUpdated {
            cue_id: id,
            params: StateParam::Audio(AudioStateParam {
                repeating: true,
                volume: Default::default(),
            }),
        },
        t1,
    );

    assert_eq!(state.synced_data[&id].last_synced_at, t0);
    assert_eq!(state.synced_data[&id].position, ms(1000));
}

#[test]
fn latency_change_preserves_displayed_position_on_keep() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();

    // first sync: position=3.0, RTT=400ms -> display: 3.200
    state.handle_sync_event(
        &SyncData {
            latency: ms(400),
            cues: vec![active(
                id,
                3000,
                10000,
                PlaybackStatus::Playing,
                StateParam::None,
            )],
        },
        t0,
    );
    assert_eq!(state.get_position(id, t0).unwrap(), ms(3200));

    // second sync: position=3.0, RTT=324ms -> target=3.162 (diff=-0.038 < DEADBAND -> Keep)
    state.handle_sync_event(
        &SyncData {
            latency: ms(324),
            cues: vec![active(
                id,
                3000,
                10000,
                PlaybackStatus::Playing,
                StateParam::None,
            )],
        },
        t0,
    );

    assert_eq!(state.latency, ms(324));
    assert_eq!(state.get_position(id, t0).unwrap(), ms(3200));
    assert_eq!(
        state.get_position(id, t0 + Duration::from_secs(1)).unwrap(),
        ms(4200)
    );
}

#[test]
fn zero_duration_cue_does_not_add_latency_on_events() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state.latency = ms(200);

    // PreWaitStarted
    state.handle_cue_state_event(
        &CueStatusEventParam::PreWaitStarted {
            cue_id: id,
            duration: ms(0),
        },
        t0,
    );
    assert_eq!(state.get_position(id, t0), Some(ms(0)));
    assert_eq!(state.active_cues[&id].position, ms(0));

    // Started
    state.handle_cue_state_event(
        &CueStatusEventParam::Started {
            cue_id: id,
            position: ms(0),
            duration: ms(0),
            params: StateParam::None,
        },
        t0,
    );
    assert_eq!(state.get_position(id, t0), Some(ms(0)));
    assert_eq!(state.active_cues[&id].position, ms(0));

    // Seeked
    state.handle_cue_state_event(
        &CueStatusEventParam::Seeked {
            cue_id: id,
            position: ms(0),
        },
        t0,
    );
    assert_eq!(state.get_position(id, t0), Some(ms(0)));
    assert_eq!(state.active_cues[&id].position, ms(0));

    // PreWaitPaused -> PreWaitResumed
    state.handle_cue_state_event(
        &CueStatusEventParam::PreWaitPaused {
            cue_id: id,
            position: ms(0),
        },
        t0,
    );
    state.handle_cue_state_event(&CueStatusEventParam::PreWaitResumed { cue_id: id }, t0);
    assert_eq!(state.get_position(id, t0), Some(ms(0)));
    assert_eq!(state.active_cues[&id].position, ms(0));

    // Paused -> Resumed
    state.handle_cue_state_event(
        &CueStatusEventParam::Paused {
            cue_id: id,
            position: ms(0),
        },
        t0,
    );
    state.handle_cue_state_event(&CueStatusEventParam::Resumed { cue_id: id }, t0);
    assert_eq!(state.get_position(id, t0), Some(ms(0)));
    assert_eq!(state.active_cues[&id].position, ms(0));

    // Keep 0.0 after next sync
    state.handle_sync_event(
        &SyncData {
            latency: ms(200),
            cues: vec![active(id, 0, 0, PlaybackStatus::Playing, StateParam::None)],
        },
        t0 + Duration::from_secs(1),
    );
    assert_eq!(
        state.get_position(id, t0 + Duration::from_secs(1)),
        Some(ms(0))
    );
}

#[test]
fn a_fade_across_the_loop_start_does_not_move_the_position() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = repeating_from_one(id, t0);
    state.synced_data.get_mut(&id).unwrap().position = ms(9900);

    // 9.9 is shown; the host is past the loop point, at 0.1.
    let sync = sync_of(vec![active(
        id,
        100,
        10000,
        PlaybackStatus::Playing,
        audio(true),
    )]);
    state.handle_sync_event(&sync, t0);

    assert_eq!(state.get_position(id, t0), Some(ms(9900)));
    assert_eq!(state.get_position(id, t0 + ms(500)), Some(ms(450)));
    assert_eq!(state.get_position(id, t0 + ms(2000)), Some(ms(2100)));
}

#[test]
fn an_extreme_position_does_not_overflow() {
    let id = Uuid::new_v4();
    let t0 = Timestamp::ZERO;
    let mut state = playing(id, 2000, t0);
    state.latency = ms(200);

    state.handle_cue_state_event(
        &CueStatusEventParam::Seeked {
            cue_id: id,
            position: Duration::MAX,
        },
        t0,
    );
    assert_eq!(state.get_position(id, t0 + ms(1000)), Some(ms(10000)));

    let cue = ActiveCue {
        position: Duration::MAX,
        ..active(id, 0, 10000, PlaybackStatus::Playing, StateParam::None)
    };
    state.handle_sync_event(
        &SyncData {
            latency: ms(200),
            cues: vec![cue],
        },
        t0,
    );
    assert_eq!(state.get_position(id, t0 + ms(1000)), Some(ms(10000)));
}

#[test]
fn a_resync_snapshot_keeps_the_latency_offset() {
    let (playing, paused, unknown) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let t0 = Timestamp::ZERO;
    let mut state = PlaybackState::new();
    state.latency = ms(200);

    let mut show_state = ShowState::new();
    for (id, duration, status) in [
        (playing, 10000, PlaybackStatus::Playing),
        (paused, 10000, PlaybackStatus::Paused),
        (unknown, 0, PlaybackStatus::Playing),
    ] {
        show_state
            .active_cues
            .insert(id, active(id, 1000, duration, status, StateParam::None));
    }

    state.update(&show_state, t0);

    assert_eq!(state.get_position(playing, t0), Some(ms(1100)));
    assert_eq!(state.get_position(paused, t0), Some(ms(1000)));
    assert_eq!(state.get_position(unknown, t0), Some(ms(1000)));
}
