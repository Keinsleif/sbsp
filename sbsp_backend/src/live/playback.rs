// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The playback state a client shows: the active cues and where each one is.
//!
//! Positions are interpolated from the last sync. Every method that needs
//! the current time takes it as a [`Timestamp`] instead of reading a clock,
//! so the interpolation runs the same on every target and can be tested
//! without a real clock; the caller turns its own clock's reading into a
//! `Timestamp`.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use std::time::Duration;

use super::time::Timestamp;
use crate::controller::state::SyncData;
use crate::{
    controller::state::{ActiveCue, PlaybackStatus, ShowState, StateParam},
    event::CueStatusEventParam,
    model::cue::Uuid,
};

#[derive(Debug, Clone)]
pub struct SyncedCue {
    pub position: Duration,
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
    pub offset: Duration,
    pub is_ahead: bool,
    pub synced_at: Timestamp,
}

/// A sync whose position is closer than this to the one shown leaves the
/// position alone: the host's position is cut to a tenth of a second, and
/// the latency moves, so a closer difference is noise.
const DEADBAND: Duration = Duration::from_millis(150);
/// A difference this big (or bigger) is taken at once.
const SNAP: Duration = Duration::from_secs(1);
/// The seconds a difference between `DEADBAND` and `SNAP` takes to fade
/// out. `SNAP / SLEW` is how much slower than real time the position may
/// run in the meantime, so it never goes back.
const SLEW: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct PlaybackState {
    pub active_cues: HashMap<Uuid, ActiveCue>,
    pub synced_data: HashMap<Uuid, SyncedCue>,
    pub corrections: HashMap<Uuid, Correction>,
    pub latency: Duration,
}

/// What a sync does to the position of a cue that was already running.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Resync {
    /// Keep the position being shown.
    Keep,
    /// Take the host's position at once.
    Snap,
    /// Take the host's position, and fade `offset` out.
    Slew { offset: Duration, is_ahead: bool },
}

