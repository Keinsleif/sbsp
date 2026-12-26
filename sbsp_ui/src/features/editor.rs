// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The bottom editor: in edit mode it takes the viewer's place and edits
//! the selected cue.
//!
//! This part has the tabs every cue has (Basics, Trigger). The tabs of
//! the individual cue types (audio, time & levels, fade, playback, group)
//! followed in [`type_tabs`] module
//!
//! Every edit sends the whole edited cue (`ModelEdit::UpdateCue`).
//! Text fields go through the shared [`Drafts`]: what is typed is
//! applied when the edit ends (see `widgets::field`). The notes
//! are a multi-line `text_editor`, which keeps its own `Content`; a copy
//! of its text goes into the same drafts so it ends the same way.

use crate::platform::time::Instant;
use std::path::PathBuf;
use std::time::Duration;

use iced::widget::{Space, button, center, column, container, row, text, text_editor};
use iced::{Alignment, Element, Length, Theme};

use crate::settings::NameFormatSettings;
use sbsp_backend::model::cue::audio::{Decibels, EnvelopeSegment};
use sbsp_backend::model::cue::{
    Cue, CueChain, CueColor, CueCursorAdvanceTriggerOverride, CueParam, Uuid,
};
use sbsp_backend::model::settings::CursorAdvanceTrigger;

use crate::domain::cue::display_name;
use crate::domain::cue_edit::{self, ChainKind, FadeSlot, GroupModeKind};
use crate::domain::easing::CurveKind;
use crate::domain::envelope;
use crate::domain::field::TimeSpec;
use crate::domain::field::{Commit, commit_volume};
use crate::domain::flat_list::FlatCueEntry;
use crate::features::viewer::TimeRange;
use crate::fl;
use crate::platform::text_prompt::{InputMode, Spec};
use crate::state::model::ShowModelState;
use crate::widgets::field::{
    self, Drafts, FieldId, Outcome, tap_prompt, text_field, text_field_with_placeholder,
};
use crate::widgets::inputs::{DoubleRelease, FaderMessage, labeled, time_input};
use crate::widgets::tap_prompt::tap_to_prompt;
use crate::widgets::{divider, waveform_editor};

mod parts;
#[cfg(test)]
mod tests;
mod type_tabs;

use parts::{Choice, check, choice_name, picker};

pub const HEIGHT: f32 = 244.0;

const NUMBER: FieldId = FieldId("editor.number");
const NAME: FieldId = FieldId("editor.name");
const PRE_WAIT: FieldId = FieldId("editor.pre-wait");
const DURATION: FieldId = FieldId("editor.duration");
const NOTES: FieldId = FieldId("editor.notes");
const AUDIO_TARGET: FieldId = FieldId("editor.audio.target");
const VOLUME: FieldId = FieldId("editor.volume");
const START: FieldId = FieldId("editor.start-time");
const END: FieldId = FieldId("editor.end-time");
const PAN: FieldId = FieldId("editor.pan");

/// The duration and intensity fields of a fade parameter.
fn fade_fields(slot: FadeSlot) -> (FieldId, FieldId) {
    match slot {
        FadeSlot::AudioIn => (
            FieldId("editor.fade-in.duration"),
            FieldId("editor.fade-in.power"),
        ),
        FadeSlot::AudioOut => (
            FieldId("editor.fade-out.duration"),
            FieldId("editor.fade-out.power"),
        ),
        FadeSlot::Fade => (
            FieldId("editor.fade.duration"),
            FieldId("editor.fade.power"),
        ),
    }
}

const FADE_SLOTS: [FadeSlot; 3] = [FadeSlot::AudioIn, FadeSlot::AudioOut, FadeSlot::Fade];

