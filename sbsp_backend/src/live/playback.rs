// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The playback state a client shows: the active cues and where each one is.
//!
//! Positions are interpolated from the last sync. Every method that needs
//! the current time takes it as a [`Timestamp`] instead of reading a clock,
//! so the interpolation runs the same on every target and can be tested
//! without a real clock; the caller turns its own clock's reading into a
//! `Timestamp`.

use std::collections::{HashMap, HashSet};

use super::time::Timestamp;
use crate::{
    controller::state::{ActiveCue, PlaybackStatus, ShowState, StateParam},
    event::{CueStatusEventParam, SyncData},
    model::cue::Uuid,
};

#[derive(Debug, Clone)]
pub struct SyncedCue {
    pub position: f64,
    pub status: PlaybackStatus,
    pub last_synced_at: Timestamp,
}

/// How much of a sync's difference from what was shown is still to be
/// taken out of a cue's position, fading away linearly over `SLEW` (see
/// `plan_resync`). It belongs to the sync it was made at: once `synced_at`
/// is not the cue's `last_synced_at` any more (an event or another sync
/// took a new base), it counts for nothing.
#[derive(Debug, Clone)]
pub struct Correction {
    pub offset: f64,
    pub synced_at: Timestamp,
}

/// A sync whose position is closer than this to the one shown leaves the
/// position alone: the host's position is cut to a tenth of a second, and
/// the latency moves, so a closer difference is noise.
const DEADBAND: f64 = 0.15;
/// A difference this big (or bigger) is taken at once.
const SNAP: f64 = 1.0;
/// The seconds a difference between `DEADBAND` and `SNAP` takes to fade
/// out. `SNAP / SLEW` is how much slower than real time the position may
/// run in the meantime, so it never goes back.
const SLEW: f64 = 2.0;

#[derive(Default)]
pub struct PlaybackState {
    pub active_cues: HashMap<Uuid, ActiveCue>,
    pub synced_data: HashMap<Uuid, SyncedCue>,
    pub corrections: HashMap<Uuid, Correction>,
    pub latency: f64,
}

/// What a sync does to the position of a cue that was already running.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Resync {
    /// Keep the position being shown.
    Keep,
    /// Take the host's position at once.
    Snap,
    /// Take the host's position, and fade `offset` out.
    Slew { offset: f64 },
}

/// `target` is where the host says the cue is (its position and half the
/// latency), `predicted` where the UI shows it. For a repeating cue the
/// difference is the shortest way around the `duration`.
fn plan_resync(predicted: f64, target: f64, duration: f64, repeating: bool) -> Resync {
    let mut diff = target - predicted;
    if repeating && duration > 0.0 {
        diff = (diff + duration / 2.0).rem_euclid(duration) - duration / 2.0;
    }

    if diff.abs() < DEADBAND {
        Resync::Keep
    } else if diff.abs() < SNAP {
        Resync::Slew { offset: -diff }
    } else {
        Resync::Snap
    }
}

impl PlaybackState {
    pub fn new() -> Self {
        Self::default()
    }

    /// A periodic sync: the host's own list of active cues. Makes the active
    /// cues what it says, and takes in `latency`.
    ///
    /// A cue the host does not have is dropped, one the UI does not have is
    /// added, and the status, duration and parameters are the host's. The
    /// position of a cue that keeps running in the same status is not
    /// simply replaced: see `plan_resync`.
    pub fn handle_sync_event(&mut self, data: &SyncData, now: Timestamp) {
        self.latency = data.latency;
        let ids: HashSet<Uuid> = data.cues.iter().map(|cue| cue.cue_id).collect();
        self.synced_data.retain(|id, _| ids.contains(id));
        self.active_cues.retain(|id, _| ids.contains(id));
        self.corrections.retain(|id, _| ids.contains(id));

        for cue in &data.cues {
            let target = if is_in_flight(cue.status) && cue.duration > 0.0 {
                cue.position + data.latency / 2.0
            } else {
                cue.position
            };
            let plan = match (
                self.synced_data.get(&cue.cue_id),
                self.active_cues.get(&cue.cue_id),
            ) {
                (Some(synced), Some(active))
                    if synced.status == cue.status
                        && is_in_flight(cue.status)
                        && cue.duration > 0.0 =>
                {
                    let predicted =
                        resolve_position(synced, active, self.corrections.get(&cue.cue_id), now);
                    let repeating = matches!(cue.params, StateParam::Audio(p) if p.repeating);
                    plan_resync(predicted, target, cue.duration, repeating)
                }
                _ => Resync::Snap,
            };

            match plan {
                Resync::Keep => {
                    // The base is kept, so a change of the repeat mode
                    // has to be taken in first (see `replace_params`).
                    self.replace_params(&cue.cue_id, cue.params, now);
                    if let Some(active) = self.active_cues.get_mut(&cue.cue_id) {
                        active.duration = cue.duration;
                    }
                    continue;
                }
                Resync::Snap => {
                    self.corrections.remove(&cue.cue_id);
                }
                Resync::Slew { offset } => {
                    self.corrections.insert(
                        cue.cue_id,
                        Correction {
                            offset,
                            synced_at: now,
                        },
                    );
                }
            }

            self.synced_data.insert(
                cue.cue_id,
                SyncedCue {
                    position: target,
                    status: cue.status,
                    last_synced_at: now,
                },
            );
            self.active_cues.insert(cue.cue_id, cue.clone());
        }
    }

