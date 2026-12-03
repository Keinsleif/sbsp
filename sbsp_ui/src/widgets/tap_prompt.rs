// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! Makes a tap of a finger on a text field ask for its text (the field is
//! not edited on the canvas).
//!
//! The web build draws on a canvas, so the on-screen keyboard of a touch
//! screen never appears for a focused `text_input`. [`tap_to_prompt`] wraps
//! the field: a finger that goes down on it and comes up again without
//! moving is a tap and sends the message given (which makes the app ask the
//! browser for a text, `platform::text_prompt`). The touches never reach the
//! field itself, so it is not focused. Everything else, the mouse and the
//! keyboard included, goes through untouched. Outside the web build the
//! field is returned as it is.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, touch};

/// How far, in logical pixels, a finger may move and still make a tap.
const TAP_SLOP: f32 = 10.0;

/// `content`, answering a tap with `on_tap`.
pub fn tap_to_prompt<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    on_tap: Message,
) -> Element<'a, Message> {
    let content = content.into();
    if cfg!(target_arch = "wasm32") {
        Element::new(TapPrompt { content, on_tap })
    } else {
        content
    }
}

/// What the wrapper does with a touch event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Not about the field: the field gets it.
    Pass,
    /// Part of a tap in progress: kept from the field.
    Swallow,
    /// The finger came up: the tap is complete.
    Tap,
}

/// The finger that went down on the field, and where.
#[derive(Debug, Default)]
struct Tap {
    pressed: Option<(touch::Finger, Point)>,
}

impl Tap {
    fn step(&mut self, event: &touch::Event, bounds: Rectangle) -> Step {
        match *event {
            touch::Event::FingerPressed { id, position } if bounds.contains(position) => {
                self.pressed = Some((id, position));
                Step::Swallow
            }
            touch::Event::FingerMoved { id, position } => match self.pressed {
                Some((finger, start)) if finger == id => {
                    if start.distance(position) > TAP_SLOP {
                        // A drag (the scrolling of a page), not a tap.
                        self.pressed = None;
                        Step::Pass
                    } else {
                        Step::Swallow
                    }
                }
                _ => Step::Pass,
            },
            touch::Event::FingerLifted { id, position } => match self.pressed {
                Some((finger, _)) if finger == id => {
                    self.pressed = None;
                    if bounds.contains(position) {
                        Step::Tap
                    } else {
                        Step::Swallow
                    }
                }
                _ => Step::Pass,
            },
            touch::Event::FingerLost { id, .. } => match self.pressed {
                Some((finger, _)) if finger == id => {
                    self.pressed = None;
                    Step::Swallow
                }
                _ => Step::Pass,
            },
            touch::Event::FingerPressed { .. } => Step::Pass,
        }
    }
}

struct TapPrompt<'a, Message> {
    content: Element<'a, Message>,
    on_tap: Message,
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for TapPrompt<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Tap>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Tap::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Touch(touch_event) = event {
            let translated_event = translate_touch(touch_event, cursor, viewport);
            let visible_bounds = visible_field_bounds(layout.bounds(), viewport);
            match tree
                .state
                .downcast_mut::<Tap>()
                .step(&translated_event, visible_bounds)
            {
                Step::Pass => {}
                Step::Swallow => {
                    shell.capture_event();
                    return;
                }
                Step::Tap => {
                    shell.publish(self.on_tap.clone());
                    shell.capture_event();
                    return;
                }
            }
        }

        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// Convert the screen coordinates of a touch event into the same content
/// coordinate system as `layout.bounds()`.
fn translate_touch(
    event: &touch::Event,
    cursor: mouse::Cursor,
    viewport: &Rectangle,
) -> touch::Event {
    let offset = match *event {
        touch::Event::FingerPressed { position, .. }
        | touch::Event::FingerMoved { position, .. }
        | touch::Event::FingerLifted { position, .. }
        | touch::Event::FingerLost { position, .. } => {
            if let Some(cursor_pos) = cursor.position() {
                cursor_pos - position
            } else {
                Vector::new(viewport.x, viewport.y)
            }
        }
    };

    match *event {
        touch::Event::FingerPressed { id, position } => touch::Event::FingerPressed {
            id,
            position: position + offset,
        },
        touch::Event::FingerMoved { id, position } => touch::Event::FingerMoved {
            id,
            position: position + offset,
        },
        touch::Event::FingerLifted { id, position } => touch::Event::FingerLifted {
            id,
            position: position + offset,
        },
        touch::Event::FingerLost { id, position } => touch::Event::FingerLost {
            id,
            position: position + offset,
        },
    }
}

