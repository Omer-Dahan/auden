//! A single-line text box. Text goes in through the platform's input handler, so Hebrew layouts
//! and input methods work. The caret stays at the end: typing, pasting and Backspace.

use std::ops::Range;

use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, FocusHandle, Focusable, Pixels,
    Point, UTF16Selection, Window, canvas, div, prelude::*, px,
};

use crate::kit::{self, t};
use crate::theme as th;

/// A look the box is held in whatever the keyboard does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Focused,
    /// Shows its value and takes no input.
    Disabled,
}

pub struct Field {
    text: String,
    /// Bytes at the end of `text` that an input method is still composing.
    marked: usize,
    /// Digits and addresses of mail run left to right; names run with the interface.
    latin: bool,
    focus: FocusHandle,
    held: Option<Held>,
}

impl Field {
    pub fn new(latin: bool, cx: &mut Context<Self>) -> Self {
        Field {
            text: String::new(),
            marked: 0,
            latin,
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            held: None,
        }
    }

    pub fn hold(&mut self, held: Held) {
        self.held = Some(held);
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = text.to_owned();
        self.marked = 0;
        cx.notify();
    }

    /// Replaces the composed tail, if any, with `new`.
    fn put(&mut self, new: &str, composing: bool, cx: &mut Context<Self>) {
        self.text.truncate(self.text.len() - self.marked);
        let start = self.text.len();
        self.text.extend(new.chars().filter(|c| !c.is_control()));
        self.marked = if composing {
            self.text.len() - start
        } else {
            0
        };
        cx.notify();
    }

    fn end_utf16(&self) -> usize {
        self.text.encode_utf16().count()
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self.text.encode_utf16().collect();
        units.get(range).map(String::from_utf16_lossy)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.end_utf16();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let tail = &self.text[self.text.len() - self.marked..];
        let end = self.end_utf16();
        (self.marked > 0).then(|| end - tail.encode_utf16().count()..end)
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = 0;
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put(text, false, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put(text, true, cx);
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.end_utf16())
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.held == Some(Held::Disabled);
        let focused = match self.held {
            Some(held) => held == Held::Focused,
            None => self.focus.is_focused(window),
        };
        let caret = focused.then(|| div().w(px(1.)).h(px(16.)).flex_none().bg(th::ink()));
        let shown = (!self.text.is_empty()).then(|| {
            if self.latin {
                kit::ltr(&self.text).into()
            } else {
                t(&self.text)
            }
        });
        // Left to right data keeps its caret on the right; Hebrew text has it on the left.
        let line = if self.latin { div().flex() } else { kit::row() };
        let line = line
            .size_full()
            .items_center()
            .overflow_hidden()
            .when(self.latin, |d| d.justify_end())
            .children(shown)
            .children(caret);
        let (focus, entity) = (self.focus.clone(), cx.entity());
        let input = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .absolute()
        .size_full();
        let base = div()
            .id("field")
            .relative()
            .w_full()
            .h(px(th::CTL_H))
            .px(px(th::S_8))
            .rounded(px(th::R_CTL))
            .border_1();
        if disabled {
            return base
                .bg(th::wash())
                .border_color(th::line())
                .text_color(th::subtle())
                .child(line);
        }
        base.track_focus(&self.focus)
            .bg(th::surface())
            .border_color(th::line_strong())
            .cursor_text()
            .focus(kit::ring)
            .when(self.held == Some(Held::Focused), kit::ring)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                match key.key.as_str() {
                    "backspace" => {
                        this.marked = 0;
                        this.text.pop();
                        cx.notify();
                    }
                    "v" if key.modifiers.secondary(cx) => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            this.put(&text, false, cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(input)
            .child(line)
    }
}
