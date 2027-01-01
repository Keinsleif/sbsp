// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use super::*;
use crate::widgets::field::Commit;
use sbsp_backend::model::{
    cue::{CueCursorAdvanceTriggerOverride as Advance, CueParam, WaitCueParam},
    units::{Decibels, DurationRange, EasingPower},
};

const fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

fn cue() -> Cue {
    Cue {
        id: Uuid::from_u128(1),
        number: "1".to_string(),
        name: None,
        notes: "memo".to_string(),
        color: CueColor::default(),
        pre_wait: secs(0),
        chain: CueChain::default(),
        treat_stop_as_completed: false,
        cursor_advance_trigger_override: Advance::default(),
        parent_id: None,
        params: CueParam::Wait(WaitCueParam { duration: secs(1) }),
    }
}

fn commit(field: FieldId, text: &str) -> Outcome {
    Outcome::Commit(Commit {
        field,
        text: text.to_string(),
    })
}

#[test]
fn a_committed_field_edits_the_cue_it_belongs_to() {
    let editor = Editor::default();
    let cue = cue();

    assert_eq!(
        editor.apply(&commit(NUMBER, "7"), &cue).unwrap().number,
        "7"
    );
    assert_eq!(
        editor
            .apply(&commit(NAME, "Intro"), &cue)
            .unwrap()
            .name
            .as_deref(),
        Some("Intro")
    );
    assert_eq!(
        editor.apply(&commit(NOTES, "new"), &cue).unwrap().notes,
        "new"
    );
    assert!(
        editor.apply(&commit(NUMBER, "1"), &cue).is_none(),
        "unchanged"
    );
    assert!(editor.apply(&commit(FieldId("other"), "x"), &cue).is_none());
    assert!(editor.apply(&Outcome::Step(NUMBER, 1), &cue).is_none());
}

#[test]
fn the_notes_editor_follows_the_selected_cue() {
    let mut editor = Editor::default();
    let drafts = Drafts::default();
    let cue = cue();

    editor.sync(Some(&cue), &drafts);
    assert_eq!(plain(editor.notes.text()), "memo");
    assert_eq!(editor.notes_cue, Some(cue.id));

    let mut changed = cue.clone();
    changed.notes = "changed".to_string();
    editor.sync(Some(&changed), &drafts);
    assert_eq!(plain(editor.notes.text()), "changed");

    editor.sync(None, &drafts);
    assert_eq!(plain(editor.notes.text()), "");
    assert_eq!(editor.notes_cue, None);
}

#[test]
fn notes_being_typed_are_not_overwritten() {
    let mut editor = Editor::default();
    let mut drafts = Drafts::default();
    let cue = cue();
    editor.sync(Some(&cue), &drafts);

    let _ = drafts.update(field::Message::Input(NOTES, "typing".to_string()));
    let mut changed = cue.clone();
    changed.notes = "from the backend".to_string();
    editor.sync(Some(&changed), &drafts);

    assert_eq!(plain(editor.notes.text()), "memo");
}

#[test]
fn a_tab_message_switches_tabs() {
    let mut editor = Editor::default();
    assert!(matches!(
        editor.update(Message::Tab(Tab::Trigger), None, None, Instant::now()),
        Update::None
    ));
    assert_eq!(editor.tab, Tab::Trigger);
}

#[test]
fn a_trigger_choice_becomes_an_edited_cue() {
    let mut editor = Editor::default();
    let cue = cue();

    match editor.update(Message::TreatStop(true), Some(&cue), None, Instant::now()) {
        Update::Edit(edited) => assert!(edited.treat_stop_as_completed),
        _ => panic!("expected an edit"),
    }
    assert!(matches!(
        editor.update(Message::TreatStop(false), Some(&cue), None, Instant::now()),
        Update::None
    ));
    assert!(matches!(
        editor.update(Message::TreatStop(true), None, None, Instant::now()),
        Update::None
    ));
}

#[test]
fn a_timestamp_needs_a_position() {
    let mut editor = Editor::default();
    let cue = cue();

    assert!(matches!(
        editor.update(Message::Timestamp, Some(&cue), None, Instant::now()),
        Update::None
    ));
    match editor.update(
        Message::Timestamp,
        Some(&cue),
        Some(secs(3)),
        Instant::now(),
    ) {
        Update::Edit(edited) => assert_eq!(edited.notes, "memo\n[00:03.00] "),
        _ => panic!("expected an edit"),
    }
}

