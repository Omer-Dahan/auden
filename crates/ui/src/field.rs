//! A single-line text box. Text goes in through the platform's input handler, so Hebrew layouts
//! and input methods work. The caret moves as it looks on screen, also in right-to-left and mixed
//! text. Shift with the arrows, Home or End selects, and Ctrl+A, C, X, V and Z work as usual.
//! `AccountPicker` is a searchable list of accounts on top of it.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    Anchor, App, Bounds, ClipboardItem, Context, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, Pixels, Point, ScrollHandle,
    SharedString, TextRun, UTF16Selection, Window, anchored, canvas, deferred, div, fill, point,
    prelude::*, px, size,
};
use unicode_bidi::{BidiInfo, Level};

use crate::kit::{self, Icon, MenuItem, Variant, ltr, t};
use crate::theme as th;

const CARET_H: f32 = 16.;
const PICKER_W: f32 = 320.;
const LIST_MAX_H: f32 = 300.;

/// A look the box is held in whatever the keyboard does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Focused,
    /// Shows its value and takes no input.
    Disabled,
}

pub struct Field {
    text: String,
    /// Byte index in `text` where typing goes.
    caret: usize,
    /// Bytes before the caret that an input method is still composing.
    marked: usize,
    /// The other end of the selection; the caret is the moving one.
    anchor: Option<usize>,
    /// Text and caret before each change, for Ctrl+Z.
    history: Vec<(String, usize)>,
    /// A run of typing is under way: it is undone in one step.
    typing: bool,
    /// Digits and addresses of mail run left to right; names run with the interface.
    latin: bool,
    focus: FocusHandle,
    held: Option<Held>,
    /// A key or a password: shown as stars, and not copied out.
    secret: bool,
}

impl Field {
    pub fn new(latin: bool, cx: &mut Context<Self>) -> Self {
        Field {
            text: String::new(),
            caret: 0,
            marked: 0,
            anchor: None,
            history: Vec::new(),
            typing: false,
            latin,
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            held: None,
            secret: false,
        }
    }

