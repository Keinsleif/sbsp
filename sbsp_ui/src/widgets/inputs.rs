// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! The input parts the editors are built from.
//!
//! None of these hold a value. A field shows what it is given and reports
//! what the user does as [`field::Message`]; the owner of the value runs
//! the message through [`field::Drafts`] and turns a finished edit into a
//! value with the matching `domain::field::commit_*`. The faders report
//! their own movement (`FaderMessage`): `Moved` while dragging (the owner
//! updates its local value) and `Released` at the end (the owner sends the
//! change to the backend once).

use std::fmt::Display;

use crate::platform::time::{Duration, Instant};

use iced::widget::{Space, button, canvas, column, row, slider, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme, mouse};
use sbsp_backend::model::units::{Decibels, Pan};

use crate::domain::fader::{decibels_to_fader, fader_to_decibels};
use crate::domain::field::{NumberSpec, TimeSpec, format_number, format_time, format_volume};
use crate::platform::text_prompt::InputMode;
use crate::widgets::field::{self, Drafts, FieldId, tap_prompt, text_field};
use crate::widgets::icon::{Icon, Tone, toned};

/// A small caption above a field.
pub fn labeled<'a, Message: 'a>(
    label: Option<&str>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    match label {
        Some(label) => column![
            text(label.to_string())
                .size(12)
                .style(|theme: &Theme| text::Style {
                    color: Some(
                        theme
                            .extended_palette()
                            .background
                            .base
                            .text
                            .scale_alpha(0.7)
                    ),
                }),
            content.into()
        ]
        .spacing(2)
        .into(),
        None => content.into(),
    }
}

// ---------------------------------------------------------------------
// Number

pub struct NumberInput<'a, T> {
    pub id: FieldId,
    pub label: Option<&'a str>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub value: Option<T>,
    pub spec: NumberSpec<T>,
    pub show_buttons: bool,
    pub enabled: bool,
}

pub fn number_input<'a, T>(
    input: NumberInput<'_, T>,
    drafts: &Drafts,
) -> Element<'a, field::Message>
where
    T: Display + PartialOrd + From<f32>,
{
    let NumberInput {
        id,
        label,
        prefix,
        suffix,
        value,
        spec,
        show_buttons,
        enabled,
    } = input;

    let shown = format_number(value, spec.precision);
    let mut line = row![].spacing(4).align_y(Alignment::Center);

    if let Some(prefix) = prefix {
        line = line.push(text(prefix));
    }
    line = line.push(tap_prompt(
        text_field(id, &shown, drafts, enabled).width(Length::Fill),
        id,
        label.unwrap_or(""),
        &shown,
        drafts,
        number_input_mode(&spec),
        enabled,
    ));
    if let Some(suffix) = suffix {
        line = line.push(text(suffix));
    }
    if show_buttons {
        line = line
            .push(step_button(Icon::ChevronDown, id, -1, enabled))
            .push(step_button(Icon::ChevronUp, id, 1, enabled));
    }

    labeled(label, line)
}

/// The keyboard to type a number with. The decimal pad of iOS has no minus
/// key, so a number that may be negative gets the full keyboard.
fn number_input_mode<T: PartialOrd + From<f32>>(spec: &NumberSpec<T>) -> InputMode {
    if spec.min.as_ref().is_some_and(|min| *min >= T::from(0.0)) {
        InputMode::Decimal
    } else {
        InputMode::Text
    }
}

fn step_button<'a>(
    glyph: Icon,
    id: FieldId,
    direction: i8,
    enabled: bool,
) -> Element<'a, field::Message> {
    button(toned(glyph, 16.0, Tone::Text))
        .padding(4)
        .style(button::text)
        .on_press_maybe(enabled.then_some(field::Message::Step(id, direction)))
        .into()
}

// ---------------------------------------------------------------------
// Time