fn fade_cue() -> Cue {
    use sbsp_backend::model::{
        cue::{
            FadeCueParam,
            audio::{Easing, FadeParam},
        },
        units::Decibels,
    };
    let mut cue = cue();
    cue.params = CueParam::Fade(FadeCueParam {
        target: Uuid::from_u128(2),
        volume: Decibels::new(-6.0).unwrap(),
        fade_param: FadeParam {
            duration: secs(3),
            easing: Easing::InOutPow(EasingPower::QUAD),
        },
        stop_target_on_complete: false,
    });
    cue
}

#[test]
fn each_kind_of_cue_has_its_tabs() {
    assert_eq!(Tab::of(&cue()), vec![Tab::Basics, Tab::Trigger]);
    assert_eq!(
        Tab::of(&fade_cue()),
        vec![Tab::Basics, Tab::Trigger, Tab::Fade]
    );
}

#[test]
fn fade_fields_edit_the_fade() {
    let editor = Editor::default();
    let cue = fade_cue();
    let (duration, power) = fade_fields(FadeSlot::Fade);

    let edited = editor.apply(&commit(duration, "5"), &cue).unwrap();
    assert_eq!(
        cue_edit::fade_param(&edited, FadeSlot::Fade)
            .unwrap()
            .duration,
        secs(5)
    );

    assert!(editor.apply(&Outcome::Step(power, 1), &cue).is_some());
    assert!(
        editor.apply(&commit(duration, "3"), &cue).is_none(),
        "unchanged"
    );
}

#[test]
fn the_fade_volume_follows_the_drag_until_it_is_stored() {
    let mut editor = Editor::default();
    let cue = fade_cue();
    let now = Instant::now();

    let _ = editor.update(
        Message::Volume(FaderMessage::Moved(Decibels::new(-12.0).unwrap())),
        Some(&cue),
        None,
        now,
    );
    assert_eq!(editor.volume_for(&cue), Decibels::new(-12.0).unwrap());

    match editor.update(
        Message::Volume(FaderMessage::Released),
        Some(&cue),
        None,
        now,
    ) {
        Update::Edit(edited) => {
            assert_eq!(
                cue_edit::fade_volume(&edited),
                Some(Decibels::new(-12.0).unwrap())
            )
        }
        _ => panic!("expected an edit"),
    }

    // The backend's answer arrives: the drag value is dropped.
    let mut stored = cue.clone();
    stored.params = cue_edit::set_fade_volume(&cue, Decibels::new(-12.0).unwrap())
        .unwrap()
        .params;
    editor.sync(Some(&stored), &Drafts::default());
    assert!(editor.drag_volume.is_none());
}

fn audio_cue() -> Cue {
    use sbsp_backend::model::cue::audio::{AudioCueParam, SoundType};

    let mut cue = cue();
    cue.params = CueParam::Audio(AudioCueParam {
        target: PathBuf::from("/a.wav"),
        start_time: None,
        fade_in_param: None,
        end_time: None,
        fade_out_param: None,
        volume: Decibels::IDENTITY,
        pan: Pan::CENTER,
        repeat: false,
        sound_type: SoundType::default(),
        envelope: Vec::new(),
    });
    cue
}

#[test]
fn audio_cues_have_a_levels_tab() {
    assert_eq!(
        Tab::of(&audio_cue()),
        vec![Tab::Basics, Tab::Trigger, Tab::Audio, Tab::Levels]
    );
}

#[test]
fn time_fields_use_the_files_duration() {
    let editor = Editor {
        file: FileInfo {
            duration: Some(secs(10)),
            ..FileInfo::default()
        },
        ..Editor::default()
    };
    let cue = audio_cue();

    let edited = editor.apply(&commit(END, "4"), &cue).unwrap();
    assert_eq!(cue_edit::audio_end(&edited), Some(secs(4)));
    assert!(
        editor.apply(&commit(END, "10"), &cue).is_none(),
        "the duration is no end"
    );
    let started = editor.apply(&commit(START, "1"), &cue).unwrap();
    assert_eq!(cue_edit::audio_start(&started), Some(secs(1)));
    assert_eq!(
        cue_edit::pan(&editor.apply(&commit(PAN, "0.5"), &cue).unwrap()),
        Some(Pan::new(0.5).unwrap())
    );
    assert_eq!(
        cue_edit::level(&editor.apply(&commit(VOLUME, "-6"), &cue).unwrap()),
        Some(Decibels::new(-6.0).unwrap())
    );
}

