// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! A press-and-release that sends a message, for what sits in a scrollable
//! that a finger scrolls.
//!
//! A `mouse_area` answers the press and takes the event, and a scrollable
//! starts a touch scroll only from a press that nothing took: a list of rows
//! made of `mouse_area`s cannot be scrolled by a finger that starts on a row,
//! and every touch would act on the row it started on. [`tap`] leaves the
//! press alone and answers when the pointer comes up on the content, if it
//! has not gone further than [`TAP_SLOP`] since (a finger that moves is
//! scrolling, not tapping). The mouse is answered the same way, on the
//! release of the left button.
//!
//! A press that something inside took (a button) is not a tap.
//!
//! [`press_or_tap`] is the same for a finger, but answers the mouse on the
//! press, for what a mouse acts on at once.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, touch};

/// How far, in logical pixels, a finger may move and still make a tap. The
/// distance is between the positions in the events, so scrolling the
/// content under the finger does not change it.
const TAP_SLOP: f32 = 10.0;

/// `content`, answering a tap or a click with `on_tap`.
pub fn tap<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    on_tap: Message,
) -> Element<'a, Message> {
    Element::new(Tap {
        content: content.into(),
        on_tap,
        mouse_on_press: false,
    })
}

/// As [`tap`], but the left button is answered on the press (and takes it,
/// as a `mouse_area` does); only a finger has to come up again.
pub fn press_or_tap<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    on_tap: Message,
) -> Element<'a, Message> {
    Element::new(Tap {
        content: content.into(),
        on_tap,
        mouse_on_press: true,
    })
}

/// What went down on the content, and has not come up yet.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pressed {
    Mouse,
    Finger(touch::Finger, Point),
}

#[derive(Debug, Default)]
struct State {
    pressed: Option<Pressed>,
}

impl State {
    /// Follows the event; `over` is whether the pointer is over the
    /// content. True when the event completes a tap.
    fn step(&mut self, event: &Event, over: bool) -> bool {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                self.pressed = over.then_some(Pressed::Mouse);
                false
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                over && self.pressed.take() == Some(Pressed::Mouse)
            }
            Event::Touch(touch::Event::FingerPressed { id, position }) => {
                self.pressed = over.then_some(Pressed::Finger(*id, *position));
                false
            }
            Event::Touch(touch::Event::FingerMoved { id, position }) => {
                if let Some(Pressed::Finger(finger, start)) = self.pressed
                    && finger == *id
                    && start.distance(*position) > TAP_SLOP
                {
                    // A drag: the scrolling of the list.
                    self.pressed = None;
                }
                false
            }
            Event::Touch(touch::Event::FingerLifted { id, .. }) => match self.pressed {
                Some(Pressed::Finger(finger, _)) if finger == *id => {
                    self.pressed = None;
                    over
                }
                _ => false,
            },
            Event::Touch(touch::Event::FingerLost { id, .. }) => {
                if matches!(self.pressed, Some(Pressed::Finger(finger, _)) if finger == *id) {
                    self.pressed = None;
                }
                false
            }
            _ => false,
        }
    }
}

struct Tap<'a, Message> {
    content: Element<'a, Message>,
    on_tap: Message,
    /// Whether the mouse is answered on the press instead of the release.
    mouse_on_press: bool,
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Tap<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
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

        let state = tree.state.downcast_mut::<State>();
        if shell.is_event_captured() {
            // Something inside took it (a button): not ours.
            state.pressed = None;
            return;
        }

        if self.mouse_on_press
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            )
        {
            state.pressed = None;
            if cursor.is_over(layout.bounds()) {
                shell.publish(self.on_tap.clone());
                shell.capture_event();
            }
            return;
        }

        if state.step(event, cursor.is_over(layout.bounds())) {
            shell.publish(self.on_tap.clone());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Point = Point::new(120.0, 110.0);

    fn pressed(id: u64, position: Point) -> Event {
        Event::Touch(touch::Event::FingerPressed {
            id: touch::Finger(id),
            position,
        })
    }

    fn moved(id: u64, position: Point) -> Event {
        Event::Touch(touch::Event::FingerMoved {
            id: touch::Finger(id),
            position,
        })
    }

    fn lifted(id: u64, position: Point) -> Event {
        Event::Touch(touch::Event::FingerLifted {
            id: touch::Finger(id),
            position,
        })
    }

    #[test]
    fn a_press_does_not_act_before_the_release() {
        let mut state = State::default();
        assert!(!state.step(&pressed(1, HERE), true));
        assert!(state.step(&lifted(1, HERE), true));
    }

    #[test]
    fn a_small_move_is_still_a_tap() {
        let mut state = State::default();
        state.step(&pressed(1, HERE), true);
        let nudged = Point::new(HERE.x + 3.0, HERE.y + 3.0);
        assert!(!state.step(&moved(1, nudged), true));
        assert!(state.step(&lifted(1, nudged), true));
    }

    #[test]
    fn a_drag_is_not_a_tap() {
        let mut state = State::default();
        state.step(&pressed(1, HERE), true);
        let far = Point::new(HERE.x, HERE.y + 40.0);
        state.step(&moved(1, far), true);
        assert!(!state.step(&lifted(1, far), true));
    }

    #[test]
    fn a_press_elsewhere_is_not_a_tap() {
        let mut state = State::default();
        state.step(&pressed(1, HERE), false);
        assert!(!state.step(&lifted(1, HERE), true));
    }

    #[test]
    fn another_finger_does_not_end_the_tap() {
        let mut state = State::default();
        state.step(&pressed(1, HERE), true);
        assert!(!state.step(&lifted(2, HERE), true));
        assert!(state.step(&lifted(1, HERE), true));
    }

    #[test]
    fn the_left_button_taps_on_release() {
        let mut state = State::default();
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        assert!(!state.step(&press, true));
        assert!(state.step(&release, true));
        assert!(!state.step(&release, true));
    }
}