pub fn time_input<'a>(
    id: FieldId,
    label: Option<&str>,
    value: Option<Duration>,
    spec: &TimeSpec,
    drafts: &Drafts,
    enabled: bool,
) -> Element<'a, field::Message> {
    let shown = format_time(value, spec);
    let field = text_field(id, &shown, drafts, enabled)
        .align_x(iced::alignment::Horizontal::Center)
        .width(Length::Fill);
    // `00:01:23.5` has colons, which the number pads do not.
    let field = tap_prompt(
        field,
        id,
        label.unwrap_or(""),
        &shown,
        drafts,
        InputMode::Text,
        enabled,
    );

    labeled(label, field)
}

// ---------------------------------------------------------------------
// Volume

pub fn volume_input<'a>(
    id: FieldId,
    title: &str,
    volume: Decibels,
    drafts: &Drafts,
    enabled: bool,
) -> Element<'a, field::Message> {
    let shown = format_volume(volume);
    // A volume is negative more often than not: the full keyboard.
    tap_prompt(
        text_field(id, &shown, drafts, enabled).width(100),
        id,
        title,
        &shown,
        drafts,
        InputMode::Text,
        enabled,
    )
}

// ---------------------------------------------------------------------
// Faders

#[derive(Debug, Clone, PartialEq)]
pub enum FaderMessage<T> {
    /// The number field next to the slider.
    Field(field::Message),
    /// The value while dragging: dB for the volume fader, -1..1 for the
    /// panning fader.
    Moved(T),
    /// The drag ended; send the value.
    Released,
    /// A disabled fader's slider still has to produce something.
    Nothing,
}

/// A label under a fader's track. A label of a higher rank is dropped
/// first when the track is too short to keep them apart.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tick {
    position: f32,
    label: &'static str,
    rank: u8,
}

const fn tick(position: f32, label: &'static str, rank: u8) -> Tick {
    Tick {
        position,
        label,
        rank,
    }
}

/// The labels name the dB the position stands for: the fader is not linear
/// below -10 dB (`domain::fader`).
const VOLUME_TICKS: [Tick; 9] = [
    tick(10.0, "10", 1),
    tick(5.0, "5", 2),
    tick(0.0, "0", 0),
    tick(-5.0, "-5", 2),
    tick(-10.0, "-10", 1),
    tick(-15.0, "-20", 2),
    tick(-20.0, "-30", 2),
    tick(-25.0, "-40", 2),
    tick(-30.0, "-60", 1),
];

const PANNING_TICKS: [Tick; 3] = [tick(-64.0, "L", 0), tick(0.0, "C", 0), tick(64.0, "R", 0)];

/// The least room, in pixels, between two neighbouring labels' centers.
const MIN_TICK_GAP: f32 = 32.0;

/// The labels to draw on a track `span` pixels long: as many ranks as keep
/// every neighbour at least [`MIN_TICK_GAP`] apart, and always the rank 0
/// ones.
fn visible_ticks(ticks: &[Tick], min: f32, max: f32, span: f32) -> Vec<Tick> {
    let top = ticks.iter().map(|tick| tick.rank).max().unwrap_or(0);
    for limit in (0..=top).rev() {
        let mut shown: Vec<Tick> = ticks
            .iter()
            .copied()
            .filter(|tick| tick.rank <= limit)
            .collect();
        shown.sort_by(|a, b| a.position.total_cmp(&b.position));
        let apart = shown.windows(2).all(|pair| {
            let gap = (pair[1].position - pair[0].position) / (max - min) * span;
            gap >= MIN_TICK_GAP
        });
        if apart || limit == 0 {
            return shown;
        }
    }
    Vec::new()
}

const FADER_MIN: f32 = -30.0;
const FADER_MAX: f32 = 10.0;
const PANNING_RANGE: f32 = 64.0;

pub struct VolumeFader<'a> {
    pub id: FieldId,
    pub label: &'a str,
    pub volume: Decibels,
    pub enabled: bool,
}