#[test]
fn the_pan_follows_the_drag_and_a_double_click_centers_it() {
    let mut editor = Editor::default();
    let mut cue = audio_cue();
    cue = cue_edit::set_pan(&cue, Pan::new(0.5).unwrap()).unwrap();
    let now = Instant::now();

    let _ = editor.update(
        Message::Pan(FaderMessage::Moved(Pan::new(-0.25).unwrap())),
        Some(&cue),
        None,
        now,
    );
    assert_eq!(editor.pan_for(&cue), Pan::new(-0.25).unwrap());
    match editor.update(Message::Pan(FaderMessage::Released), Some(&cue), None, now) {
        Update::Edit(edited) => assert_eq!(cue_edit::pan(&edited), Some(Pan::new(-0.25).unwrap())),
        _ => panic!("expected an edit"),
    }
    // A quick second release resets to the center.
    match editor.update(Message::Pan(FaderMessage::Released), Some(&cue), None, now) {
        Update::Edit(edited) => assert_eq!(cue_edit::pan(&edited), Some(Pan::CENTER)),
        _ => panic!("expected an edit"),
    }
}

#[test]
fn repeat_and_volume_matching_are_requests() {
    let mut editor = Editor::default();
    let cue = audio_cue();
    let now = Instant::now();

    match editor.update(Message::Repeat(true), Some(&cue), None, now) {
        Update::Edit(edited) => {
            assert!(matches!(&edited.params, CueParam::Audio(a) if a.repeat))
        }
        _ => panic!("expected an edit"),
    }
    assert!(matches!(
        editor.update(Message::VolumeToLufs, Some(&cue), None, now),
        Update::MatchVolume(Match::Lufs)
    ));
    assert!(matches!(
        editor.update(Message::VolumeToPeak, Some(&cue), None, now),
        Update::MatchVolume(Match::Peak)
    ));
}

fn seg(start: f64, end: f64, volume: Decibels) -> EnvelopeSegment {
    EnvelopeSegment {
        start: DurationRange::new(start).unwrap(),
        end: DurationRange::new(end).unwrap(),
        volume,
    }
}

fn analyzed() -> Editor {
    Editor {
        file: FileInfo {
            duration: Some(secs(10)),
            sound_start: Some(secs(1)),
            sound_end: Some(secs(9)),
            ..FileInfo::default()
        },
        ..Editor::default()
    }
}

#[test]
fn a_dragged_envelope_is_shown_and_saved_when_the_drag_ends() {
    let mut editor = analyzed();
    let cue = audio_cue();
    let now = Instant::now();
    let dragged = vec![seg(0.0, 1.0, Decibels::new(-6.0).unwrap())];
    let range = TimeRange {
        start: 0.2,
        end: 1.0,
    };

    let changed = waveform_editor::Message::Changed {
        segments: dragged.clone(),
        range,
    };
    assert!(matches!(
        editor.update(Message::Wave(changed), Some(&cue), None, now),
        Update::None
    ));
    let (segments, shown) = editor.shown(&cue);
    assert_eq!((segments, shown), (dragged.clone(), range));

    match editor.update(
        Message::Wave(waveform_editor::Message::Commit),
        Some(&cue),
        None,
        now,
    ) {
        Update::Edit(edited) => {
            assert_eq!(cue_edit::envelope(&edited), dragged);
            assert!(matches!(&edited.params, CueParam::Audio(a) if a.start_time == Some(secs(2))));

            // It stays on screen until the backend's answer matches it.
            editor.sync(Some(&cue), &Drafts::default());
            assert!(editor.working.is_some());
            editor.sync(Some(&edited), &Drafts::default());
            assert!(editor.working.is_none());
        }
        _ => panic!("expected an edit"),
    }
}