/// Whether `id` is one of this editor's fields.
pub fn owns(id: FieldId) -> bool {
    [
        NUMBER,
        NAME,
        PRE_WAIT,
        DURATION,
        NOTES,
        AUDIO_TARGET,
        VOLUME,
        START,
        END,
        PAN,
    ]
    .contains(&id)
        || FADE_SLOTS.iter().any(|&slot| {
            let (duration, power) = fade_fields(slot);
            id == duration || id == power
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Basics,
    Trigger,
    Audio,
    Levels,
    Fade,
    Playback,
    Group,
}

impl Tab {
    /// The tabs a cue has, in order.
    fn of(cue: &Cue) -> Vec<Tab> {
        let mut tabs = vec![Tab::Basics, Tab::Trigger];
        match &cue.params {
            CueParam::Audio(_) => tabs.extend([Tab::Audio, Tab::Levels]),
            CueParam::Fade(_) => tabs.push(Tab::Fade),
            CueParam::Start(_) | CueParam::Stop(_) | CueParam::Pause(_) | CueParam::Load(_) => {
                tabs.push(Tab::Playback);
            }
            CueParam::Group { .. } => tabs.push(Tab::Group),
            CueParam::Wait(_) => {}
        }
        tabs
    }

    fn label(self) -> String {
        match self {
            Tab::Basics => fl!("main-bottom-editor-basics"),
            Tab::Trigger => fl!("main-bottom-editor-trigger"),
            Tab::Audio => fl!("main-bottom-editor-audio"),
            Tab::Levels => fl!("main-bottom-editor-time-levels"),
            Tab::Fade => fl!("main-bottom-editor-fade"),
            Tab::Playback => fl!("main-bottom-editor-playback"),
            Tab::Group => fl!("main-bottom-editor-group"),
        }
    }
}

#[derive(Clone)]
pub enum Message {
    Field(field::Message),
    Notes(text_editor::Action),
    Tab(Tab),
    ChainKind(ChainKind),
    ChainTarget(Option<Uuid>),
    Color(CueColor),
    Advance(CueCursorAdvanceTriggerOverride),
    TreatStop(bool),
    /// Append the playing position to the notes.
    Timestamp,
    /// Choose the audio file in a dialog.
    PickAudio,
    SoundStatic(bool),
    FadeEnabled(FadeSlot, bool),
    FadeKind(FadeSlot, CurveKind),
    FadeTarget(Uuid),
    /// Stop the target of a fade cue when the fade completes.
    FadeStopOnComplete(bool),
    /// The volume fader of an audio or fade cue.
    Volume(FaderMessage<Decibels>),
    Pan(FaderMessage<f32>),
    Repeat(bool),
    /// Set the volume from the file's loudness / peak.
    VolumeToLufs,
    VolumeToPeak,
    /// The waveform editor.
    Wave(waveform_editor::Message),
    AddSegment,
    RemoveSegment,
    ClearSegments,
    ToggleEnvelope,
    ToggleScaleWaveform,
    SkipFirstSilence,
    SkipLastSilence,
    PlaybackTarget(Uuid),
    StopHard(bool),
    GroupMode(GroupModeKind),
    GroupRepeat(bool),
    GroupEnter(bool),
}

/// What the app has to do after an editor message.
pub enum Update {
    None,
    /// A text field message, for the shared drafts.
    Field(field::Message),
    /// Send this edited cue to the backend.
    Edit(Box<Cue>),
    /// Ask for an audio file for this cue.
    PickAudio(Uuid),
    /// Set the cue's volume from the analyzed file (the app knows it).
    MatchVolume(Match),
    /// Seek the playing cue.
    Seek(Uuid, Duration),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    Lufs,
    Peak,
}

pub struct Editor {
    tab: Tab,
    notes: text_editor::Content,
    /// The cue `notes` shows.
    notes_cue: Option<Uuid>,
    /// The cue an edit in progress belongs to. Not the current selection:
    /// the click that ends an edit may already have selected another cue.
    pub draft_cue: Option<Uuid>,
    /// The volume of a fade cue while its fader is being dragged: the
    /// value goes to the backend on release, but the fader must follow the
    /// pointer meanwhile (and until the backend's answer arrives).
    drag_volume: Option<(Uuid, Decibels)>,
    volume_release: DoubleRelease,
    /// The same for the panning fader.
    drag_pan: Option<(Uuid, f32)>,
    pan_release: DoubleRelease,
    /// What the analysis of the selected audio cue's file says (the app
    /// keeps it current): an end time at the duration is no end time.
    pub file: FileInfo,
    waveform: waveform_editor::Surface,
    /// The envelope and the played part while they are dragged, and until
    /// the backend's answer arrives.
    working: Option<Working>,
    /// A committed `working` that a new drag took the place of before the
    /// backend's answer, to go back to if that drag is cancelled.
    superseded: Option<Working>,
    /// The envelope segment last clicked.
    selected_segment: Option<(Uuid, usize)>,
    envelope_visible: bool,
    scale_waveform: bool,
}

struct Working {
    cue: Uuid,
    segments: Vec<EnvelopeSegment>,
    range: TimeRange,
    /// The drag is over and the edit sent.
    committed: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            tab: Tab::Basics,
            notes: text_editor::Content::new(),
            notes_cue: None,
            draft_cue: None,
            drag_volume: None,
            volume_release: DoubleRelease::default(),
            drag_pan: None,
            pan_release: DoubleRelease::default(),
            file: FileInfo::default(),
            waveform: waveform_editor::Surface::default(),
            working: None,
            superseded: None,
            selected_segment: None,
            envelope_visible: false,
            scale_waveform: true,
        }
    }
}