/// Returns the intersection of the field's layout area and the visible viewport.
fn visible_field_bounds(bounds: Rectangle, viewport: &Rectangle) -> Rectangle {
    bounds.intersection(viewport).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELD: Rectangle = Rectangle {
        x: 100.0,
        y: 100.0,
        width: 80.0,
        height: 20.0,
    };
    const INSIDE: Point = Point::new(120.0, 110.0);
    const OUTSIDE: Point = Point::new(10.0, 10.0);

    fn finger(id: u64) -> touch::Finger {
        touch::Finger(id)
    }

    fn pressed(id: u64, position: Point) -> touch::Event {
        touch::Event::FingerPressed {
            id: finger(id),
            position,
        }
    }

    fn moved(id: u64, position: Point) -> touch::Event {
        touch::Event::FingerMoved {
            id: finger(id),
            position,
        }
    }

    fn lifted(id: u64, position: Point) -> touch::Event {
        touch::Event::FingerLifted {
            id: finger(id),
            position,
        }
    }

    #[test]
    fn a_finger_down_and_up_on_the_field_is_a_tap() {
        let mut tap = Tap::default();
        assert_eq!(tap.step(&pressed(1, INSIDE), FIELD), Step::Swallow);
        assert_eq!(tap.step(&lifted(1, INSIDE), FIELD), Step::Tap);
    }

    #[test]
    fn a_small_move_is_still_a_tap() {
        let mut tap = Tap::default();
        tap.step(&pressed(1, INSIDE), FIELD);
        let nudged = Point::new(INSIDE.x + 3.0, INSIDE.y);
        assert_eq!(tap.step(&moved(1, nudged), FIELD), Step::Swallow);
        assert_eq!(tap.step(&lifted(1, nudged), FIELD), Step::Tap);
    }

    #[test]
    fn a_drag_is_not_a_tap() {
        let mut tap = Tap::default();
        tap.step(&pressed(1, INSIDE), FIELD);
        let dragged = Point::new(INSIDE.x, INSIDE.y + 30.0);
        assert_eq!(tap.step(&moved(1, dragged), FIELD), Step::Pass);
        assert_eq!(tap.step(&lifted(1, INSIDE), FIELD), Step::Pass);
    }

    #[test]
    fn a_press_outside_the_field_is_not_ours() {
        let mut tap = Tap::default();
        assert_eq!(tap.step(&pressed(1, OUTSIDE), FIELD), Step::Pass);
        assert_eq!(tap.step(&lifted(1, INSIDE), FIELD), Step::Pass);
    }

    #[test]
    fn lifting_outside_the_field_ends_the_tap_without_one() {
        let mut tap = Tap::default();
        tap.step(&pressed(1, INSIDE), FIELD);
        assert_eq!(tap.step(&lifted(1, OUTSIDE), FIELD), Step::Swallow);
        assert_eq!(tap.step(&lifted(1, INSIDE), FIELD), Step::Pass);
    }

    #[test]
    fn a_lost_finger_cancels_the_tap() {
        let mut tap = Tap::default();
        tap.step(&pressed(1, INSIDE), FIELD);
        let lost = touch::Event::FingerLost {
            id: finger(1),
            position: INSIDE,
        };
        assert_eq!(tap.step(&lost, FIELD), Step::Swallow);
        assert_eq!(tap.step(&lifted(1, INSIDE), FIELD), Step::Pass);
    }

    #[test]
    fn another_finger_is_not_the_tap() {
        let mut tap = Tap::default();
        tap.step(&pressed(1, INSIDE), FIELD);
        assert_eq!(tap.step(&moved(2, OUTSIDE), FIELD), Step::Pass);
        assert_eq!(tap.step(&lifted(2, INSIDE), FIELD), Step::Pass);
        assert_eq!(tap.step(&lifted(1, INSIDE), FIELD), Step::Tap);
    }

    #[test]
    fn scrolled_tap_hits_field_when_cursor_is_translated() {
        let mut tap = Tap::default();
        // On the layout, the field is located at y = 300.0–320.0.
        let field = Rectangle {
            x: 100.0,
            y: 300.0,
            width: 80.0,
            height: 20.0,
        };
        // Scrolled down by 200px (y = 110.0 on the screen corresponds to y = 310.0 within the content)
        let viewport = Rectangle {
            x: 0.0,
            y: 200.0,
            width: 400.0,
            height: 300.0,
        };
        let screen_pos = Point::new(120.0, 110.0);
        let translated_cursor = mouse::Cursor::Available(Point::new(120.0, 310.0));

        let visible_bounds = visible_field_bounds(field, &viewport);
        let p = translate_touch(&pressed(1, screen_pos), translated_cursor, &viewport);
        let l = translate_touch(&lifted(1, screen_pos), translated_cursor, &viewport);

        assert_eq!(tap.step(&p, visible_bounds), Step::Swallow);
        assert_eq!(tap.step(&l, visible_bounds), Step::Tap);
    }

    #[test]
    fn scrolled_tap_falls_back_to_viewport_offset_when_cursor_unavailable() {
        let mut tap = Tap::default();
        let field = Rectangle {
            x: 100.0,
            y: 300.0,
            width: 80.0,
            height: 20.0,
        };
        let viewport = Rectangle {
            x: 0.0,
            y: 200.0,
            width: 400.0,
            height: 300.0,
        };
        let screen_pos = Point::new(120.0, 110.0);
        let unavailable_cursor = mouse::Cursor::Unavailable;

        let visible_bounds = visible_field_bounds(field, &viewport);
        let p = translate_touch(&pressed(1, screen_pos), unavailable_cursor, &viewport);
        let l = translate_touch(&lifted(1, screen_pos), unavailable_cursor, &viewport);

        assert_eq!(tap.step(&p, visible_bounds), Step::Swallow);
        assert_eq!(tap.step(&l, visible_bounds), Step::Tap);
    }

    #[test]
    fn tap_on_unscrolled_position_does_not_hit_scrolled_out_field() {
        let mut tap = Tap::default();
        // A field that was located at y = 100.0–120.0 before scrolling
        let scrolled_out_field = FIELD;
        // Because it was scrolled down 200px, this field is outside the viewport.
        let viewport = Rectangle {
            x: 0.0,
            y: 200.0,
            width: 400.0,
            height: 300.0,
        };
        // Tap y = 110.0 (the original position) on the screen.
        let screen_pos = INSIDE;
        let translated_cursor = mouse::Cursor::Available(Point::new(120.0, 310.0));

        let visible_bounds = visible_field_bounds(scrolled_out_field, &viewport);
        let p = translate_touch(&pressed(1, screen_pos), translated_cursor, &viewport);
        let l = translate_touch(&lifted(1, screen_pos), translated_cursor, &viewport);

        assert_eq!(tap.step(&p, visible_bounds), Step::Pass);
        assert_eq!(tap.step(&l, visible_bounds), Step::Pass);
    }

    #[test]
    fn partially_clipped_field_only_accepts_taps_inside_viewport() {
        let mut tap = Tap::default();
        // Field spanning y = 190.0–210.0 (the upper half, 190–200, is cut off outside the viewport)
        let field = Rectangle {
            x: 100.0,
            y: 190.0,
            width: 80.0,
            height: 20.0,
        };
        let viewport = Rectangle {
            x: 0.0,
            y: 200.0,
            width: 400.0,
            height: 300.0,
        };
        let visible_bounds = visible_field_bounds(field, &viewport);

        // Taps in the upper, partially cut-off portion (content coordinate y = 195.0, screen coordinate y = -5.0) are ignored.
        let clipped_screen = Point::new(120.0, -5.0);
        let clipped_cursor = mouse::Cursor::Available(Point::new(120.0, 195.0));
        let p_clipped = translate_touch(&pressed(1, clipped_screen), clipped_cursor, &viewport);
        assert_eq!(tap.step(&p_clipped, visible_bounds), Step::Pass);

        // Taps on the visible lower half (content coordinate y = 205.0, screen coordinate y = 5.0) are valid.
        let visible_screen = Point::new(120.0, 5.0);
        let visible_cursor = mouse::Cursor::Available(Point::new(120.0, 205.0));
        let p_visible = translate_touch(&pressed(2, visible_screen), visible_cursor, &viewport);
        let l_visible = translate_touch(&lifted(2, visible_screen), visible_cursor, &viewport);
        assert_eq!(tap.step(&p_visible, visible_bounds), Step::Swallow);
        assert_eq!(tap.step(&l_visible, visible_bounds), Step::Tap);
    }
}