/// `target` is where the host says the cue is (its position and half the
/// latency), `current` is where the remote holds. For a repeating cue the
/// difference is the shortest way around the `duration`.
fn plan_resync(current: Duration, target: Duration, duration: Duration, repeating: bool) -> Resync {
    let mut is_ahead = current > target;
    let mut diff = current.abs_diff(target);

    if repeating && !duration.is_zero() {
        let period = duration.as_nanos();
        let mut nanos = diff.as_nanos() % period;
        if nanos > period / 2 {
            nanos = period - nanos;
            is_ahead = !is_ahead;
        }
        diff = Duration::from_nanos_u128(nanos);
    }

    if diff < DEADBAND {
        Resync::Keep
    } else if diff < SNAP {
        Resync::Slew {
            offset: diff,
            is_ahead,
        }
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
            let target = target_position(cue, data.latency);
            let plan = match (
                self.synced_data.get(&cue.cue_id),
                self.active_cues.get(&cue.cue_id),
            ) {
                (Some(synced), Some(active))
                    if synced.status == cue.status
                        && is_in_flight(cue.status)
                        && !cue.duration.is_zero() =>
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
                Resync::Slew { offset, is_ahead } => {
                    self.corrections.insert(
                        cue.cue_id,
                        Correction {
                            offset,
                            is_ahead,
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
        self.latency = Duration::ZERO;
    }

    /// A full replace from a `ShowState` snapshot, taken on connecting or
    /// on a resync of the same connection. `latency` must be that of the
    /// connection the snapshot came from (see `reset_latency`).
    pub fn update(&mut self, state: &ShowState, now: Timestamp) {
        let mut new_synced = HashMap::with_capacity(state.active_cues.len());
        let mut new_active = HashMap::with_capacity(state.active_cues.len());

        for (&id, active_cue) in &state.active_cues {
            new_synced.insert(
                id,
                SyncedCue {
                    position: target_position(active_cue, self.latency),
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
                let adjusted = if !duration.is_zero() {
                    latency / 2
                } else {
                    Duration::ZERO
                };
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
                    .is_some_and(|a| !a.duration.is_zero());
                if let Some(target) = self.synced_data.get_mut(cue_id) {
                    target.status = PlaybackStatus::PreWaiting;
                    if has_duration {
                        target.position = target.position.saturating_add(latency / 2);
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
                let adjusted = if !duration.is_zero() {
                    position.saturating_add(latency / 2)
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
                    .is_some_and(|a| !a.duration.is_zero());
                if let Some(target) = self.synced_data.get_mut(cue_id) {
                    target.status = PlaybackStatus::Playing;
                    if has_duration {
                        target.position = target.position.saturating_add(latency / 2);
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
                    .is_some_and(|a| !a.duration.is_zero());
                let mut adjusted = *position;
                if let Some(target) = self.synced_data.get_mut(cue_id) {
                    if is_in_flight(target.status) && has_duration {
                        adjusted = adjusted.saturating_add(latency / 2);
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
            && !active.duration.is_zero()
            && let Some(synced) = self.synced_data.get_mut(cue_id)
            && is_in_flight(synced.status)
        {
            synced.position = resolve_position(synced, active, self.corrections.get(cue_id), now);
            synced.last_synced_at = now;
            self.corrections.remove(cue_id);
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
    ) -> HashMap<Uuid, Duration> {
        let mut positions = HashMap::with_capacity(self.synced_data.len());

        for (&cue_id, synced) in &self.synced_data {
            let active = self.active_cues.entry(cue_id).or_insert_with(|| ActiveCue {
                cue_id,
                position: synced.position,
                duration: Duration::ZERO,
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
    pub fn get_position(&self, id: Uuid, now: Timestamp) -> Option<Duration> {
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

/// Where the cue is by the time the host's position arrives.
fn target_position(cue: &ActiveCue, latency: Duration) -> Duration {
    if is_in_flight(cue.status) && !cue.duration.is_zero() {
        cue.position.saturating_add(latency / 2)
    } else {
        cue.position
    }
}

/// Shared by `calculate_position`/`get_position`: while a cue is in an
/// "in-flight" status (`PreWaiting`/`Playing`/`Stopping`) and has a known
/// duration, extrapolate forward from the last sync by elapsed time
/// wrapping for a repeating audio cue or clamping otherwise.
/// Anything else (not in-flight, or no known duration yet) just reports
/// the last synced position as-is.
/// What of the correction is still to be added to the position, `elapsed`
/// seconds after its base was taken.
fn remaining_correction(
    correction: &Correction,
    base_at: Timestamp,
    elapsed: Duration,
) -> (Duration, bool) {
    if correction.synced_at == base_at {
        (
            correction
                .offset
                .mul_f64((1.0 - elapsed.div_duration_f64(SLEW)).clamp(0.0, 1.0)),
            correction.is_ahead,
        )
    } else {
        (Duration::ZERO, false)
    }
}

fn resolve_position(
    synced: &SyncedCue,
    active: &ActiveCue,
    correction: Option<&Correction>,
    now: Timestamp,
) -> Duration {
    if is_in_flight(synced.status) && !active.duration.is_zero() {
        let elapsed = now.saturating_duration_since(synced.last_synced_at);
        let (remaining, is_ahead) = correction.map_or((Duration::ZERO, false), |c| {
            remaining_correction(c, synced.last_synced_at, elapsed)
        });
        let position = synced.position.saturating_add(elapsed);

        if is_repeating(&active.params) {
            let period = active.duration.as_nanos();
            let remaining = remaining.as_nanos() % period;
            let shift = if is_ahead {
                remaining
            } else {
                period - remaining
            };
            Duration::from_nanos_u128((position.as_nanos() + shift) % period)
        } else if is_ahead {
            position.saturating_add(remaining).min(active.duration)
        } else {
            position.saturating_sub(remaining).min(active.duration)
        }
    } else {
        synced.position
    }
}
