// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! Hands touches to content that only knows the mouse (`iced_aw`'s menu
//! bar), as the events of the left button. The content's overlay is treated
//! the same. A touch is replaced, not repeated, so nothing inside acts on it
//! twice.

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, touch};

/// The mouse events that stand for `event`; any other event as it is. A
/// press is preceded by a move, as the content may follow the pointer to
/// know what is pressed.
fn as_mouse(event: &Event) -> Vec<Event> {
    let Event::Touch(touch) = event else {
        return vec![event.clone()];
    };
    match *touch {
        touch::Event::FingerPressed { position, .. } => vec![
            Event::Mouse(mouse::Event::CursorMoved { position }),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        ],
        touch::Event::FingerMoved { position, .. } => {
            vec![Event::Mouse(mouse::Event::CursorMoved { position })]
        }
        touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. } => {
            vec![Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left,
            ))]
        }
    }
}

/// Runs `update` once per event that stands for `event`, each with a shell
/// of its own: the capture of one must not hide the next.
fn forward<Message>(
    event: &Event,
    shell: &mut Shell<'_, Message>,
    mut update: impl FnMut(&Event, &mut Shell<'_, Message>),
) {
    for event in as_mouse(event) {
        let mut messages = Vec::new();
        let mut local = Shell::new(&mut messages);
        update(&event, &mut local);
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
        forward(event, shell, |event, shell| {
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
        });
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
        forward(event, shell, |event, shell| {
            self.inner
                .as_overlay_mut()
                .update(event, layout, cursor, renderer, clipboard, shell);
        });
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

    #[test]
    fn a_finger_going_down_moves_the_pointer_and_presses() {
        let event = Event::Touch(touch::Event::FingerPressed {
            id: touch::Finger(1),
            position: HERE,
        });
        assert_eq!(
            as_mouse(&event),
            vec![
                Event::Mouse(mouse::Event::CursorMoved { position: HERE }),
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            ]
        );
    }

    #[test]
    fn a_finger_coming_up_releases() {
        let event = Event::Touch(touch::Event::FingerLifted {
            id: touch::Finger(1),
            position: HERE,
        });
        assert_eq!(
            as_mouse(&event),
            vec![Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left
            ))]
        );
    }

    #[test]
    fn the_mouse_is_passed_on_as_it_is() {
        let event = Event::Mouse(mouse::Event::CursorMoved { position: HERE });
        assert_eq!(as_mouse(&event), vec![event.clone()]);
    }
}