fn edit(edited: Option<Cue>) -> Update {
    edited.map_or(Update::None, |cue| Update::Edit(Box::new(cue)))
}

/// `Content::text` ends with a newline the text does not have; both sides
/// of a comparison lose it.
fn plain(text: String) -> String {
    match text.strip_suffix('\n') {
        Some(stripped) => stripped.to_owned(),
        None => text,
    }
}

impl Editor {
    pub fn update(
        &mut self,
        message: Message,
        cue: Option<&Cue>,
        position: Option<Duration>,
        now: Instant,
    ) -> Update {
        match message {
            Message::Field(message) => Update::Field(message),
            Message::Tab(tab) => {
                self.tab = tab;
                Update::None
            }
            Message::Notes(action) => {
                let is_edit = action.is_edit();
                self.notes.perform(action);
                if is_edit {
                    Update::Field(field::Message::Input(NOTES, plain(self.notes.text())))
                } else {
                    Update::None
                }
            }
            Message::Volume(FaderMessage::Field(message))
            | Message::Pan(FaderMessage::Field(message)) => Update::Field(message),
            Message::Volume(FaderMessage::Moved(decibels)) => {
                self.drag_volume = cue.map(|cue| (cue.id, decibels));
                Update::None
            }
            Message::Volume(FaderMessage::Released) => {
                let Some(cue) = cue else {
                    return Update::None;
                };
                let value = if self.volume_release.released(now) {
                    Some(Decibels::IDENTITY)
                } else {
                    self.drag_volume
                        .filter(|(id, _)| *id == cue.id)
                        .map(|(_, value)| value)
                };
                let Some(value) = value else {
                    return Update::None;
                };
                self.drag_volume = Some((cue.id, value));
                edit(cue_edit::set_level(cue, value))
            }
            Message::Pan(FaderMessage::Moved(pan)) => {
                self.drag_pan = cue.map(|cue| (cue.id, pan));
                Update::None
            }
            Message::Pan(FaderMessage::Released) => {
                let Some(cue) = cue else {
                    return Update::None;
                };
                let value = if self.pan_release.released(now) {
                    Some(0.0)
                } else {
                    self.drag_pan
                        .filter(|(id, _)| *id == cue.id)
                        .map(|(_, value)| value)
                };
                let Some(value) = value else {
                    return Update::None;
                };
                self.drag_pan = Some((cue.id, value));
                edit(cue_edit::set_pan(cue, value))
            }
            Message::Volume(FaderMessage::Nothing) | Message::Pan(FaderMessage::Nothing) => {
                Update::None
            }
            Message::VolumeToLufs => Update::MatchVolume(Match::Lufs),
            Message::VolumeToPeak => Update::MatchVolume(Match::Peak),
            Message::ToggleEnvelope => {
                self.envelope_visible = !self.envelope_visible;
                Update::None
            }
            Message::ToggleScaleWaveform => {
                self.scale_waveform = !self.scale_waveform;
                Update::None
            }
            Message::Wave(waveform_editor::Message::Seek(seconds)) => {
                cue.map_or(Update::None, |cue| Update::Seek(cue.id, seconds))
            }
            Message::Wave(waveform_editor::Message::Changed { segments, range }) => {
                if let Some(cue) = cue {
                    // A drag that is under way keeps what it took over from.
                    if self.working.as_ref().is_some_and(|w| w.committed) {
                        self.superseded = self.working.take();
                    }
                    self.working = Some(Working {
                        cue: cue.id,
                        segments,
                        range,
                        committed: false,
                    });
                }
                Update::None
            }
            Message::Wave(waveform_editor::Message::Commit) => {
                self.superseded = None;
                let (Some(cue), Some(working)) = (cue, self.working.as_mut()) else {
                    return Update::None;
                };
                if working.cue != cue.id {
                    self.working = None;
                    return Update::None;
                }
                let edited = cue_edit::set_envelope_and_range(
                    cue,
                    &working.segments,
                    working.range.start,
                    working.range.end,
                    self.file.duration,
                );
                if edited.is_some() {
                    working.committed = true;
                } else {
                    // Nothing changed, so no answer will come to end it.
                    self.working = None;
                }
                edit(edited)
            }
            Message::Wave(waveform_editor::Message::Cancel) => {
                self.working = self.superseded.take();
                Update::None
            }
            Message::Wave(waveform_editor::Message::Select(index)) => {
                self.selected_segment = cue.map(|cue| (cue.id, index));
                Update::None
            }
            message => {
                let Some(cue) = cue else {
                    return Update::None;
                };
                let edited = match message {
                    Message::ChainKind(kind) => cue_edit::set_chain_kind(cue, kind),
                    Message::ChainTarget(target) => cue_edit::set_chain_target(cue, target),
                    Message::Color(color) => cue_edit::set_color(cue, color),
                    Message::Advance(value) => cue_edit::set_cursor_advance_override(cue, value),
                    Message::TreatStop(value) => cue_edit::set_treat_stop_as_completed(cue, value),
                    Message::Timestamp => position.and_then(|p| cue_edit::append_timestamp(cue, p)),
                    Message::PickAudio => return Update::PickAudio(cue.id),
                    Message::SoundStatic(value) => cue_edit::set_sound_static(cue, value),
                    Message::FadeEnabled(slot, enabled) => cue_edit::set_fade_param(
                        cue,
                        slot,
                        cue_edit::fade_enabled(cue_edit::fade_param(cue, slot), enabled),
                    ),
                    Message::FadeKind(slot, kind) => cue_edit::fade_param(cue, slot)
                        .and_then(|param| cue_edit::fade_with_kind(param, kind))
                        .and_then(|param| cue_edit::set_fade_param(cue, slot, Some(param))),
                    Message::FadeTarget(target) => cue_edit::set_fade_target(cue, target),
                    Message::FadeStopOnComplete(stop) => {
                        cue_edit::set_fade_stop_on_complete(cue, stop)
                    }
                    Message::PlaybackTarget(target) => cue_edit::set_playback_target(cue, target),
                    Message::StopHard(hard) => cue_edit::set_stop_hard(cue, hard),
                    Message::GroupMode(kind) => cue_edit::set_group_mode_kind(cue, kind),
                    Message::GroupRepeat(repeat) => cue_edit::set_group_repeat(cue, repeat),
                    Message::GroupEnter(enter) => cue_edit::set_group_enter(cue, enter),
                    Message::Repeat(repeat) => cue_edit::set_repeat(cue, repeat),
                    Message::Wave(waveform_editor::Message::Split(x)) => {
                        let (segments, _) = self.shown(cue);
                        envelope::add_or_split(&segments, x)
                            .and_then(|segments| cue_edit::set_envelope(cue, &segments))
                    }
                    Message::AddSegment => {
                        self.envelope_visible = true;
                        let (segments, _) = self.shown(cue);
                        envelope::add_in_longest(&segments)
                            .and_then(|segments| cue_edit::set_envelope(cue, &segments))
                    }
                    Message::RemoveSegment => match self.selected_in(cue) {
                        Some(index) => {
                            let (segments, _) = self.shown(cue);
                            self.selected_segment = None;
                            cue_edit::set_envelope(cue, &envelope::remove(&segments, index))
                        }
                        None => None,
                    },
                    Message::ClearSegments => {
                        self.selected_segment = None;
                        cue_edit::set_envelope(cue, &[])
                    }
                    Message::SkipFirstSilence => {
                        let (_, range) = self.shown(cue);
                        match (self.file.sound_start, self.file.duration) {
                            (Some(start), Some(duration)) if !duration.is_zero() => {
                                cue_edit::set_range(
                                    cue,
                                    start.div_duration_f64(duration).clamp(0.0, range.end),
                                    range.end,
                                    self.file.duration,
                                )
                            }
                            _ => None,
                        }
                    }
                    Message::SkipLastSilence => {
                        let (_, range) = self.shown(cue);
                        match (self.file.sound_end, self.file.duration) {
                            (Some(end), Some(duration)) if !duration.is_zero() => {
                                cue_edit::set_range(
                                    cue,
                                    range.start,
                                    end.div_duration_f64(duration).clamp(range.start, 1.0),
                                    self.file.duration,
                                )
                            }
                            _ => None,
                        }
                    }
                    Message::Field(_)
                    | Message::Notes(_)
                    | Message::Tab(_)
                    | Message::Volume(_)
                    | Message::Pan(_)
                    | Message::VolumeToLufs
                    | Message::VolumeToPeak
                    | Message::ToggleEnvelope
                    | Message::ToggleScaleWaveform
                    | Message::Wave(_) => None,
                };
                edit(edited)
            }
        }
    }