/// Drags the envelope of `cue` to `volume`, without ending the drag.
fn drag_to(editor: &mut Editor, cue: &Cue, volume: Decibels) -> Vec<EnvelopeSegment> {
    let segments = vec![seg(0.0, 1.0, volume)];
    let _ = editor.update(
        Message::Wave(waveform_editor::Message::Changed {
            segments: segments.clone(),
            range: editor.shown(cue).1,
        }),
        Some(cue),
        None,
        Instant::now(),
    );
    segments
}

fn end_drag(editor: &mut Editor, cue: &Cue, message: waveform_editor::Message) -> Update {
    editor.update(Message::Wave(message), Some(cue), None, Instant::now())
}

#[test]
fn a_cancelled_drag_goes_back_to_the_edit_still_on_its_way() {
    let mut editor = analyzed();
    let cue = audio_cue();

    let committed = drag_to(&mut editor, &cue, Decibels::new(-6.0).unwrap());
    let Update::Edit(edited) = end_drag(&mut editor, &cue, waveform_editor::Message::Commit) else {
        panic!("expected an edit");
    };

    drag_to(&mut editor, &cue, Decibels::new(-12.0).unwrap());
    drag_to(&mut editor, &cue, Decibels::new(-18.0).unwrap());
    assert!(matches!(
        end_drag(&mut editor, &cue, waveform_editor::Message::Cancel),
        Update::None
    ));
    assert_eq!(editor.shown(&cue).0, committed);

    editor.sync(Some(&edited), &Drafts::default());
    assert!(editor.working.is_none());
}

#[test]
fn an_answer_during_a_drag_leaves_nothing_to_go_back_to() {
    let mut editor = analyzed();
    let cue = audio_cue();

    drag_to(&mut editor, &cue, Decibels::new(-6.0).unwrap());
    let Update::Edit(edited) = end_drag(&mut editor, &cue, waveform_editor::Message::Commit) else {
        panic!("expected an edit");
    };

    drag_to(&mut editor, &cue, Decibels::new(-12.0).unwrap());
    editor.sync(Some(&edited), &Drafts::default());
    let _ = end_drag(&mut editor, &edited, waveform_editor::Message::Cancel);
    assert!(editor.working.is_none());
}

#[test]
fn the_envelope_is_edited_with_the_buttons() {
    let mut editor = analyzed();
    let cue = audio_cue();
    let now = Instant::now();

    // + adds the first segment and shows the envelope.
    let with = match editor.update(Message::AddSegment, Some(&cue), None, now) {
        Update::Edit(edited) => *edited,
        _ => panic!("expected an edit"),
    };
    assert!(editor.envelope_visible);
    assert_eq!(
        cue_edit::envelope(&with),
        vec![seg(0.0, 1.0, Decibels::IDENTITY)]
    );

    // A double click splits it.
    let split = match editor.update(
        Message::Wave(waveform_editor::Message::Split(0.5)),
        Some(&with),
        None,
        now,
    ) {
        Update::Edit(edited) => *edited,
        _ => panic!("expected an edit"),
    };
    assert_eq!(cue_edit::envelope(&split).len(), 2);

    // - needs a selected segment.
    assert!(matches!(
        editor.update(Message::RemoveSegment, Some(&split), None, now),
        Update::None
    ));
    let _ = editor.update(
        Message::Wave(waveform_editor::Message::Select(1)),
        Some(&split),
        None,
        now,
    );
    match editor.update(Message::RemoveSegment, Some(&split), None, now) {
        Update::Edit(edited) => assert_eq!(cue_edit::envelope(&edited).len(), 1),
        _ => panic!("expected an edit"),
    }
    assert_eq!(
        editor.selected_in(&split),
        None,
        "the selection goes with it"
    );

    match editor.update(Message::ClearSegments, Some(&split), None, now) {
        Update::Edit(edited) => assert!(cue_edit::envelope(&edited).is_empty()),
        _ => panic!("expected an edit"),
    }
}

#[test]
fn the_plus_button_keeps_adding_segments() {
    let mut editor = analyzed();
    let mut cue = audio_cue();
    let now = Instant::now();

    for expected in 1..=4 {
        cue = match editor.update(Message::AddSegment, Some(&cue), None, now) {
            Update::Edit(edited) => *edited,
            _ => panic!("expected an edit for segment {expected}"),
        };
        assert_eq!(cue_edit::envelope(&cue).len(), expected);
    }
}