    // reset latency for new Connection
    pub fn reset_latency(&mut self) {
        self.latency = 0.0;
    }

    /// A full replace from a freshly (re)connected `ShowState` snapshot.
    pub fn update(&mut self, state: &ShowState, now: Timestamp) {
        let mut new_synced = HashMap::with_capacity(state.active_cues.len());
        let mut new_active = HashMap::with_capacity(state.active_cues.len());

        for (&id, active_cue) in &state.active_cues {
            new_synced.insert(
                id,
                SyncedCue {
                    position: active_cue.position,
                    status: active_cue.status,
                    last_synced_at: now,
                },
            );
            new_active.insert(id, active_cue.clone());
        }

        self.synced_data = new_synced;
        self.active_cues = new_active;
        self.corrections.clear();
    }

    /// Applies one incremental cue-status event. Each variant of
    /// `CueStatusEventParam` has its own arm.
    pub fn handle_cue_state_event(&mut self, data: &CueStatusEventParam, now: Timestamp) {
        use CueStatusEventParam as E;

        let latency = self.latency;

        match data {
            E::Triggered { .. } => {}
            E::Loaded {
                cue_id,
                position,
                duration,
            } => {
                self.corrections.remove(cue_id);
                if !self.synced_data.contains_key(cue_id) {
                    self.synced_data.insert(
                        *cue_id,
                        SyncedCue {
                            position: *position,
                            status: PlaybackStatus::Loaded,
                            last_synced_at: now,
                        },
                    );
                    self.active_cues.insert(
                        *cue_id,
                        ActiveCue {
                            cue_id: *cue_id,
                            position: *position,
                            duration: *duration,
                            status: PlaybackStatus::Loaded,
                            params: StateParam::None,
                        },
                    );
                }
            }
            E::PreWaitStarted { cue_id, duration } => {
                self.corrections.remove(cue_id);
                let adjusted = if *duration > 0.0 { latency / 2.0 } else { 0.0 };
                self.synced_data.insert(
                    *cue_id,
                    SyncedCue {
                        position: adjusted,
                        status: PlaybackStatus::PreWaiting,
                        last_synced_at: now,
                    },
                );
                self.active_cues.insert(
                    *cue_id,
                    ActiveCue {
                        cue_id: *cue_id,
                        position: adjusted,
                        duration: *duration,
                        status: PlaybackStatus::PreWaiting,
                        params: StateParam::None,
                    },
                );
            }
            E::PreWaitPaused { cue_id, position } => {
                self.corrections.remove(cue_id);
                self.synced_data.insert(
                    *cue_id,
                    SyncedCue {
                        position: *position,
                        status: PlaybackStatus::PreWaitPaused,
                        last_synced_at: now,
                    },
                );
                if let Some(active) = self.active_cues.get_mut(cue_id) {
                    active.position = *position;
                    active.status = PlaybackStatus::PreWaitPaused;
                }
            }
            E::PreWaitResumed { cue_id } => {
                self.corrections.remove(cue_id);
                let has_duration = self
                    .active_cues
                    .get(cue_id)
                    .is_some_and(|a| a.duration > 0.0);
                if let Some(target) = self.synced_data.get_mut(cue_id) {
                    target.status = PlaybackStatus::PreWaiting;
                    if has_duration {
                        target.position += latency / 2.0;
                    }
                    target.last_synced_at = now;
                }
            }
            // The backend auto-triggers the start cue; nothing to do here.
            E::PreWaitCompleted { .. } => {}
            E::Started {
                cue_id,
                position,
                duration,
                params,
            } => {
                self.corrections.remove(cue_id);
                let adjusted = if *duration > 0.0 {
                    *position + latency / 2.0
                } else {
                    *position
                };
                self.synced_data.insert(
                    *cue_id,
                    SyncedCue {
                        position: adjusted,
                        status: PlaybackStatus::Playing,
                        last_synced_at: now,
                    },
                );
                self.active_cues.insert(
                    *cue_id,
                    ActiveCue {
                        cue_id: *cue_id,
                        position: adjusted,
                        duration: *duration,
                        status: PlaybackStatus::Playing,
                        params: *params,
                    },
                );
            }
            E::Paused { cue_id, position } => {
                self.corrections.remove(cue_id);
                self.synced_data.insert(
                    *cue_id,
                    SyncedCue {
                        position: *position,
                        status: PlaybackStatus::Paused,
                        last_synced_at: now,
                    },
                );
                if let Some(active) = self.active_cues.get_mut(cue_id) {
                    active.position = *position;
                    active.status = PlaybackStatus::Paused;
                }
            }
            E::Resumed { cue_id } => {
                self.corrections.remove(cue_id);
                let has_duration = self
                    .active_cues
                    .get(cue_id)
                    .is_some_and(|a| a.duration > 0.0);
                if let Some(target) = self.synced_data.get_mut(cue_id) {
                    target.status = PlaybackStatus::Playing;
                    if has_duration {
                        target.position += latency / 2.0;
                    }
                    target.last_synced_at = now;
                }
            }
            E::Stopping { cue_id } => {
                if let Some(target) = self.synced_data.get_mut(cue_id) {
                    target.status = PlaybackStatus::Stopping;
                }
            }
            E::Seeked { cue_id, position } => {
                self.corrections.remove(cue_id);
                let has_duration = self
                    .active_cues
                    .get(cue_id)
                    .is_some_and(|a| a.duration > 0.0);
                let mut adjusted = *position;
                if let Some(target) = self.synced_data.get_mut(cue_id) {
                    if is_in_flight(target.status) && has_duration {
                        adjusted += latency / 2.0;
                    }
                    target.position = adjusted;
                    target.last_synced_at = now;
                }
                if let Some(active) = self.active_cues.get_mut(cue_id) {
                    active.position = adjusted;
                }
            }
            E::Stopped { cue_id } | E::Completed { cue_id } | E::Error { cue_id, .. } => {
                self.synced_data.remove(cue_id);
                self.active_cues.remove(cue_id);
                self.corrections.remove(cue_id);
            }
            E::StateParamUpdated { cue_id, params } => {
                self.replace_params(cue_id, *params, now);
            }
        }
    }