    /// A finished text edit of one of this editor's fields (or a press on
    /// a step button), applied to the cue it was made on.
    pub fn apply(&self, outcome: &Outcome, cue: &Cue) -> Option<Cue> {
        match outcome {
            Outcome::Commit(commit) => self.apply_to(commit, cue, self.file.duration),
            Outcome::Step(id, direction) => FADE_SLOTS.into_iter().find_map(|slot| {
                let (_, power) = fade_fields(slot);
                if *id != power {
                    return None;
                }
                let param = cue_edit::fade_param(cue, slot)?;
                let stepped = cue_edit::fade_step_power(param, *direction)?;
                cue_edit::set_fade_param(cue, slot, Some(stepped))
            }),
        }
    }

    /// [`Editor::apply`] for a finished edit of a cue that need not be the
    /// one shown: `duration` is that of its file.
    pub fn apply_to(
        &self,
        commit: &field::Commit,
        cue: &Cue,
        duration: Option<Duration>,
    ) -> Option<Cue> {
        self.apply_commit(commit.field, commit.text.as_str(), cue, duration)
    }

    fn apply_commit(
        &self,
        id: FieldId,
        text: &str,
        cue: &Cue,
        duration: Option<Duration>,
    ) -> Option<Cue> {
        match id {
            NUMBER => return cue_edit::set_number(cue, text),
            NAME => return cue_edit::set_name(cue, text),
            PRE_WAIT => return cue_edit::set_pre_wait(cue, text),
            DURATION => return cue_edit::set_duration(cue, text),
            NOTES => return cue_edit::set_notes(cue, text),
            AUDIO_TARGET => return cue_edit::set_audio_target(cue, PathBuf::from(text)),
            VOLUME => {
                let current = cue_edit::level(cue)?;
                return match commit_volume(text, current) {
                    Commit::Value(value) => cue_edit::set_level(cue, value),
                    Commit::Unchanged | Commit::Null => None,
                };
            }
            START => return cue_edit::set_start_time(cue, text, duration),
            END => return cue_edit::set_end_time(cue, text, duration),
            PAN => return cue_edit::set_pan_text(cue, text),
            _ => {}
        }

        FADE_SLOTS.into_iter().find_map(|slot| {
            let (duration, power) = fade_fields(slot);
            let param = cue_edit::fade_param(cue, slot)?;
            let changed = if id == duration {
                cue_edit::fade_with_duration(param, text)
            } else if id == power {
                cue_edit::fade_with_power(param, text)
            } else {
                None
            }?;
            cue_edit::set_fade_param(cue, slot, Some(changed))
        })
    }