#[test]
fn a_dragged_volume_that_the_backend_rounds_still_settles() {
    let mut editor = analyzed();
    let cue = audio_cue();
    let now = Instant::now();
    let dragged = vec![seg(0.0, 1.0, Decibels::new(-3.123_456_7).unwrap())];

    let _ = editor.update(
        Message::Wave(waveform_editor::Message::Changed {
            segments: dragged,
            range: editor.shown(&cue).1,
        }),
        Some(&cue),
        None,
        now,
    );
    let Update::Edit(edited) = editor.update(
        Message::Wave(waveform_editor::Message::Commit),
        Some(&cue),
        None,
        now,
    ) else {
        panic!("expected an edit");
    };

    // The backend keeps the volume as an f32, so it does not equal the
    // dragged f64 exactly.
    editor.sync(Some(&edited), &Drafts::default());
    assert!(editor.working.is_none());
}

#[test]
fn a_drag_that_changes_nothing_does_not_stay() {
    let mut editor = analyzed();
    let cue = audio_cue();
    let now = Instant::now();

    let (segments, range) = editor.shown(&cue);
    let _ = editor.update(
        Message::Wave(waveform_editor::Message::Changed { segments, range }),
        Some(&cue),
        None,
        now,
    );
    assert!(matches!(
        editor.update(
            Message::Wave(waveform_editor::Message::Commit),
            Some(&cue),
            None,
            now
        ),
        Update::None
    ));
    assert!(editor.working.is_none());
}

#[test]
fn skipping_silence_moves_the_markers_to_the_first_and_last_sound() {
    let mut editor = analyzed();
    let cue = audio_cue();
    let now = Instant::now();

    let first = match editor.update(Message::SkipFirstSilence, Some(&cue), None, now) {
        Update::Edit(edited) => *edited,
        _ => panic!("expected an edit"),
    };
    assert!(
        matches!(&first.params, CueParam::Audio(a) if a.start_time == Some(secs(1)) && a.end_time.is_none())
    );

    match editor.update(Message::SkipLastSilence, Some(&first), None, now) {
        Update::Edit(edited) => {
            assert!(
                matches!(&edited.params, CueParam::Audio(a) if a.start_time == Some(secs(1)) && a.end_time == Some(secs(9)))
            );
        }
        _ => panic!("expected an edit"),
    }

    // Without analysis there is nothing to skip to.
    let mut unknown = Editor::default();
    assert!(matches!(
        unknown.update(Message::SkipFirstSilence, Some(&cue), None, now),
        Update::None
    ));
}

#[test]
fn a_click_while_playing_seeks() {
    let mut editor = Editor::default();
    let cue = audio_cue();
    assert!(matches!(
        editor.update(
            Message::Wave(waveform_editor::Message::Seek(secs(4))),
            Some(&cue),
            None,
            Instant::now()
        ),
        Update::Seek(id, seconds) if id == cue.id && seconds == secs(4)
    ));
}

#[test]
fn picking_audio_asks_the_app() {
    let mut editor = Editor::default();
    let cue = cue();
    assert!(matches!(
        editor.update(Message::PickAudio, Some(&cue), None, Instant::now()),
        Update::PickAudio(id) if id == cue.id
    ));
}

#[test]
fn only_its_own_fields_are_owned() {
    assert!(owns(NOTES));
    assert!(!owns(FieldId("renumber.start")));
}

#[test]
fn a_range_rounded_to_nanoseconds_still_settles() {
    let mut editor = Editor {
        file: FileInfo {
            duration: Some(Duration::from_millis(100)),
            ..FileInfo::default()
        },
        ..Editor::default()
    };
    let cue = audio_cue();
    let (segments, _) = editor.shown(&cue);
    let range = TimeRange {
        start: 101.0 / 401.0,
        end: 1.0,
    };

    let _ = editor.update(
        Message::Wave(waveform_editor::Message::Changed { segments, range }),
        Some(&cue),
        None,
        Instant::now(),
    );
    let Update::Edit(edited) = end_drag(&mut editor, &cue, waveform_editor::Message::Commit) else {
        panic!("expected an edit");
    };

    editor.sync(Some(&edited), &Drafts::default());
    assert!(editor.working.is_none());
}