    /// Replaces a running cue's parameters without moving what is shown.
    ///
    /// What is shown is the base (`synced_data`) plus the time since it was
    /// taken, wrapped for a repeating cue and clamped for another. A base
    /// that has been carried across several loops only makes sense for the
    /// repeat mode it was carried under, so when the mode changes the base
    /// is first moved to where the cue is now, as the old mode shows it, and
    /// then the mode is changed. The time of the base, and so a correction
    /// that belongs to it, stay as they are, and the position the correction
    /// still adds is taken in with the base's. Any other change (the volume)
    /// leaves the base alone.
    fn replace_params(&mut self, cue_id: &Uuid, params: StateParam, now: Timestamp) {
        let Some(active) = self.active_cues.get_mut(cue_id) else {
            return;
        };

        if is_repeating(&active.params) != is_repeating(&params)
            && active.duration > 0.0
            && let Some(synced) = self.synced_data.get_mut(cue_id)
            && is_in_flight(synced.status)
        {
            let elapsed = now
                .saturating_duration_since(synced.last_synced_at)
                .as_secs_f64();
            let remaining = self.corrections.get(cue_id).map_or(0.0, |c| {
                remaining_correction(c, synced.last_synced_at, elapsed)
            });
            let raw = synced.position + elapsed + remaining;
            let shown = if is_repeating(&active.params) {
                raw.rem_euclid(active.duration)
            } else {
                raw.clamp(0.0, active.duration)
            };
            // Not necessarily within the duration: it is a base for `elapsed`
            // and what is left of the correction.
            synced.position = shown - elapsed - remaining;
        }

        active.params = params;
    }