pub fn volume_fader<'a>(
    fader: VolumeFader<'_>,
    drafts: &Drafts,
) -> Element<'a, FaderMessage<Decibels>> {
    let VolumeFader {
        id,
        label,
        volume,
        enabled,
    } = fader;

    let header = row![
        text(label.to_string()),
        Space::new().width(Length::Fill),
        volume_input(id, label, volume, drafts, enabled).map(FaderMessage::Field),
    ]
    .align_y(Alignment::Center);

    let position = decibels_to_fader(volume).clamp(FADER_MIN, FADER_MAX);
    let track = if enabled {
        slider(FADER_MIN..=FADER_MAX, position, |position| {
            if let Some(db) = fader_to_decibels(position) {
                FaderMessage::Moved(db)
            } else {
                FaderMessage::Nothing
            }
        })
        .step(0.05_f32)
        .on_release(FaderMessage::Released)
    } else {
        slider(FADER_MIN..=FADER_MAX, position, |_| FaderMessage::Nothing)
    };

    column![
        header,
        ticks::<Decibels>(&VOLUME_TICKS, FADER_MIN, FADER_MAX),
        track
    ]
    .spacing(2)
    .into()
}

pub struct PanningFader<'a> {
    pub id: FieldId,
    pub label: &'a str,
    pub panning: Pan,
    pub enabled: bool,
}

pub fn panning_fader<'a>(
    fader: PanningFader<'_>,
    drafts: &Drafts,
) -> Element<'a, FaderMessage<Pan>> {
    let PanningFader {
        id,
        label,
        panning,
        enabled,
    } = fader;

    let prefix = if panning < Pan::CENTER {
        "L "
    } else if panning > Pan::CENTER {
        "R "
    } else {
        "C "
    };
    let input = number_input(
        NumberInput {
            id,
            label: None,
            prefix: Some(prefix.to_string()),
            suffix: None,
            value: Some(panning.as_f32() as f64),
            spec: NumberSpec {
                min: Some(-1.0),
                max: Some(1.0),
                step: 1.0 / 8.0,
                precision: 3,
            },
            show_buttons: false,
            enabled,
        },
        drafts,
    )
    .map(FaderMessage::Field);

    let header = row![
        text(label.to_string()),
        Space::new().width(Length::Fill),
        row![input].width(140),
    ]
    .align_y(Alignment::Center);

    let position = (panning.as_f32() * PANNING_RANGE).clamp(-PANNING_RANGE, PANNING_RANGE);
    let range = -PANNING_RANGE..=PANNING_RANGE;
    let track = if enabled {
        slider(range, position, |position| {
            let normalized_pan_f32 = (position / PANNING_RANGE).clamp(-1.0, 1.0);
            if let Some(pan) = Pan::new(normalized_pan_f32) {
                FaderMessage::Moved(pan)
            } else {
                FaderMessage::Nothing
            }
        })
        .step(1.0_f32)
        .on_release(FaderMessage::Released)
    } else {
        slider(range, position, |_| FaderMessage::Nothing)
    };

    column![
        header,
        ticks::<Pan>(&PANNING_TICKS, -PANNING_RANGE, PANNING_RANGE),
        track
    ]
    .spacing(2)
    .into()
}

/// Two quick releases are a double click, which resets a fader to its
/// default. (A `mouse_area` around the slider cannot see it: the slider
/// captures the press.) One per fader, kept by whoever owns its value.
#[derive(Debug, Default, Clone, Copy)]
pub struct DoubleRelease {
    last: Option<Instant>,
}

impl DoubleRelease {
    pub const WINDOW: Duration = Duration::from_millis(400);

    /// Records a release; true if it completes a double click.
    pub fn released(&mut self, now: Instant) -> bool {
        let double = self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) <= Self::WINDOW);
        // A third quick release starts over rather than counting again.
        self.last = if double { None } else { Some(now) };
        double
    }
}

// ---------------------------------------------------------------------
// Tick labels

/// Room the slider's handle takes at each end of the track, so labels
/// line up with where the handle actually sits.
const HANDLE_INSET: f32 = 8.0;
const TICKS_HEIGHT: f32 = 14.0;