    /// The volume to show for an audio or fade cue: the dragged one while
    /// dragging.
    fn volume_for(&self, cue: &Cue) -> Decibels {
        match self.drag_volume {
            Some((id, value)) if id == cue.id => value,
            _ => cue_edit::level(cue).unwrap_or(Decibels::IDENTITY),
        }
    }

    /// The envelope and the played part to show: the ones being dragged,
    /// else the cue's.
    fn shown(&self, cue: &Cue) -> (Vec<EnvelopeSegment>, TimeRange) {
        if let Some(working) = self.working.as_ref().filter(|w| w.cue == cue.id) {
            return (working.segments.clone(), working.range);
        }
        (cue_edit::envelope(cue), self.stored_range(cue))
    }

    fn stored_range(&self, cue: &Cue) -> TimeRange {
        match &cue.params {
            CueParam::Audio(audio) => {
                TimeRange::new(self.file.duration, audio.start_time, audio.end_time)
            }
            _ => TimeRange::FULL,
        }
    }

    /// The selected segment, if it is of this cue and still there.
    fn selected_in(&self, cue: &Cue) -> Option<usize> {
        let (id, index) = self.selected_segment?;
        (id == cue.id && index < cue_edit::envelope(cue).len()).then_some(index)
    }

    fn pan_for(&self, cue: &Cue) -> f32 {
        match self.drag_pan {
            Some((id, value)) if id == cue.id => value,
            _ => cue_edit::pan(cue).unwrap_or(0.0),
        }
    }

    /// Whether `working` is over: the cue shown is another, or its edit was
    /// sent and the cue now has it.
    fn settled(&self, working: &Working, cue: Option<&Cue>) -> bool {
        let Some(cue) = cue.filter(|cue| cue.id == working.cue) else {
            return true;
        };
        let range = self.stored_range(cue);
        working.committed
            && envelope::same(&cue_edit::envelope(cue), &working.segments)
            && (range.start - working.range.start).abs() < 1e-9
            && (range.end - working.range.end).abs() < 1e-9
    }