    /// Every synced cue's interpolated position right now. When
    /// `update_active_cues` is true, each `ActiveCue`'s stored `position` (and
    /// `status`, if it changed) is updated to match; the UI calls it this way
    /// once per frame.
    pub fn calculate_position(
        &mut self,
        update_active_cues: bool,
        now: Timestamp,
    ) -> HashMap<Uuid, f64> {
        let mut positions = HashMap::with_capacity(self.synced_data.len());

        for (&cue_id, synced) in &self.synced_data {
            let active = self.active_cues.entry(cue_id).or_insert_with(|| ActiveCue {
                cue_id,
                position: synced.position,
                duration: 0.0,
                status: synced.status,
                params: StateParam::None,
            });

            if active.status != synced.status {
                active.status = synced.status;
            }

            let position = resolve_position(synced, active, self.corrections.get(&cue_id), now);

            if update_active_cues && position != active.position {
                active.position = position;
            }

            positions.insert(cue_id, position);
        }

        positions
    }

    /// A single cue's interpolated position, without touching stored state.
    /// `None` if `id` isn't synced; also `None` if it's synced but has no
    /// matching `active_cues` entry, which should not normally happen.
    pub fn get_position(&self, id: Uuid, now: Timestamp) -> Option<f64> {
        let synced = self.synced_data.get(&id)?;
        let active = self.active_cues.get(&id)?;

        Some(resolve_position(
            synced,
            active,
            self.corrections.get(&id),
            now,
        ))
    }
}

fn is_repeating(params: &StateParam) -> bool {
    matches!(params, StateParam::Audio(p) if p.repeating)
}

/// Whether a status is one in which the position moves by itself.
fn is_in_flight(status: PlaybackStatus) -> bool {
    matches!(
        status,
        PlaybackStatus::PreWaiting | PlaybackStatus::Playing | PlaybackStatus::Stopping
    )
}

