// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! Hands touches to content that only knows the mouse (`iced_aw`'s menu
//! bar), as the events of the left button. The content's overlay is treated
//! the same. A touch is replaced, not repeated, so nothing inside acts on it
//! twice; only a lost finger is passed on as well, to cancel it.

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, touch};

/// The events that stand for `event`, each with the cursor to give it; any
/// other event as it is. A press is preceded by a move, as the content may
/// follow the pointer to know what is pressed.
///
/// A lost finger must not activate anything. It is passed on as it is first,
/// which makes a button forget the press. The menu bar only knows the
/// release, so one follows, and a move, both without a cursor: nothing is
/// under it, and the menu closes.
fn as_mouse(event: &Event, cursor: mouse::Cursor) -> Vec<(Event, mouse::Cursor)> {
    let Event::Touch(touch) = event else {
        return vec![(event.clone(), cursor)];
    };
    let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    match *touch {
        touch::Event::FingerPressed { position, .. } => vec![
            (Event::Mouse(mouse::Event::CursorMoved { position }), cursor),
            (
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                cursor,
            ),
        ],
        touch::Event::FingerMoved { position, .. } => {
            vec![(Event::Mouse(mouse::Event::CursorMoved { position }), cursor)]
        }
        touch::Event::FingerLifted { .. } => vec![(release, cursor)],
        touch::Event::FingerLost { position, .. } => vec![
            (event.clone(), cursor),
            (release, mouse::Cursor::Unavailable),
            (
                Event::Mouse(mouse::Event::CursorMoved { position }),
                mouse::Cursor::Unavailable,
            ),
        ],
    }
}

/// What a press does when the move ahead of it changed the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterMove {
    Press,
    /// The move was the whole answer. On the bar of an open menu it is what
    /// shows another menu (as hovering does for a mouse), and a press would
    /// then close that one on the release.
    Skip,
}

/// Runs `update` once per event that stands for `event`, each with a shell
/// of its own: the capture of one must not hide the next.
fn forward<Message>(
    event: &Event,
    cursor: mouse::Cursor,
    shell: &mut Shell<'_, Message>,
    after_move: AfterMove,
    mut update: impl FnMut(&Event, mouse::Cursor, &mut Shell<'_, Message>),
) {
    let mut moved_layout = false;
    for (event, cursor) in as_mouse(event, cursor) {
        let press = matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_)));
        if press && moved_layout && after_move == AfterMove::Skip {
            continue;
        }
        let mut messages = Vec::new();
        let mut local = Shell::new(&mut messages);
        update(&event, cursor, &mut local);
        moved_layout |= matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. }))
            && local.is_layout_invalid();
        shell.merge(local, |message| message);
    }
}

/// `content`, answering a finger as it answers the left button.
pub fn touch_mouse<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(TouchMouse {
        content: content.into(),
    })
}

struct TouchMouse<'a, Message> {
    content: Element<'a, Message>,
}

impl<Message> Widget<Message, Theme, Renderer> for TouchMouse<'_, Message> {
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
        // The content holds the bar.
        forward(
            event,
            cursor,
            shell,
            AfterMove::Skip,
            |event, cursor, shell| {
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
            },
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
        self.content
            .as_widget_mut()
            .overlay(
                &mut tree.children[0],
                layout,
                renderer,
                viewport,
                translation,
            )
            .map(wrap)
    }
}

fn wrap<'a, Message: 'a>(
    inner: overlay::Element<'a, Message, Theme, Renderer>,
) -> overlay::Element<'a, Message, Theme, Renderer> {
    overlay::Element::new(Box::new(TouchOverlay { inner }))
}

struct TouchOverlay<'a, Message> {
    inner: overlay::Element<'a, Message, Theme, Renderer>,
}

impl<Message> overlay::Overlay<Message, Theme, Renderer> for TouchOverlay<'_, Message> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        self.inner.as_overlay_mut().layout(renderer, bounds)
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.inner
            .as_overlay()
            .draw(renderer, theme, style, layout, cursor);
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.inner
            .as_overlay_mut()
            .operate(layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        // In a dropdown a press is meant for the entry, whatever the move
        // ahead of it closed.
        forward(
            event,
            cursor,
            shell,
            AfterMove::Press,
            |event, cursor, shell| {
                self.inner
                    .as_overlay_mut()
                    .update(event, layout, cursor, renderer, clipboard, shell);
            },
        );
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner
            .as_overlay()
            .mouse_interaction(layout, cursor, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        layout: Layout<'b>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.inner
            .as_overlay_mut()
            .overlay(layout, renderer)
            .map(wrap)
    }

    fn index(&self) -> f32 {
        self.inner.as_overlay().index()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Point;

    const HERE: Point = Point::new(12.0, 8.0);
    const CURSOR: mouse::Cursor = mouse::Cursor::Available(HERE);

    fn moved() -> Event {
        Event::Mouse(mouse::Event::CursorMoved { position: HERE })
    }

    fn released() -> Event {
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
    }

    #[test]
    fn a_finger_going_down_moves_the_pointer_and_presses() {
        let event = Event::Touch(touch::Event::FingerPressed {
            id: touch::Finger(1),
            position: HERE,
        });
        let pressed = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        assert_eq!(
            as_mouse(&event, CURSOR),
            vec![(moved(), CURSOR), (pressed, CURSOR)]
        );
    }

    #[test]
    fn a_finger_coming_up_releases() {
        let event = Event::Touch(touch::Event::FingerLifted {
            id: touch::Finger(1),
            position: HERE,
        });
        assert_eq!(as_mouse(&event, CURSOR), vec![(released(), CURSOR)]);
    }

    #[test]
    fn a_lost_finger_is_never_released_over_anything() {
        let event = Event::Touch(touch::Event::FingerLost {
            id: touch::Finger(1),
            position: HERE,
        });
        let nowhere = mouse::Cursor::Unavailable;
        assert_eq!(
            as_mouse(&event, CURSOR),
            vec![
                (event.clone(), CURSOR),
                (released(), nowhere),
                (moved(), nowhere),
            ]
        );
    }

    /// The events content gets for a finger going down, when a move changes
    /// its layout or not.
    fn pressed_content(after_move: AfterMove, move_changes_layout: bool) -> usize {
        let event = Event::Touch(touch::Event::FingerPressed {
            id: touch::Finger(1),
            position: HERE,
        });
        let mut messages = Vec::<()>::new();
        let mut shell = Shell::new(&mut messages);
        let mut given = 0;
        forward(&event, CURSOR, &mut shell, after_move, |event, _, shell| {
            given += 1;
            if move_changes_layout
                && matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. }))
            {
                shell.invalidate_layout();
            }
        });
        given
    }

    #[test]
    fn a_finger_that_shows_another_menu_does_not_press() {
        assert_eq!(pressed_content(AfterMove::Skip, true), 1);
        assert_eq!(pressed_content(AfterMove::Skip, false), 2);
        assert_eq!(pressed_content(AfterMove::Press, true), 2);
    }

    #[test]
    fn the_mouse_is_passed_on_as_it_is() {
        assert_eq!(as_mouse(&moved(), CURSOR), vec![(moved(), CURSOR)]);
    }
}