    /// Keeps the notes editor showing the selected cue's notes, unless
    /// they are being edited right now.
    pub fn sync(&mut self, cue: Option<&Cue>, drafts: &Drafts) {
        // The dragged volume is dropped once the backend's answer matches it
        // (or another cue is shown).
        if let Some((id, value)) = self.drag_volume {
            let stored = cue.filter(|cue| cue.id == id).and_then(cue_edit::level);
            if stored.is_none_or(|stored| (stored - value).as_db_f32().abs() < 1e-3) {
                self.drag_volume = None;
            }
        }
        if let Some((id, value)) = self.drag_pan {
            let stored = cue.filter(|cue| cue.id == id).and_then(cue_edit::pan);
            if stored.is_none_or(|stored| (stored - value).abs() < 1e-3) {
                self.drag_pan = None;
            }
        }

        // The dragged envelope is dropped once the backend's answer matches
        // it (or another cue is shown), and so is one a new drag took over
        // from.
        if self.working.as_ref().is_some_and(|w| self.settled(w, cue)) {
            self.working = None;
        }
        if self
            .superseded
            .as_ref()
            .is_some_and(|w| self.settled(w, cue))
        {
            self.superseded = None;
        }

        if drafts.is_editing(NOTES) {
            return;
        }
        let id = cue.map(|cue| cue.id);
        let wanted = cue.map(|cue| cue.notes.as_str()).unwrap_or("");
        if self.notes_cue != id || plain(self.notes.text()) != plain(wanted.to_string()) {
            self.notes = text_editor::Content::with_text(wanted);
            self.notes_cue = id;
        }
    }
}

// ---------------------------------------------------------------------
// View

pub struct Context<'a> {
    pub cue: Option<&'a Cue>,
    pub model: &'a ShowModelState,
    pub name_format: &'a NameFormatSettings,
    pub drafts: &'a Drafts,
    /// The cue's duration as the list shows it.
    pub duration: Option<Duration>,
    /// Whether the cue is playing (its chain mode is locked, and a
    /// timestamp can be taken).
    pub is_active: bool,
    /// The chain a surrounding group imposes, if any.
    pub chain_override: Option<CueChain>,
    /// The selected audio cue's file, as far as it has been analyzed.
    pub file: FileInfo,
    /// The loudness the "LUFS" button aims for.
    pub lufs_target: Decibels,
    /// The selected audio cue's waveform, once analyzed.
    pub waveform: Option<&'a [f32]>,
    /// The selected cue's progress while it plays.
    pub playing: Option<Playing>,
    /// The window is being resized.
    pub resizing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playing {
    /// How far through the played part (0..1).
    pub ratio: f64,
    /// The cue's duration in seconds.
    pub duration: Duration,
}

/// What the analysis of an audio cue's file says.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FileInfo {
    pub duration: Option<Duration>,
    pub integrated_lufs: Option<Decibels>,
    /// dBFS.
    pub peak: Option<Decibels>,
    /// Where the file's first sound begins and its last ends (seconds).
    pub sound_start: Option<Duration>,
    pub sound_end: Option<Duration>,
}

/// `flat` is the cue list in display order (hidden rows included), for
/// the list of cues a chain can continue with.
/// The narrowest the editor is laid out at; below it, it scrolls sideways.
pub const MIN_WIDTH: f32 = 640.0;

pub fn view<'a>(
    editor: &'a Editor,
    ctx: Context<'a>,
    flat: Vec<FlatCueEntry>,
) -> Element<'a, Message> {
    if ctx.cue.is_none() {
        return center(text(fl!("main-bottom-editor-no-selection")).size(24))
            .width(Length::Fill)
            .height(HEIGHT)
            .into();
    }

    // Built again whenever the room changes, from what it borrows.
    crate::widgets::min_width::min_width(MIN_WIDTH, move |width| {
        content(width, editor, &ctx, &flat)
    })
    .height(Length::Fixed(HEIGHT))
    .into()
}

/// The tabs and the selected tab's page, `width` wide.
fn content<'a>(
    width: f32,
    editor: &'a Editor,
    ctx: &Context<'a>,
    flat: &[FlatCueEntry],
) -> Element<'a, Message> {
    let Some(cue) = ctx.cue else {
        return Space::new().into();
    };

    // A tab left over from another kind of cue gives way to Basics.
    let available = Tab::of(cue);
    let current = if available.contains(&editor.tab) {
        editor.tab
    } else {
        Tab::Basics
    };
    let tabs = row(available
        .iter()
        .map(|&tab| tab_button(current, tab, tab.label())))
    .spacing(1)
    .padding(1);

    let body = match current {
        Tab::Basics => basics(editor, ctx, cue, flat),
        Tab::Trigger => trigger(cue),
        Tab::Audio => type_tabs::audio(ctx, cue),
        Tab::Levels => type_tabs::levels(editor, ctx, cue),
        Tab::Fade => type_tabs::fade(editor, ctx, cue, flat),
        Tab::Playback => type_tabs::playback(ctx, cue, flat),
        Tab::Group => type_tabs::group(ctx, cue),
    };

    column![
        tabs,
        divider::horizontal(),
        container(body)
            .padding(8)
            .width(Length::Fill)
            .height(Length::Fill)
    ]
    .width(width)
    .height(HEIGHT)
    .into()
}