fn ticks<T>(ticks: &[Tick], min: f32, max: f32) -> canvas::Canvas<Ticks, FaderMessage<T>> {
    canvas::Canvas::new(Ticks {
        ticks: ticks.to_vec(),
        min,
        max,
    })
    .width(Length::Fill)
    .height(TICKS_HEIGHT)
}

struct Ticks {
    ticks: Vec<Tick>,
    min: f32,
    max: f32,
}

impl<Message> canvas::Program<Message> for Ticks {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let color: Color = theme
            .extended_palette()
            .background
            .base
            .text
            .scale_alpha(0.7);
        let span = (bounds.width - HANDLE_INSET * 2.0).max(0.0);

        for tick in visible_ticks(&self.ticks, self.min, self.max, span) {
            let fraction = (tick.position - self.min) / (self.max - self.min);
            frame.fill_text(canvas::Text {
                content: tick.label.to_string(),
                position: Point::new(HANDLE_INSET + span * fraction, 0.0),
                color,
                size: 10.0.into(),
                align_x: iced::alignment::Horizontal::Center.into(),
                align_y: iced::alignment::Vertical::Top,
                font: crate::theme::fonts::UI,
                ..canvas::Text::default()
            });
        }

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_quick_release_is_a_double_click() {
        let mut state = DoubleRelease::default();
        let start = Instant::now();

        assert!(!state.released(start));
        assert!(state.released(start + Duration::from_millis(200)));
    }

    #[test]
    fn slow_releases_are_not_a_double_click() {
        let mut state = DoubleRelease::default();
        let start = Instant::now();

        assert!(!state.released(start));
        assert!(!state.released(start + Duration::from_millis(900)));
        // ...but the slow one starts a new pair.
        assert!(state.released(start + Duration::from_millis(1000)));
    }

    #[test]
    fn a_third_quick_release_starts_over() {
        let mut state = DoubleRelease::default();
        let start = Instant::now();

        assert!(!state.released(start));
        assert!(state.released(start + Duration::from_millis(100)));
        assert!(!state.released(start + Duration::from_millis(200)));
    }

    #[test]
    fn only_a_number_that_cannot_be_negative_gets_the_decimal_pad() {
        let spec = |min| NumberSpec {
            min,
            ..NumberSpec::default()
        };

        assert_eq!(number_input_mode(&spec(Some(0.0))), InputMode::Decimal);
        assert_eq!(number_input_mode(&spec(Some(1.0))), InputMode::Decimal);
        assert_eq!(number_input_mode(&spec(Some(-1.0))), InputMode::Text);
        assert_eq!(number_input_mode(&spec(None)), InputMode::Text);
    }

    #[test]
    fn every_tick_sits_inside_its_fader() {
        for tick in VOLUME_TICKS {
            assert!(
                (FADER_MIN..=FADER_MAX).contains(&tick.position),
                "{}",
                tick.position
            );
        }
    }

    #[test]
    fn the_tick_labels_name_the_decibels_of_their_position() {
        for tick in VOLUME_TICKS {
            let decibels = fader_to_decibels(tick.position).unwrap();
            let expected: Decibels = Decibels::new(tick.label.parse().unwrap()).unwrap();
            assert!(
                (decibels - expected).as_db_f32().abs() < 1e-9,
                "{}: {decibels} vs {}",
                tick.position,
                tick.label
            );
        }
    }

    #[test]
    fn a_longer_track_shows_more_labels() {
        let shown = |span| visible_ticks(&VOLUME_TICKS, FADER_MIN, FADER_MAX, span).len();

        assert_eq!(shown(40.0), 1);
        assert_eq!(shown(140.0), 4);
        assert_eq!(shown(300.0), 9);
    }

    #[test]
    fn the_labels_kept_stay_in_order_and_include_zero() {
        let shown = visible_ticks(&VOLUME_TICKS, FADER_MIN, FADER_MAX, 140.0);

        assert!(
            shown
                .windows(2)
                .all(|pair| pair[0].position < pair[1].position)
        );
        assert!(shown.iter().any(|tick| tick.label == "0"));
    }
}