    /// The box shows a star for each byte, so the caret stays where it is in the real text.
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    fn displayed(&self) -> String {
        if self.secret {
            "*".repeat(self.text.len())
        } else {
            self.text.clone()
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
        self.caret = self.text.len();
        self.marked = 0;
        self.anchor = None;
        self.history.clear();
        self.typing = false;
        cx.notify();
    }

    /// The selected bytes of `text`, if any.
    fn selection(&self) -> Option<Range<usize>> {
        let anchor = self.anchor.filter(|&a| a != self.caret)?;
        Some(anchor.min(self.caret)..anchor.max(self.caret))
    }

    fn remember(&mut self) {
        // Undo leaves the caret after what it brings back.
        let caret = self.selection().map_or(self.caret, |s| s.end);
        self.history.push((self.text.clone(), caret));
    }

    fn remove(&mut self, range: Range<usize>) {
        if !range.is_empty() {
            self.remember();
            self.caret = range.start;
            self.text.replace_range(range, "");
        }
        self.anchor = None;
        self.typing = false;
    }

    fn copy_selection(&self, cx: &mut Context<Self>) {
        if let Some(range) = self.selection()
            && !self.secret
        {
            let item = ClipboardItem::new_string(self.text[range].to_owned());
            cx.write_to_clipboard(item);
        }
    }

    /// Replaces the composed part, or else the selection, with `new`.
    fn put(&mut self, new: &str, composing: bool, cx: &mut Context<Self>) {
        let new: String = new.chars().filter(|c| !c.is_control()).collect();
        let range = match self.selection() {
            _ if self.marked > 0 => self.caret - self.marked..self.caret,
            Some(selected) => selected,
            None => self.caret..self.caret,
        };
        // What an input method composes belongs to the step it started.
        if self.marked == 0 && !(range.is_empty() && new.is_empty()) {
            let one = new.chars().count() == 1;
            if !(self.typing && one && range.is_empty()) {
                self.remember();
            }
            self.typing = one || composing;
        }
        let start = range.start;
        self.text.replace_range(range, &new);
        self.anchor = None;
        self.caret = start + new.len();
        self.marked = if composing { new.len() } else { 0 };
        cx.notify();
    }

    fn utf16(&self, to: usize) -> usize {
        self.text[..to].encode_utf16().count()
    }

    /// Editing and cursor keys; false for any other key.
    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = &event.keystroke;
        let command = key.modifiers.secondary(cx) && !key.modifiers.shift;
        match key.key.as_str() {
            "backspace" => {
                let previous = self.text[..self.caret].chars().next_back();
                let start = self.caret - previous.map_or(0, char::len_utf8);
                self.remove(self.selection().unwrap_or(start..self.caret));
            }
            "delete" => {
                let next = self.text[self.caret..].chars().next();
                let end = self.caret + next.map_or(0, char::len_utf8);
                self.remove(self.selection().unwrap_or(self.caret..end));
            }
            "left" | "right" | "home" | "end" => self.travel(&key.key, key.modifiers.shift),
            "a" if command => {
                self.anchor = Some(0);
                self.caret = self.text.len();
                self.typing = false;
            }
            "c" if command => self.copy_selection(cx),
            "x" if command => {
                self.copy_selection(cx);
                if let Some(range) = self.selection() {
                    self.remove(range);
                }
            }
            "z" if command => {
                if let Some((text, caret)) = self.history.pop() {
                    self.text = text;
                    self.caret = caret;
                }
                self.anchor = None;
                self.typing = false;
            }
            "v" if key.modifiers.secondary(cx) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.marked = 0;
                    self.typing = false;
                    self.put(&text, false, cx);
                    self.typing = false;
                }
                return true;
            }
            _ => return false,
        }
        self.marked = 0;
        cx.notify();
        true
    }

    /// Moves the caret; with Shift held, the selection goes with it.
    fn travel(&mut self, key: &str, selecting: bool) {
        let rtl = !self.latin;
        let selected = self.selection();
        if selecting {
            self.anchor.get_or_insert(self.caret);
        } else {
            self.anchor = None;
        }
        self.caret = match (key, selected) {
            ("home", _) => 0,
            ("end", _) => self.text.len(),
            // An arrow leaves a selection at its end on that side of the screen.
            (side, Some(range)) if !selecting => {
                let slot = |&i: &usize| caret_slot(&self.text, i, rtl).1;
                let ends = [range.start, range.end].into_iter();
                let end = if side == "left" {
                    ends.min_by_key(slot)
                } else {
                    ends.max_by_key(slot)
                };
                end.unwrap_or(self.caret)
            }
            (side, _) => step(&self.text, self.caret, rtl, side == "left"),
        };
        self.typing = false;
    }
}

/// The characters of `text` from left to right on the screen, and whether each runs right to left.
fn visual_order(text: &str, rtl: bool) -> (Vec<usize>, Vec<Level>) {
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(text, Some(base));
    let Some(para) = info.paragraphs.first() else {
        return (Vec::new(), Vec::new());
    };
    let levels = info.reordered_levels_per_char(para, para.range.clone());
    (BidiInfo::reorder_visual(&levels), levels)
}

/// The visual order, and how many characters of it are left of the caret. The caret sits on the
/// trailing edge of the character typed before it.
fn caret_slot(text: &str, caret: usize, rtl: bool) -> (Vec<usize>, usize) {
    let (order, levels) = visual_order(text, rtl);
    if order.is_empty() {
        return (order, 0);
    }
    let typed = text[..caret].chars().count();
    let ch = typed.saturating_sub(1);
    let at = order.iter().position(|&i| i == ch).unwrap_or(0);
    // After a character: its left edge if it runs right to left. Before the first: the other one.
    let right_edge = levels[ch].is_rtl() == (typed == 0);
    (order, at + usize::from(right_edge))
}

/// The parts of `text` left of the caret, each in one piece, for measuring where to draw it.
fn left_of_caret(text: &str, caret: usize, rtl: bool) -> Vec<Range<usize>> {
    let (order, slot) = caret_slot(text, caret, rtl);
    pieces(text, &order[..slot])
}

/// The characters numbered in `order`, as ranges of bytes, neighbours joined.
fn pieces(text: &str, order: &[usize]) -> Vec<Range<usize>> {
    let chars: Vec<Range<usize>> = text
        .char_indices()
        .map(|(i, c)| i..i + c.len_utf8())
        .collect();
    let mut parts: Vec<Range<usize>> = Vec::new();
    for &i in order {
        let next = chars[i].clone();
        match parts.last_mut() {
            Some(part) if part.end == next.start => part.end = next.end,
            Some(part) if part.start == next.end => part.start = next.start,
            _ => parts.push(next),
        }
    }
    parts
}