/// Shared by `calculate_position`/`get_position`: while a cue is in an
/// "in-flight" status (`PreWaiting`/`Playing`/`Stopping`) and has a known
/// duration, extrapolate forward from the last sync by elapsed time
/// wrapping for a repeating audio cue or clamping otherwise.
/// Anything else (not in-flight, or no known duration yet) just reports
/// the last synced position as-is.
/// What of the correction is still to be added to the position, `elapsed`
/// seconds after its base was taken.
fn remaining_correction(correction: &Correction, base_at: Timestamp, elapsed: f64) -> f64 {
    if correction.synced_at == base_at {
        correction.offset * (1.0 - elapsed / SLEW).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn resolve_position(
    synced: &SyncedCue,
    active: &ActiveCue,
    correction: Option<&Correction>,
    now: Timestamp,
) -> f64 {
    if is_in_flight(synced.status) && active.duration > 0.0 {
        let elapsed = now
            .saturating_duration_since(synced.last_synced_at)
            .as_secs_f64();
        let remaining = correction.map_or(0.0, |c| {
            remaining_correction(c, synced.last_synced_at, elapsed)
        });
        let raw = synced.position + elapsed + remaining;

        if matches!(active.params, StateParam::Audio(p) if p.repeating) {
            raw.rem_euclid(active.duration)
        } else {
            raw.clamp(0.0, active.duration)
        }
    } else {
        synced.position
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::state::AudioStateParam;
    use std::time::Duration;

    fn synced(position: f64, status: PlaybackStatus, last_synced_at: Timestamp) -> SyncedCue {
        SyncedCue {
            position,
            status,
            last_synced_at,
        }
    }

    fn active(
        cue_id: Uuid,
        position: f64,
        duration: f64,
        status: PlaybackStatus,
        params: StateParam,
    ) -> ActiveCue {
        ActiveCue {
            cue_id,
            position,
            duration,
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
            .insert(id, synced(5.0, PlaybackStatus::Paused, t0));
        state.active_cues.insert(
            id,
            active(id, 5.0, 10.0, PlaybackStatus::Paused, StateParam::None),
        );

        let later = t0 + Duration::from_secs(3);
        assert_eq!(state.get_position(id, later), Some(5.0));
    }

    #[test]
    fn playing_cue_extrapolates_elapsed_time() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        state
            .synced_data
            .insert(id, synced(2.0, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            id,
            active(id, 2.0, 10.0, PlaybackStatus::Playing, StateParam::None),
        );

        let later = t0 + Duration::from_secs(1);
        assert_eq!(state.get_position(id, later), Some(3.0));
    }

    #[test]
    fn playing_cue_clamps_to_duration_when_not_repeating() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        state
            .synced_data
            .insert(id, synced(9.5, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            id,
            active(id, 9.5, 10.0, PlaybackStatus::Playing, StateParam::None),
        );

        let later = t0 + Duration::from_secs(5);
        assert_eq!(state.get_position(id, later), Some(10.0));
    }

    #[test]
    fn repeating_audio_cue_wraps_around_duration() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        state
            .synced_data
            .insert(id, synced(9.0, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            id,
            active(
                id,
                9.0,
                10.0,
                PlaybackStatus::Playing,
                StateParam::Audio(AudioStateParam {
                    repeating: true,
                    volume: Default::default(),
                }),
            ),
        );

        // 9.0 + 3.0 elapsed = 12.0, wraps to 2.0 over a 10.0 duration.
        let later = t0 + Duration::from_secs(3);
        assert_eq!(state.get_position(id, later), Some(2.0));
    }

    #[test]
    fn latency_is_halved_and_added() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        let sync = SyncData {
            latency: 0.2,
            cues: vec![active(
                id,
                0.0,
                10.0,
                PlaybackStatus::Playing,
                StateParam::None,
            )],
        };
        state.handle_sync_event(&sync, t0);

        assert_eq!(state.get_position(id, t0), Some(0.1));
    }

    #[test]
    fn zero_duration_does_not_extrapolate() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        state
            .synced_data
            .insert(id, synced(1.0, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            id,
            active(id, 1.0, 0.0, PlaybackStatus::Playing, StateParam::None),
        );

        let later = t0 + Duration::from_secs(5);
        assert_eq!(state.get_position(id, later), Some(1.0));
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
            .insert(id, synced(4.0, PlaybackStatus::Paused, t0));

        let positions = state.calculate_position(true, t0);

        assert_eq!(positions.get(&id), Some(&4.0));
        assert!(state.active_cues.contains_key(&id));
    }

    #[test]
    fn calculate_position_updates_active_cue_when_requested() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        state
            .synced_data
            .insert(id, synced(2.0, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            id,
            active(id, 2.0, 10.0, PlaybackStatus::Playing, StateParam::None),
        );

        let later = t0 + Duration::from_secs(1);
        state.calculate_position(true, later);

        assert_eq!(state.active_cues[&id].position, 3.0);
    }

    #[test]
    fn calculate_position_leaves_active_cue_when_not_requested() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        state
            .synced_data
            .insert(id, synced(2.0, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            id,
            active(id, 2.0, 10.0, PlaybackStatus::Playing, StateParam::None),
        );

        let later = t0 + Duration::from_secs(1);
        state.calculate_position(false, later);

        assert_eq!(state.active_cues[&id].position, 2.0);
    }

    #[test]
    fn update_replaces_from_show_state_snapshot() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        state
            .synced_data
            .insert(Uuid::new_v4(), synced(1.0, PlaybackStatus::Playing, t0));

        let mut show_state = ShowState::new();
        show_state.active_cues.insert(
            id,
            active(id, 7.0, 20.0, PlaybackStatus::Paused, StateParam::None),
        );

        state.update(&show_state, t0);

        assert_eq!(state.synced_data.len(), 1);
        assert!(state.synced_data.contains_key(&id));
        assert_eq!(state.synced_data[&id].position, 7.0);
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// A state with one cue playing from `position` at `t0`.
    fn playing(id: Uuid, position: f64, t0: Timestamp) -> PlaybackState {
        let mut state = PlaybackState::new();
        state
            .synced_data
            .insert(id, synced(position, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            id,
            active(
                id,
                position,
                10.0,
                PlaybackStatus::Playing,
                StateParam::None,
            ),
        );
        state
    }

    fn sync_of(cues: Vec<ActiveCue>) -> SyncData {
        SyncData { latency: 0.0, cues }
    }

    #[test]
    fn a_resync_is_planned_by_the_size_of_the_difference() {
        assert_eq!(plan_resync(3.0, 3.1, 10.0, false), Resync::Keep);
        assert_eq!(plan_resync(3.0, 2.9, 10.0, false), Resync::Keep);
        assert_eq!(
            plan_resync(3.0, 3.5, 10.0, false),
            Resync::Slew { offset: -0.5 }
        );
        assert_eq!(plan_resync(3.0, 4.0, 10.0, false), Resync::Snap);
        assert_eq!(plan_resync(3.0, 1.0, 10.0, false), Resync::Snap);
    }

    #[test]
    fn a_repeating_cue_is_compared_the_short_way_around() {
        // 9.9 shown, the host at 0.1 of a 10.0 loop: 0.2 apart, not 9.8.
        let res = plan_resync(9.9, 0.1, 10.0, true);
        assert!(
            matches!(res, Resync::Slew { offset } if (offset - (-0.2)).abs() < 1e-12),
            "expected Slew {{ offset: -0.2 }}, got {res:?}"
        );

        // Not repeating, the same numbers are far apart.
        assert_eq!(plan_resync(9.9, 0.1, 10.0, false), Resync::Snap);
    }

    #[test]
    fn a_sync_makes_the_active_cues_what_the_host_has() {
        let (gone, kept, new) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let t0 = Timestamp::ZERO;
        let mut state = playing(gone, 1.0, t0);
        state
            .synced_data
            .insert(kept, synced(2.0, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            kept,
            active(kept, 2.0, 10.0, PlaybackStatus::Playing, StateParam::None),
        );

        let sync = sync_of(vec![
            active(kept, 2.0, 10.0, PlaybackStatus::Paused, StateParam::None),
            active(new, 4.0, 8.0, PlaybackStatus::Loaded, StateParam::None),
        ]);
        state.handle_sync_event(&sync, t0);

        assert!(!state.active_cues.contains_key(&gone));
        assert!(!state.synced_data.contains_key(&gone));
        assert_eq!(state.active_cues[&kept].status, PlaybackStatus::Paused);
        assert_eq!(state.synced_data[&kept].status, PlaybackStatus::Paused);
        assert_eq!(state.active_cues[&new].duration, 8.0);
        assert_eq!(state.synced_data[&new].position, 4.0);
    }

    #[test]
    fn a_sync_with_no_cues_still_takes_in_the_latency() {
        let mut state = PlaybackState::new();
        state.handle_sync_event(
            &SyncData {
                latency: 0.3,
                cues: Vec::new(),
            },
            Timestamp::ZERO,
        );
        assert_eq!(state.latency, 0.3);
    }

    #[test]
    fn a_close_sync_leaves_the_position_shown_alone() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = playing(id, 2.0, t0);
        let t1 = t0 + Duration::from_secs(1);

        // 3.0 is shown; the host says 3.05.
        let sync = sync_of(vec![active(
            id,
            3.05,
            10.0,
            PlaybackStatus::Playing,
            StateParam::None,
        )]);
        state.handle_sync_event(&sync, t1);

        assert!(close(state.get_position(id, t1).unwrap(), 3.0));
        assert!(close(
            state.get_position(id, t1 + Duration::from_secs(1)).unwrap(),
            4.0
        ));
    }

    #[test]
    fn a_middling_difference_fades_out_without_going_back() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = playing(id, 2.0, t0);
        let t1 = t0 + Duration::from_secs(1);

        // 3.0 is shown; the host says 3.5.
        let sync = sync_of(vec![active(
            id,
            3.5,
            10.0,
            PlaybackStatus::Playing,
            StateParam::None,
        )]);
        state.handle_sync_event(&sync, t1);

        // What was shown does not jump.
        assert!(close(state.get_position(id, t1).unwrap(), 3.0));
        // Half-way through the fade: 3.5 + 1.0 elapsed - 0.5 * 0.5.
        let half = state.get_position(id, t1 + Duration::from_secs(1)).unwrap();
        assert!(close(half, 4.25));
        // After it, the host's position and the time since.
        let after = state.get_position(id, t1 + Duration::from_secs(2)).unwrap();
        assert!(close(after, 5.5));
        // Never back.
        assert!(3.0 < half && half < after);
    }

    #[test]
    fn a_big_difference_is_taken_at_once() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = playing(id, 2.0, t0);
        let t1 = t0 + Duration::from_secs(1);

        let sync = sync_of(vec![active(
            id,
            6.0,
            10.0,
            PlaybackStatus::Playing,
            StateParam::None,
        )]);
        state.handle_sync_event(&sync, t1);

        assert!(close(state.get_position(id, t1).unwrap(), 6.0));
        assert!(state.corrections.is_empty());
    }

    #[test]
    fn a_new_base_cancels_what_was_left_of_a_fade() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = playing(id, 2.0, t0);
        let t1 = t0 + Duration::from_secs(1);
        let sync = sync_of(vec![active(
            id,
            3.5,
            10.0,
            PlaybackStatus::Playing,
            StateParam::None,
        )]);
        state.handle_sync_event(&sync, t1);

        // A seek takes a new base a moment later.
        let t2 = t1 + Duration::from_millis(500);
        state.handle_cue_state_event(
            &CueStatusEventParam::Seeked {
                cue_id: id,
                position: 8.0,
            },
            t2,
        );

        assert!(close(state.get_position(id, t2).unwrap(), 8.0));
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
            .insert(id, synced(1.0, PlaybackStatus::Playing, t0));
        state.active_cues.insert(
            id,
            active(id, 1.0, 10.0, PlaybackStatus::Playing, audio(true)),
        );
        state
    }

    #[test]
    fn turning_repeat_off_keeps_the_position_shown_and_ends_at_the_end() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = repeating_from_one(id, t0);

        // 1.0 + 21 s, wrapped over 10 s: 2.0.
        let t1 = t0 + Duration::from_secs(21);
        assert!(close(state.get_position(id, t1).unwrap(), 2.0));

        state.handle_cue_state_event(
            &CueStatusEventParam::StateParamUpdated {
                cue_id: id,
                params: audio(false),
            },
            t1,
        );
        assert!(close(state.get_position(id, t1).unwrap(), 2.0));
        assert!(close(
            state.get_position(id, t1 + Duration::from_secs(2)).unwrap(),
            4.0
        ));
        // It runs on to the end and stays there.
        assert!(close(
            state
                .get_position(id, t1 + Duration::from_secs(20))
                .unwrap(),
            10.0
        ));
    }

    #[test]
    fn turning_repeat_off_keeps_the_position_when_a_fade_crosses_the_end() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = repeating_from_one(id, t0);
        state.synced_data.get_mut(&id).unwrap().position = 9.0;
        state.corrections.insert(
            id,
            Correction {
                offset: 1.6,
                synced_at: t0,
            },
        );

        // Half a second in, 1.2 of the 1.6 is left: 9.5 + 1.2 wraps to 0.7.
        let t1 = t0 + Duration::from_millis(500);
        assert!(close(state.get_position(id, t1).unwrap(), 0.7));

        state.handle_cue_state_event(
            &CueStatusEventParam::StateParamUpdated {
                cue_id: id,
                params: audio(false),
            },
            t1,
        );
        assert!(close(state.get_position(id, t1).unwrap(), 0.7));
        // A second in, 0.8 is left: the fade goes on as it was.
        let t2 = t0 + Duration::from_secs(1);
        assert!(close(state.get_position(id, t2).unwrap(), 0.8));
    }

    #[test]
    fn turning_repeat_off_does_not_disturb_a_fade() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = repeating_from_one(id, t0);
        state.corrections.insert(
            id,
            Correction {
                offset: -0.5,
                synced_at: t0,
            },
        );

        // A second in, half of the fade (SLEW is 2 s) is left: -0.25.
        let t1 = t0 + Duration::from_secs(1);
        let before = state.get_position(id, t1).unwrap();
        assert!(close(before, 1.0 + 1.0 - 0.25));

        state.handle_cue_state_event(
            &CueStatusEventParam::StateParamUpdated {
                cue_id: id,
                params: audio(false),
            },
            t1,
        );
        assert!(close(state.get_position(id, t1).unwrap(), before));
        // The fade goes on as it was: 1.5 s in, a quarter (-0.125) is left.
        let t2 = t1 + Duration::from_millis(500);
        assert!(close(
            state.get_position(id, t2).unwrap(),
            1.0 + 1.5 - 0.125
        ));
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
        assert_eq!(state.synced_data[&id].position, 1.0);
    }

    #[test]
    fn latency_change_preserves_displayed_position_on_keep() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();

        // first sync: position=3.0, RTT=400ms -> display: 3.200
        state.handle_sync_event(
            &SyncData {
                latency: 0.400,
                cues: vec![active(
                    id,
                    3.0,
                    10.0,
                    PlaybackStatus::Playing,
                    StateParam::None,
                )],
            },
            t0,
        );
        assert!(close(state.get_position(id, t0).unwrap(), 3.200));

        // second sync: position=3.0, RTT=324ms -> target=3.162 (diff=-0.038 < DEADBAND -> Keep)
        state.handle_sync_event(
            &SyncData {
                latency: 0.324,
                cues: vec![active(
                    id,
                    3.0,
                    10.0,
                    PlaybackStatus::Playing,
                    StateParam::None,
                )],
            },
            t0,
        );

        assert_eq!(state.latency, 0.324);
        assert!(close(state.get_position(id, t0).unwrap(), 3.200));
        assert!(close(
            state.get_position(id, t0 + Duration::from_secs(1)).unwrap(),
            4.200
        ));
    }

    #[test]
    fn zero_duration_cue_does_not_add_latency_on_events() {
        let id = Uuid::new_v4();
        let t0 = Timestamp::ZERO;
        let mut state = PlaybackState::new();
        state.latency = 0.2;

        // PreWaitStarted
        state.handle_cue_state_event(
            &CueStatusEventParam::PreWaitStarted {
                cue_id: id,
                duration: 0.0,
            },
            t0,
        );
        assert_eq!(state.get_position(id, t0), Some(0.0));
        assert_eq!(state.active_cues[&id].position, 0.0);

        // Started
        state.handle_cue_state_event(
            &CueStatusEventParam::Started {
                cue_id: id,
                position: 0.0,
                duration: 0.0,
                params: StateParam::None,
            },
            t0,
        );
        assert_eq!(state.get_position(id, t0), Some(0.0));
        assert_eq!(state.active_cues[&id].position, 0.0);

        // Seeked
        state.handle_cue_state_event(
            &CueStatusEventParam::Seeked {
                cue_id: id,
                position: 0.0,
            },
            t0,
        );
        assert_eq!(state.get_position(id, t0), Some(0.0));
        assert_eq!(state.active_cues[&id].position, 0.0);

        // PreWaitPaused -> PreWaitResumed
        state.handle_cue_state_event(
            &CueStatusEventParam::PreWaitPaused {
                cue_id: id,
                position: 0.0,
            },
            t0,
        );
        state.handle_cue_state_event(&CueStatusEventParam::PreWaitResumed { cue_id: id }, t0);
        assert_eq!(state.get_position(id, t0), Some(0.0));
        assert_eq!(state.active_cues[&id].position, 0.0);

        // Paused -> Resumed
        state.handle_cue_state_event(
            &CueStatusEventParam::Paused {
                cue_id: id,
                position: 0.0,
            },
            t0,
        );
        state.handle_cue_state_event(&CueStatusEventParam::Resumed { cue_id: id }, t0);
        assert_eq!(state.get_position(id, t0), Some(0.0));
        assert_eq!(state.active_cues[&id].position, 0.0);

        // Keep 0.0 after next sync
        state.handle_sync_event(
            &SyncData {
                latency: 0.2,
                cues: vec![active(
                    id,
                    0.0,
                    0.0,
                    PlaybackStatus::Playing,
                    StateParam::None,
                )],
            },
            t0 + Duration::from_secs(1),
        );
        assert_eq!(
            state.get_position(id, t0 + Duration::from_secs(1)),
            Some(0.0)
        );
    }
}