fn tab_button<'a>(current: Tab, tab: Tab, label: String) -> Element<'a, Message> {
    let active = current == tab;
    button(text(label).size(14))
        .padding([4, 12])
        .style(move |theme: &Theme, status| {
            if active {
                button::primary(theme, status)
            } else {
                button::secondary(theme, status)
            }
        })
        .on_press(Message::Tab(tab))
        .into()
}

fn basics<'a>(
    editor: &'a Editor,
    ctx: &Context<'a>,
    cue: &'a Cue,
    flat: &[FlatCueEntry],
) -> Element<'a, Message> {
    let drafts = ctx.drafts;
    let spec = TimeSpec::default();

    let number_label = fl!("main-number");
    let number: Element<'a, field::Message> = tap_prompt(
        text_field(NUMBER, &cue.number, drafts, true).align_x(iced::alignment::Horizontal::Center),
        NUMBER,
        &number_label,
        &cue.number,
        drafts,
        InputMode::Text,
        true,
    );
    let number = labeled(Some(&number_label), number.map(Message::Field));

    let duration = time_input(
        DURATION,
        Some(&fl!("main-duration")),
        ctx.duration,
        &spec,
        drafts,
        cue_edit::duration_is_editable(cue),
    )
    .map(Message::Field);
    let pre_wait = time_input(
        PRE_WAIT,
        Some(&fl!("main-pre-wait")),
        Some(cue.pre_wait),
        &spec,
        drafts,
        true,
    )
    .map(Message::Field);

    let chain = ctx.chain_override.as_ref().unwrap_or(&cue.chain);
    let chain_kind = cue_edit::chain_kind(chain);
    let locked = ctx.is_active || ctx.chain_override.is_some();
    let chain_mode = labeled(
        Some(&fl!("main-chain-mode")),
        picker(
            [
                ChainKind::DoNotChain,
                ChainKind::AfterStart,
                ChainKind::AfterComplete,
            ]
            .into_iter()
            .map(|kind| Choice::new(kind, chain_label(kind)))
            .collect(),
            Some(&chain_kind),
            !locked,
            Message::ChainKind,
        ),
    );

    let left = column![number, duration, pre_wait, chain_mode]
        .spacing(4)
        .width(Length::Fixed(160.0));

    let name_label = fl!("main-name");
    let name_shown = cue.name.as_deref().unwrap_or("");
    let name: Element<'a, field::Message> = tap_prompt(
        text_field_with_placeholder(
            NAME,
            &display_name(
                &Cue {
                    name: None,
                    ..cue.clone()
                },
                &ctx.model.cue_list.cues,
                ctx.name_format,
            ),
            name_shown,
            drafts,
            true,
        ),
        NAME,
        &name_label,
        name_shown,
        drafts,
        InputMode::Text,
        true,
    );
    let name = labeled(Some(&name_label), name.map(Message::Field));

    // A tap of a finger asks the browser for the whole text (see
    // `widgets::tap_prompt`); the answer ends the edit like the other fields.
    let notes_label = fl!("main-notes");
    let notes_editor: Element<'a, Message> = text_editor(&editor.notes)
        .id(NOTES.0)
        .on_action(Message::Notes)
        .height(Length::Fill)
        .into();
    let notes = labeled(
        Some(&notes_label),
        tap_to_prompt(
            notes_editor,
            Message::Field(field::Message::Prompt(
                NOTES,
                Spec {
                    title: notes_label.clone(),
                    value: plain(editor.notes.text()),
                    secure: false,
                    multiline: true,
                    input_mode: InputMode::Text,
                },
            )),
        ),
    );

    // The cue to continue with: any other cue, or the next in the list.
    let cues = &ctx.model.cue_list.cues;
    let mut targets = vec![Choice::new(None, fl!("main-bottom-editor-basics-next-cue"))];
    targets.extend(
        flat.iter()
            .filter(|entry| entry.cue_id != cue.id)
            .filter_map(|entry| cues.get(&entry.cue_id))
            .map(|other| Choice::new(Some(other.id), choice_name(other, cues, ctx.name_format))),
    );
    let target = labeled(
        Some(&fl!("main-bottom-editor-continue-target-cue")),
        picker(
            targets,
            Some(&cue_edit::chain_target(chain)),
            !locked && chain_kind != ChainKind::DoNotChain,
            Message::ChainTarget,
        ),
    );

    let colors = labeled(
        Some(&fl!("main-bottom-editor-basics-color")),
        picker(
            COLORS
                .iter()
                .map(|&color| Choice::new(color, color_label(color)))
                .collect(),
            Some(&cue.color),
            true,
            Message::Color,
        ),
    );

    let timestamp = button(text(fl!("main-bottom-editor-basics-timestamp")))
        .on_press_maybe(ctx.is_active.then_some(Message::Timestamp));

    let bottom = row![
        container(target)
            .width(Length::FillPortion(1))
            .max_width(600.0),
        Space::new().width(Length::Fill),
        container(colors).width(Length::Fixed(150.0)),
        timestamp,
    ]
    .spacing(12)
    .align_y(Alignment::End);

    let right = column![name, notes, bottom].spacing(4).width(Length::Fill);

    row![left, right].spacing(8).into()
}