/// The stretches of the screen that `selected` covers, counted in characters from the left. In
/// mixed text one selection can show as several.
fn selected_slots(text: &str, selected: &Range<usize>, rtl: bool) -> Vec<Range<usize>> {
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let mut slots: Vec<Range<usize>> = Vec::new();
    for (slot, &ch) in visual_order(text, rtl).0.iter().enumerate() {
        if !selected.contains(&starts[ch]) {
            continue;
        }
        match slots.last_mut() {
            Some(last) if last.end == slot => last.end += 1,
            _ => slots.push(slot..slot + 1),
        }
    }
    slots
}

/// Where the left or the right arrow takes the caret: the nearest place on that side of the screen.
fn step(text: &str, caret: usize, rtl: bool, left: bool) -> usize {
    let here = caret_slot(text, caret, rtl).1;
    text.char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .map(|i| (i, caret_slot(text, i, rtl).1))
        .filter(|&(_, slot)| if left { slot < here } else { slot > here })
        .min_by_key(|&(i, slot)| (slot.abs_diff(here), i.abs_diff(caret)))
        .map_or(caret, |(i, _)| i)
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
        let selected = self.selection().unwrap_or(self.caret..self.caret);
        Some(UTF16Selection {
            range: self.utf16(selected.start)..self.utf16(selected.end),
            reversed: self.anchor.is_some_and(|a| a > self.caret),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let start = self.caret - self.marked;
        (self.marked > 0).then(|| self.utf16(start)..self.utf16(self.caret))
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
        Some(self.utf16(self.caret))
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.held == Some(Held::Disabled);
        let focused = match self.held {
            Some(held) => held == Held::Focused,
            None => self.focus.is_focused(window),
        };
        let displayed = self.displayed();
        let shown: Option<SharedString> = (!displayed.is_empty()).then(|| {
            if self.latin {
                ltr(&displayed).into()
            } else {
                t(&displayed)
            }
        });
        // Drawn over the text, measured with the font the text itself gets.
        let caret = focused.then(|| {
            let (text, at, rtl) = (displayed.clone(), self.caret, !self.latin);
            let selected = self.selection();
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let style = window.text_style();
                    let font_size = style.font_size.to_pixels(window.rem_size());
                    let width = |parts: Vec<Range<usize>>| {
                        let mut x = px(0.);
                        for part in parts {
                            let part: SharedString = text[part].to_owned().into();
                            let run = TextRun {
                                len: part.len(),
                                font: style.font(),
                                color: th::ink(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            x += window
                                .text_system()
                                .shape_line(part, font_size, &[run], None)
                                .width;
                        }
                        x
                    };
                    let x = width(left_of_caret(&text, at, rtl));
                    let marks: Vec<(Pixels, Pixels)> =
                        selected.as_ref().map_or_else(Vec::new, |selected| {
                            let order = visual_order(&text, rtl).0;
                            selected_slots(&text, selected, rtl)
                                .into_iter()
                                .map(|s| {
                                    let from = width(pieces(&text, &order[..s.start]));
                                    (from, width(pieces(&text, &order[..s.end])))
                                })
                                .collect()
                        });
                    let top = (bounds.size.height - px(CARET_H)) / 2.;
                    // Laid over the letters, so light enough to read them through.
                    let mut mark = th::signal();
                    mark.a = 0.25;
                    for (from, to) in marks {
                        let area = size(to - from, px(CARET_H));
                        let origin = bounds.origin + point(from, top);
                        window.paint_quad(fill(Bounds::new(origin, area), mark));
                    }
                    window.paint_quad(fill(
                        Bounds::new(bounds.origin + point(x, top), size(px(1.), px(CARET_H))),
                        th::ink(),
                    ));
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        });
        // Room for the caret after the last letter.
        let words = div()
            .relative()
            .flex_none()
            .h_full()
            .flex()
            .items_center()
            .min_w(px(1.))
            .pr(px(1.))
            .children(shown)
            .children(caret);
        let line = if self.latin { div().flex() } else { kit::row() };
        let line = line
            .size_full()
            .items_center()
            .overflow_hidden()
            .when(self.latin, |d| d.justify_end())
            .child(words);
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
        kit::revealable(base.track_focus(&self.focus))
            .key_context("Field")
            .bg(th::surface())
            .border_color(th::line_strong())
            .cursor_text()
            .focus(kit::ring)
            .when(self.held == Some(Held::Focused), kit::ring)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.key(event, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(input)
            .child(line)
    }
}

// ---------------------------------------------------------------- account picker

/// The accounts, by code and name, that fit every word of `query`: in the name, or at the start
/// of the code.
fn matching(accounts: &[(u32, String)], query: &str) -> Vec<u32> {
    let query = query.to_lowercase();
    accounts
        .iter()
        .filter(|(code, name)| {
            let (code, name) = (code.to_string(), name.to_lowercase());
            query
                .split_whitespace()
                .all(|word| code.starts_with(word) || name.contains(word))
        })
        .map(|a| a.0)
        .collect()
}

/// The account that was picked, or `None` for no particular one.
pub struct Picked(pub Option<u32>);

/// A box showing one account that opens to a search by code or name: F11, Enter or a click open
/// it, Up and Down move, Enter picks and Esc closes.
pub struct AccountPicker {
    accounts: Vec<(u32, String)>,
    selected: Option<u32>,
    /// What "no particular account" is called.
    none: &'static str,
    search: Entity<Field>,
    /// The search text the highlight belongs to.
    query: String,
    hot: usize,
    open: bool,
    /// When a press outside closed the list: the same press must not reopen it.
    closed: Option<Instant>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl EventEmitter<Picked> for AccountPicker {}

/// The box itself, not the search inside the open list.
impl Focusable for AccountPicker {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AccountPicker {
    pub fn new(none: &'static str, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new(false, cx));
        cx.observe(&search, |this, search, cx| {
            let query = search.read(cx).text();
            if this.query != query {
                this.query = query.to_owned();
                this.hot = 0;
                this.scroll.scroll_to_item(0);
                cx.notify();
            }
        })
        .detach();
        AccountPicker {
            accounts: Vec::new(),
            selected: None,
            none,
            search,
            query: String::new(),
            hot: 0,
            open: false,
            closed: None,
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn show(
        &mut self,
        accounts: Vec<(u32, String)>,
        selected: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        self.accounts = accounts;
        self.selected = selected;
        cx.notify();
    }

    /// The rows on offer. "No particular account" leads until something is searched for.
    fn offered(&self) -> Vec<Option<u32>> {
        let none = self.query.trim().is_empty().then_some(None);
        let found = matching(&self.accounts, &self.query).into_iter().map(Some);
        none.into_iter().chain(found).collect()
    }

    fn label(&self, code: Option<u32>) -> SharedString {
        let Some(code) = code else {
            return t(self.none);
        };
        let name = self.accounts.iter().find(|a| a.0 == code);
        let name = name.map_or("", |a| a.1.as_str());
        t(&format!("{} {name}", ltr(code.to_string())))
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        self.search.update(cx, |f, cx| f.set("", cx));
        self.query.clear();
        let picked = self.offered().iter().position(|&c| c == self.selected);
        self.hot = picked.unwrap_or(0);
        self.scroll.scroll_to_item(self.hot);
        self.open = true;
        window.focus(&self.search.focus_handle(cx), cx);
        cx.notify();
    }

    /// `AUDEN_DIALOG=picker-search`: a search with the caret inside it, for screenshots.
    pub fn type_search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |f, cx| {
            f.set(text, cx);
            f.caret = step(&f.text, f.caret, true, false);
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn pick(&mut self, code: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = code;
        self.close(window, cx);
        cx.emit(Picked(code));
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.offered();
        match event.keystroke.key.as_str() {
            "down" => self.hot = (self.hot + 1) % rows.len().max(1),
            "up" => self.hot = (self.hot + rows.len().saturating_sub(1)) % rows.len().max(1),
            "enter" => {
                if let Some(&code) = rows.get(self.hot) {
                    self.pick(code, window, cx);
                }
            }
            "escape" => self.close(window, cx),
            _ => return,
        }
        self.scroll.scroll_to_item(self.hot);
        cx.stop_propagation();
        // Or Enter goes on to click the box that just got the focus back.
        window.prevent_default();
        cx.notify();
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.offered();
        let items = rows
            .iter()
            .map(|&code| {
                let mut item = MenuItem::new(self.label(code));
                item.checked = code == self.selected;
                item
            })
            .collect();
        let view = cx.entity();
        let none_found = rows
            .is_empty()
            .then(|| kit::fill(kit::para(t("לא נמצא חשבון"))).p(px(th::S_12)));
        let id: SharedString = "account-choice".into();
        let choices = kit::menu_rows(
            &id,
            items,
            self.hot,
            true,
            move |i, window, cx: &mut App| {
                let code = rows[i];
                view.update(cx, |this, cx| this.pick(code, window, cx));
            },
        );
        div()
            .id("account-popup")
            .occlude()
            .w(px(PICKER_W))
            .p(px(th::S_4))
            .flex()
            .flex_col()
            .gap(px(th::S_4))
            .rounded(px(th::R_POP))
            .bg(th::overlay())
            .border_1()
            .border_color(th::divider())
            .shadow(th::float())
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &kit::FocusNext, _, cx| {
                this.open = false;
                cx.notify();
                cx.propagate();
            }))
            .on_action(cx.listener(|this, _: &kit::FocusPrev, _, cx| {
                this.open = false;
                cx.notify();
                cx.propagate();
            }))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.open = false;
                this.closed = Some(Instant::now());
                cx.notify();
            }))
            .child(self.search.clone())
            .child(
                div()
                    .id("account-choices")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .max_h(px(LIST_MAX_H))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(choices),
            )
            .children(none_found)
    }
}

impl Render for AccountPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger = kit::button(
            "account-picker",
            self.label(self.selected),
            Variant::Standard,
        )
        .track_focus(&self.focus)
        .w(px(240.))
        .px(px(th::S_12))
        .justify_between()
        .when(th::is_rtl(), |d| d.flex_row_reverse())
        .child(kit::icon(Icon::Down, 14., th::muted()))
        .on_mouse_down(MouseButton::Left, |_, _, _| kit::close_menu())
        .on_click(cx.listener(|this, _, window, cx| {
            let same_press = this
                .closed
                .take()
                .is_some_and(|at| at.elapsed() < Duration::from_millis(500));
            if !same_press {
                this.open(window, cx);
            }
        }));
        let list = self.open.then(|| {
            // Hangs from the box's start edge.
            let (hang, corner) = if th::is_rtl() {
                (div().right(px(0.)), Anchor::TopRight)
            } else {
                (div().left(px(0.)), Anchor::TopLeft)
            };
            hang.absolute().top(px(th::CTL_H + th::S_4)).child(
                deferred(
                    anchored()
                        .anchor(corner)
                        .snap_to_window_with_margin(px(8.))
                        .child(self.list(cx)),
                )
                .with_priority(1),
            )
        });
        div().relative().flex_none().child(trigger).children(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::keys::press;
    use gpui::{TestAppContext, VisualTestContext};

    /// A focused Hebrew box with `text` typed into it, one character at a time.
    fn typed<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Field>, &'a mut VisualTestContext) {
        let (field, cx) = cx.add_window_view(|window, cx| {
            let field = Field::new(false, cx);
            window.focus(&field.focus, cx);
            field
        });
        cx.run_until_parked();
        for c in text.chars() {
            field.update(cx, |f, cx| f.put(&c.to_string(), false, cx));
        }
        (field, cx)
    }

    fn text(field: &Entity<Field>, cx: &mut VisualTestContext) -> String {
        field.read_with(cx, |f, _| f.text.clone())
    }

    fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|c| c.text())
    }

    #[gpui::test]
    fn all_of_a_mixed_value_is_copied_cut_and_brought_back(cx: &mut TestAppContext) {
        let value = "חשבון 12 לשנת 2026";
        let (field, cx) = typed(value, cx);
        press(cx, "ctrl-a ctrl-c");
        assert_eq!(clipboard(cx).as_deref(), Some(value));
        assert_eq!(text(&field, cx), value);
        press(cx, "ctrl-x");
        assert_eq!(text(&field, cx), "");
        press(cx, "ctrl-z");
        assert_eq!(text(&field, cx), value);
        // The whole run of typing is one step.
        press(cx, "ctrl-z ctrl-z");
        assert_eq!(text(&field, cx), "");
    }

    #[gpui::test]
    fn shift_selects_part_of_a_number_inside_hebrew(cx: &mut TestAppContext) {
        let (field, cx) = typed("חשבון 12", cx);
        press(cx, "shift-left ctrl-c");
        assert_eq!(clipboard(cx).as_deref(), Some("2"));
        press(cx, "ctrl-x");
        assert_eq!(text(&field, cx), "חשבון 1");
        press(cx, "ctrl-v");
        assert_eq!(text(&field, cx), "חשבון 12");
        press(cx, "ctrl-z ctrl-z");
        assert_eq!(text(&field, cx), "חשבון 12");
        press(cx, "shift-home backspace");
        assert_eq!(text(&field, cx), "");
        press(cx, "ctrl-z");
        assert_eq!(text(&field, cx), "חשבון 12");
    }

    #[gpui::test]
    fn typing_replaces_the_selection_and_an_arrow_drops_it(cx: &mut TestAppContext) {
        let (field, cx) = typed("שלום", cx);
        press(cx, "ctrl-a");
        field.update(cx, |f, cx| f.put("7", false, cx));
        assert_eq!(text(&field, cx), "7");
        press(cx, "ctrl-z");
        assert_eq!(text(&field, cx), "שלום");
        // Right goes to the right edge of the selection, which in Hebrew is the start.
        press(cx, "ctrl-a right");
        field.read_with(cx, |f, _| assert_eq!((f.caret, f.selection()), (0, None)));
        // With nothing selected, copy and cut leave the clipboard and the text alone.
        cx.write_to_clipboard(ClipboardItem::new_string("9".to_owned()));
        press(cx, "ctrl-c ctrl-x");
        assert_eq!(clipboard(cx).as_deref(), Some("9"));
        assert_eq!(text(&field, cx), "שלום");
    }

    #[test]
    fn a_selection_over_hebrew_and_digits_can_show_in_two_pieces() {
        let text = "חשבון 12";
        // All of it is one stretch.
        assert_eq!(selected_slots(text, &(0..text.len()), true), vec![0..8; 1]);
        // The space and the first digit: apart on the screen, the second digit between them.
        let from = text.find(' ').unwrap();
        assert_eq!(selected_slots(text, &(from..from + 2), true), [0..1, 2..3]);
    }

    #[test]
    fn accounts_are_found_by_code_and_by_hebrew_words() {
        let accounts = [
            (1000, "קופה"),
            (1020, "בנק לאומי"),
            (3000, "ספקים כלליים"),
            (4100, "הכנסות מחו\"ל"),
        ]
        .map(|(code, name)| (code, name.to_owned()));
        assert_eq!(matching(&accounts, ""), [1000, 1020, 3000, 4100]);
        assert_eq!(matching(&accounts, "10"), [1000, 1020]);
        assert_eq!(matching(&accounts, " לאומי בנק "), [1020]);
        assert_eq!(matching(&accounts, "ספק"), [3000]);
        assert!(matching(&accounts, "מזומן").is_empty());
    }

    #[test]
    fn the_caret_follows_the_screen_in_hebrew() {
        let text = "שלום";
        // At the end of Hebrew the caret is leftmost, at the start it is rightmost.
        assert!(left_of_caret(text, text.len(), true).is_empty());
        assert_eq!(left_of_caret(text, 0, true), vec![0..text.len(); 1]);
        // After two letters, the other two are on its left.
        assert_eq!(left_of_caret(text, 4, true), vec![4..8; 1]);
        // Right goes back toward the start of the word, left goes on.
        assert_eq!(step(text, text.len(), true, false), 6);
        assert_eq!(step(text, 6, true, true), 8);
        assert_eq!(step(text, 0, true, false), 0);
    }

    #[test]
    fn the_caret_crosses_a_number_inside_hebrew() {
        // On screen: the number, a space, then the word on its right.
        let text = "חשבון 12";
        let end = text.len();
        // The end of the text is after the number, not at the left end of the line.
        assert_eq!(left_of_caret(text, end, true), vec![end - 2..end; 1]);
        // Left from there goes into the number, between its digits.
        assert_eq!(step(text, end, true, true), end - 1);
        // Holding an arrow stops at the edge instead of going round.
        for left in [true, false] {
            let mut caret = 0;
            for _ in 0..text.len() {
                caret = step(text, caret, true, left);
            }
            assert_eq!(step(text, caret, true, left), caret);
        }
    }
}