fn trigger(cue: &Cue) -> Element<'_, Message> {
    let advance = labeled(
        Some(&fl!(
            "main-bottom-editor-trigger-cursor-advance-trigger-override"
        )),
        picker(
            ADVANCE
                .iter()
                .map(|&value| Choice::new(value, advance_label(value)))
                .collect(),
            Some(&cue.cursor_advance_trigger_override),
            true,
            Message::Advance,
        ),
    );

    column![
        container(advance).max_width(500.0),
        check(
            fl!("main-bottom-editor-trigger-treat-stop-as-completed"),
            cue.treat_stop_as_completed,
            Some(Message::TreatStop(!cue.treat_stop_as_completed)),
        ),
    ]
    .spacing(12)
    .into()
}

const COLORS: [CueColor; 9] = [
    CueColor::None,
    CueColor::Red,
    CueColor::Purple,
    CueColor::Blue,
    CueColor::Cyan,
    CueColor::Green,
    CueColor::Yellow,
    CueColor::Orange,
    CueColor::Grey,
];

fn color_label(color: CueColor) -> String {
    match color {
        CueColor::None => fl!("general-none"),
        CueColor::Red => "Red".to_string(),
        CueColor::Purple => "Purple".to_string(),
        CueColor::Blue => "Blue".to_string(),
        CueColor::Cyan => "Cyan".to_string(),
        CueColor::Green => "Green".to_string(),
        CueColor::Yellow => "Yellow".to_string(),
        CueColor::Orange => "Orange".to_string(),
        CueColor::Grey => "Grey".to_string(),
    }
}

fn chain_label(kind: ChainKind) -> String {
    match kind {
        ChainKind::DoNotChain => fl!("main-chain-mode-do-not-chain"),
        ChainKind::AfterStart => fl!("main-chain-mode-after-start"),
        ChainKind::AfterComplete => fl!("main-chain-mode-after-complete"),
    }
}

const ADVANCE: [CueCursorAdvanceTriggerOverride; 4] = [
    CueCursorAdvanceTriggerOverride::None,
    CueCursorAdvanceTriggerOverride::Override(CursorAdvanceTrigger::OnTriggered),
    CueCursorAdvanceTriggerOverride::Override(CursorAdvanceTrigger::OnCompleted),
    CueCursorAdvanceTriggerOverride::Override(CursorAdvanceTrigger::Manual),
];

fn advance_label(value: CueCursorAdvanceTriggerOverride) -> String {
    match value {
        CueCursorAdvanceTriggerOverride::None => {
            fl!("main-bottom-editor-trigger-cursor-advance-trigger-none")
        }
        CueCursorAdvanceTriggerOverride::Override(CursorAdvanceTrigger::OnTriggered) => {
            fl!("main-bottom-editor-trigger-cursor-advance-trigger-on-triggered")
        }
        CueCursorAdvanceTriggerOverride::Override(CursorAdvanceTrigger::OnCompleted) => {
            fl!("main-bottom-editor-trigger-cursor-advance-trigger-on-completed")
        }
        CueCursorAdvanceTriggerOverride::Override(CursorAdvanceTrigger::Manual) => {
            fl!("main-bottom-editor-trigger-cursor-advance-trigger-manual")
        }
    }
}
