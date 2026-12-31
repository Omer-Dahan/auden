//! Reusable UI pieces: one component per role, used by every screen. Every color/length comes from
//! `theme`; every row goes through `row()` so the layout mirrors in Hebrew; every label goes through
//! `t()` so it renders RTL.

// The shell uses only part of the kit; the screens that follow use the rest.
#![allow(dead_code)]

use crate::documents::{day, ils};
use crate::theme::{self as th, is_rtl};
use chrono::NaiveDate;
use gpui::{
    Anchor, Animation, AnimationElement, AnimationExt, AnyElement, App, Bounds, BoxShadow,
    ClickEvent, Context, Div, Element, ElementId, FocusHandle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, KeyBinding, LayoutId, MouseButton, Pixels, SharedString, Stateful, Svg,
    Window, actions, anchored, deferred, div, ease_out_quint, point, prelude::*, pulsating_between,
    px, svg,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- motion
//
// Short and purposeful only: things that appear (pages, toasts, dialogs) ease in so the eye
// catches what changed. No motion on hover: GPUI has no style transitions, so hover stays an instant color step.

/// How long a toast stays; its fade-out is timed against this.
pub const TOAST_LIFETIME: Duration = Duration::from_secs(4);

/// A page arriving: how long, and how far from its side it starts.
pub const PAGE_MS: u64 = 140;
pub const PAGE_SHIFT: f32 = 16.;
/// A dialog arriving: the card settles from `DIALOG_SCALE` of its width while the veil fades.
pub const DIALOG_MS: u64 = 150;
pub const VEIL_MS: u64 = 150;
pub const DIALOG_SCALE: f32 = 0.97;
/// A drop-down of the category bar fading in.
pub const MENU_MS: u64 = 120;

/// The widths of the two dialog cards.
pub const CONFIRM_W: f32 = 440.;
const FORM_W: f32 = 560.;

fn arrive<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    el: E,
    ms: u64,
    at: impl Fn(E, f32) -> E + 'static,
) -> AnimationElement<E> {
    let animation = Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint());
    el.with_animation(id, animation, at)
}

/// A page fading in from the side it lies on: `forward` is further along the navigation, which is
/// the left in RTL. Changing `id` replays it.
pub fn enter_page<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    el: E,
    forward: bool,
) -> AnimationElement<E> {
    let from = if forward == is_rtl() {
        -PAGE_SHIFT
    } else {
        PAGE_SHIFT
    };
    arrive(id, el, PAGE_MS, move |el, d| {
        el.opacity(d).relative().left(px(from * (1. - d)))
    })
}

/// A drop-down fading in where it hangs.
pub fn enter_menu<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    el: E,
) -> AnimationElement<E> {
    arrive(id, el, MENU_MS, |el, d| el.opacity(d))
}

/// A dialog card of width `w` settling into place. GPUI cannot scale an element, so the box grows
/// around contents of a fixed width, which therefore never rewrap.
pub fn enter_dialog<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    card: E,
    w: f32,
) -> AnimationElement<E> {
    arrive(id, card, DIALOG_MS, move |el, d| {
        el.opacity(d)
            .w(px(w * (DIALOG_SCALE + (1. - DIALOG_SCALE) * d)))
    })
}

pub fn enter_veil(id: impl Into<ElementId>) -> AnimationElement<Div> {
    let veil = div().absolute().inset_0().bg(th::veil());
    arrive(id, veil, VEIL_MS, |el, d| el.opacity(d))
}

/// A small pulsing dot for "working…" states.
pub fn busy_dot(id: impl Into<ElementId>, color: Hsla) -> AnimationElement<Div> {
    div()
        .size(px(6.))
        .flex_none()
        .rounded_full()
        .bg(color)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900))
                .repeat()
                .with_easing(pulsating_between(0.2, 1.0)),
            |el, a| el.opacity(a),
        )
}

// ---------------------------------------------------------------- feedback
//
// One vocabulary: `busy` while a long action runs, `saved` when it worked, a `Tone::Bad` banner
// when it did not.

/// Where a long action stands, for the page that started it.
#[derive(Debug)]
pub enum Progress {
    Busy,
    /// The path that was written.
    Done(String),
    Failed(String),
}

/// The words of one long action in its three states.
pub struct Wording {
    pub busy: &'static str,
    pub done: &'static str,
    pub failed: &'static str,
}

/// The busy marker: a pulsing dot and what is being done, where the outcome will appear.
pub fn busy(label: &str, detail: Option<SharedString>) -> Div {
    card().child(
        row()
            .items_center()
            .justify_center()
            .gap(px(th::S_12))
            .py(px(th::S_20))
            .child(busy_dot("busy", th::signal()))
            .child(para(t(label)))
            .children(detail.map(small)),
    )
}

/// The one success confirmation.
pub fn saved(title: SharedString, detail: Option<SharedString>) -> Div {
    banner(Tone::Ok, title, detail)
}

pub fn progress(state: &Progress, words: &Wording) -> Div {
    match state {
        Progress::Busy => busy(words.busy, None),
        Progress::Done(path) => saved(t(words.done), Some(ltr(path.clone()).into())),
        Progress::Failed(error) => banner(Tone::Bad, t(words.failed), Some(t(error))),
    }
}

/// Runs `job` off the UI thread with `slot` showing it as busy. A page that cleared the slot
/// meanwhile has moved on, and the outcome is dropped.
pub fn in_background<V: 'static>(
    view: &mut V,
    job: impl FnOnce() -> Result<String, String> + Send + 'static,
    slot: fn(&mut V) -> &mut Option<Progress>,
    cx: &mut Context<V>,
) {
    *slot(view) = Some(Progress::Busy);
    cx.notify();
    let job = cx.background_executor().spawn(async move { job() });
    cx.spawn(async move |view, cx| {
        let outcome = job.await;
        // The view is gone only when the window closed.
        let _ = view.update(cx, |view, cx| {
            let slot = slot(view);
            if matches!(slot, Some(Progress::Busy)) {
                *slot = Some(match outcome {
                    Ok(path) => Progress::Done(path),
                    Err(error) => Progress::Failed(error),
                });
                cx.notify();
            }
        });
    })
    .detach();
}

// ---------------------------------------------------------------- keyboard
//
// Every control is a tab stop (`tabbable`), so Tab / Shift+Tab walk them in paint order: the nav,
// then the page, then an open dialog. Enter and Space on a focused control are GPUI's own keyboard
// click, so any `on_click` control works from the keyboard once it is tabbable.

actions!(auden, [FocusNext, FocusPrev, DialogCancel]);
// Sent to the control Tab has just reached; it bubbles out through the areas that scroll it.
actions!(auden, [RevealFocus]);
// Where an empty state sends the user; `Shell` follows these.
actions!(auden, [ShowLauncher, NewDocument]);

/// What a global shortcut asks of `Shell`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Help,
    Home,
    Businesses,
    Customers,
    Journal,
    Documents,
    Receipts,
    Expenses,
    Bank,
    Ledger,
    Deposits,
    Reports,
    Settings,
    Invoice,
    InvoiceReceipt,
}

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = auden, no_json)]
pub struct Run(pub Command);

/// The global shortcuts: the bindings and the help sheet are both made from this list. F2, F3, F8
/// and Ctrl+F1 are the original software's; F4 and F5 wait for their screens.
const SHORTCUTS: [(Command, &[&str], &str); 15] = [
    (Command::Invoice, &["f2"], "חשבונית מס חדשה"),
    (Command::InvoiceReceipt, &["f3"], "חשבונית מס קבלה חדשה"),
    (Command::Receipts, &["f8", "ctrl-3"], "קבלות"),
    (Command::Deposits, &["f9"], "הפקדות"),
    (Command::Home, &["ctrl-0"], "בית"),
    (Command::Journal, &["ctrl-1"], "פקודות יומן"),
    (Command::Documents, &["ctrl-2"], "מסמכים"),
    (Command::Expenses, &["ctrl-4"], "חשבוניות הוצאה"),
    (Command::Customers, &["ctrl-5", "ctrl-f1"], "לקוחות"),
    (Command::Reports, &["ctrl-6"], "דוחות"),
    (Command::Settings, &["ctrl-7"], "הגדרות"),
    (Command::Bank, &["ctrl-8"], "בנק"),
    (Command::Ledger, &["ctrl-9"], "כרטסת"),
    (Command::Businesses, &["ctrl-b"], "רשימת העסקים"),
    (Command::Help, &["f1", "?"], "רשימת הקיצורים"),
];

/// Where a global shortcut works: not under a dialog, which would have its page changed.
const GLOBAL: &str = "Auden && !Dialog && !FormDialog";

fn bindings() -> Vec<KeyBinding> {
    let mut all = vec![
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrev, None),
        KeyBinding::new("escape", DialogCancel, Some("Dialog")),
    ];
    // In a text field `?` is typed, not a shortcut.
    let outside_fields = format!("{GLOBAL} && !Field");
    for (command, keys, _) in SHORTCUTS {
        for &key in keys {
            let context = if key == "?" { &outside_fields } else { GLOBAL };
            all.push(KeyBinding::new(key, Run(command), Some(context)));
        }
    }
    all
}

pub fn bind_keys(cx: &mut App) {
    // FocusNext/FocusPrev and Run are handled on the root view (`Shell::render`).
    cx.bind_keys(bindings());
}

/// The keys a screen handles itself, for the help sheet.
pub type ScreenKeys = &'static [(&'static str, &'static str)];

/// "ctrl-f1" as it is printed on a keyboard: "Ctrl+F1".
fn key_name(key: &str) -> String {
    let parts = key.split('-').map(|part| {
        let mut letters = part.chars();
        let first = letters.next().map(|c| c.to_ascii_uppercase());
        first.into_iter().chain(letters).collect::<String>()
    });
    parts.collect::<Vec<_>>().join("+")
}

/// The key printed beside a command that has a global shortcut.
pub fn shortcut_hint(command: Command) -> Option<String> {
    let found = SHORTCUTS.iter().find(|(c, ..)| *c == command);
    found.and_then(|(_, keys, _)| keys.first().map(|&key| key_name(key)))
}

const SHEET_W: f32 = 720.;

/// The F1 sheet: the shortcuts that change screens (`navigation`, inside a business) beside the
/// keys that work on every screen and those of this one. Tab stays on its button; Esc closes.
pub fn help_sheet(
    close: &FocusHandle,
    navigation: bool,
    screen: ScreenKeys,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let line = |keys: String, label: &str| {
        row()
            .w_full()
            .h(px(26.))
            .items_center()
            .justify_between()
            .gap(px(th::S_12))
            .child(para(t(label)).text_color(th::ink()))
            .child(mono(ltr(keys)))
    };
    let group = |title: &str, lines: Vec<Div>| {
        div()
            .flex()
            .flex_col()
            .child(heading(t(title)).pb(px(th::S_4)))
            .children(lines)
    };
    let listed = SHORTCUTS
        .iter()
        .filter(|(command, ..)| navigation || *command == Command::Help)
        .map(|(command, keys, label)| {
            let keys: Vec<_> = keys.iter().map(|k| key_name(k)).collect();
            (*command, line(keys.join("  ·  "), label))
        });
    let (help, pages): (Vec<_>, Vec<_>) =
        listed.partition(|(command, _)| *command == Command::Help);
    let mut everywhere: Vec<Div> = help.into_iter().map(|(_, line)| line).collect();
    everywhere.extend(
        [
            ("Tab", "לפקד הבא"),
            ("Shift+Tab", "לפקד הקודם"),
            ("Enter  ·  Space", "הפעלת הפקד"),
            ("Esc", "סגירה או ביטול"),
        ]
        .map(|(keys, label)| line(keys.to_owned(), label)),
    );
    let side = |groups: Vec<Div>| {
        div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap(px(th::S_24))
            .children(groups)
    };
    let mut general = vec![group("בכל מסך", everywhere)];
    if !screen.is_empty() {
        let lines = screen
            .iter()
            .map(|(key, label)| line((*key).to_owned(), label));
        general.push(group("במסך הזה", lines.collect()));
    }
    let mut columns = row().items_start().gap(px(th::S_24 * 2.)).p(px(th::S_24));
    if !pages.is_empty() {
        let pages = pages.into_iter().map(|(_, line)| line).collect();
        columns = columns.child(side(vec![group("מעבר בין מסכים", pages)]));
    }
    columns = columns.child(side(general));
    let on_close = Rc::new(on_close);
    let (by_click, by_key) = (on_close.clone(), on_close);
    let (stay, stay_back) = (close.clone(), close.clone());
    let title = row()
        .items_center()
        .justify_between()
        .px(px(th::S_24))
        .py(px(th::S_12))
        .border_b_1()
        .border_color(th::line())
        .child(
            div()
                .text_size(px(th::FS_20))
                .line_height(px(28.))
                .font_weight(FontWeight::BOLD)
                .child(t("קיצורי מקלדת")),
        )
        .child(
            button("help-close", t("סגירה"), Variant::Standard)
                .track_focus(close)
                .on_click(move |_, window, cx| by_click(window, cx)),
        );
    let card = div()
        .id("help")
        .key_context("Dialog")
        .on_action(move |_: &DialogCancel, window, cx| by_key(window, cx))
        .on_action(move |_: &FocusNext, window, cx| window.focus(&stay, cx))
        .on_action(move |_: &FocusPrev, window, cx| window.focus(&stay_back, cx))
        .w(px(SHEET_W))
        .max_h(gpui::relative(0.96))
        .overflow_y_scroll()
        .rounded(px(th::R_POP))
        .bg(th::overlay())
        .border_1()
        .border_color(th::divider())
        .shadow(th::float())
        .child(title)
        .child(columns);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(enter_veil("help-veil"))
        .child(enter_dialog("help-card", card, SHEET_W))
}

fn halo(color: Hsla, spread: f32, inset: bool) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset,
    }
}

/// The one focus treatment (controls get it on keyboard focus only: `focus_visible`): a 2 px
/// accent ring with a 1 px line of the background colour inside it, which keeps it apart from an
/// accent fill. It is drawn inside the control's box, so nothing moves and a scroll area cannot clip
/// it. The control needs a 1 px border (`ring_border` for borderless ones).
pub fn ring<S: Styled>(s: S) -> S {
    // Later shadows paint over earlier ones: ground up to 3 px in, then accent up to 2 px.
    s.border_color(th::signal()).shadow(vec![
        halo(th::ground(), 3., true),
        halo(th::signal(), 2., true),
    ])
}

/// A transparent 1 px border for a borderless control, for `ring` to color.
pub fn ring_border<E: Styled>(el: E) -> E {
    el.border_1().border_color(gpui::transparent_black())
}

/// Make a clickable element a tab stop that shows the focus ring. Needs an `id` (its focus
/// handle lives in the element's state) and a border.
pub fn tabbable<E: InteractiveElement + ParentElement>(el: E) -> E {
    revealable(el.tab_index(0).focus_visible(ring))
}

thread_local! {
    /// Where the control that answered the last `RevealFocus` is.
    static REVEAL: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// Let a focusable element be scrolled into view; `tabbable` controls already can.
pub fn revealable<E: InteractiveElement + ParentElement>(el: E) -> E {
    let at = Rc::new(Cell::new(Bounds::default()));
    let seen = at.clone();
    el.child(
        gpui::canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {})
            .absolute()
            .inset_0(),
    )
    .on_action(move |_: &RevealFocus, _, cx| {
        REVEAL.set(Some(at.get()));
        cx.propagate();
    })
}

/// Tab (`forward`) or Shift+Tab: move the focus on and scroll it into view. Only the keyboard
/// comes through here, so the wheel is never fought.
pub fn step_focus(forward: bool, window: &mut Window, cx: &mut App) {
    if forward {
        window.focus_next(cx);
    } else {
        window.focus_prev(cx);
    }
    reveal_focus(window, cx);
}

pub fn reveal_focus(window: &mut Window, cx: &mut App) {
    REVEAL.set(None);
    window.dispatch_action(Box::new(RevealFocus), cx);
}

/// Room kept above and below a revealed control; a table's pinned heading covers that much.
const REVEAL_MARGIN: f32 = th::TABLE_HEAD_H + th::S_8;

/// Scroll `scroll` just far enough to show the control that asked. Its top wins when it is
/// taller than the view.
fn reveal_in(scroll: &gpui::ScrollHandle, window: &mut Window) {
    // A test that is only asking where the control is.
    #[cfg(test)]
    if keys::PROBING.get() {
        return;
    }
    let Some(mut at) = REVEAL.get() else {
        return;
    };
    let view = scroll.bounds();
    let margin = px(REVEAL_MARGIN);
    let below = at.bottom() + margin - view.bottom();
    let above = at.top() - margin - view.top();
    let by = below.max(px(0.)).min(above);
    let mut offset = scroll.offset();
    let to = (offset.y - by).max(-scroll.max_offset().y).min(px(0.));
    if to != offset.y {
        // An area around this one sees the control where it ends up.
        at.origin.y += to - offset.y;
        REVEAL.set(Some(at));
        offset.y = to;
        scroll.set_offset(offset);
        window.refresh();
    }
}

thread_local! {
    /// Scroll handle of each page, kept across renders.
    static PAGE_SCROLL: RefCell<std::collections::HashMap<&'static str, gpui::ScrollHandle>> = Default::default();
}

// ---------------------------------------------------------------- states
//
// The looks of hover, press and selection are functions of the element, so a live control passes
// them to `.hover` / `.active` and the gallery applies the very same ones with the state forced.

// Hover changes a shape, not only its fill: boxes gain an edge and lift, rows and menu items a
// side marker, links an underline. Held down, a box sinks a pixel and the rest deepen one step.
// Disabled controls get none of these. GPUI applies hover over the focus ring, so an edge set on
// hover is the accent: a focused control under the pointer keeps an accent outline.

/// A card, an icon button or an outlined control under the pointer.
pub fn hover_card<S: Styled>(s: S) -> S {
    s.bg(th::surface_hover())
        .border_color(th::signal())
        .shadow(th::raise())
}

/// A box held down (cards, icon buttons, filled and outlined buttons).
pub fn press_box<S: Styled>(s: S) -> S {
    s.relative().top(px(1.)).shadow(th::pressed())
}

/// A bar along one edge, drawn inside the box, so nothing moves.
fn bar<S: Styled>(s: S, x: f32, y: f32, color: Hsla) -> S {
    s.shadow(vec![BoxShadow {
        offset: point(px(x), px(y)),
        ..halo(color, 0., true)
    }])
}

/// The accent bar on the start side of a row or a menu item.
fn marker<S: Styled>(s: S) -> S {
    let x = if is_rtl() { -3. } else { 3. };
    bar(s, x, 0., th::signal())
}

/// A link's underline. It is the box's, not the text's: GPUI misplaces a text underline under
/// right-to-left runs.
fn underline<S: Styled>(s: S, color: Hsla) -> S {
    bar(s.bg(th::wash()), 0., -2., color)
}

/// A table or list row under the pointer.
pub fn hover_row<S: Styled>(s: S) -> S {
    marker(s.bg(th::surface_hover()))
}

pub fn press_row<S: Styled>(s: S) -> S {
    marker(s.bg(th::step(th::surface_hover(), th::PRESS_STEP)))
}

/// A menu item or an offered name under the pointer.
pub fn hover_item<S: Styled>(s: S) -> S {
    marker(s.bg(th::menu_hover()))
}

pub fn press_item<S: Styled>(s: S) -> S {
    marker(s.bg(th::step(th::menu_hover(), th::PRESS_STEP)))
}

/// A tab under the pointer. The element needs a border.
pub fn hover_tab<S: Styled>(s: S) -> S {
    s.bg(th::wash()).border_color(th::divider())
}

pub fn press_tab<S: Styled>(s: S) -> S {
    s.bg(th::wash_strong())
}

/// A text link (a button without a frame) under the pointer.
pub fn hover_link<S: Styled>(s: S) -> S {
    underline(s, th::signal())
}

pub fn press_link<S: Styled>(s: S) -> S {
    s.bg(th::wash_strong())
}

/// The picked row of a table.
pub fn selected_row<S: Styled>(s: S) -> S {
    s.bg(th::wash_strong())
}

/// The box of a button that is only an icon, without any state: what a disabled one stays as.
pub fn icon_box(id: impl Into<ElementId>, i: Icon, size: f32, color: Hsla) -> Stateful<Div> {
    tabbable(ring_border(div().id(id)))
        .size(px(32.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(th::R_CTL))
        .child(icon(i, size, color))
}

/// A live icon button.
pub fn icon_button(id: impl Into<ElementId>, i: Icon, size: f32, color: Hsla) -> Stateful<Div> {
    icon_box(id, i, size, color)
        .cursor_pointer()
        .hover(hover_card)
        .active(press_box)
}

// ---------------------------------------------------------------- icons
//
// Our own line icons on a 24 px grid, one stroke weight, drawn in the text color.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Home,
    List,
    People,
    Block,
    Server,
    Monitor,
    Sliders,
    Pulse,
    Page,
    Lock,
    Unlock,
    Shield,
    Clock,
    Calendar,
    Globe,
    Network,
    Key,
    Chat,
    Palette,
    Plug,
    Tag,
    Check,
    Chevron,
    Down,
    Up,
    More,
    Info,
    Warning,
    Error,
    Success,
    Book,
    Document,
    Wallet,
    Chart,
    Wrench,
    Minimize,
    Maximize,
    Close,
}

impl Icon {
    fn path(self) -> &'static str {
        match self {
            Icon::Home => "M4 11 12 4l8 7v8.5a.5.5 0 0 1-.5.5H15v-6H9v6H4.5a.5.5 0 0 1-.5-.5z",
            Icon::List => "M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01",
            Icon::People => {
                "M9 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM2.5 20c0-3.6 2.9-6 6.5-6s6.5 2.4 6.5 6M16 4.3a3.5 3.5 0 0 1 0 6.4M18 14.6c2.1.8 3.5 2.7 3.5 5.4"
            }
            Icon::Block => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM5.7 5.7l12.6 12.6",
            Icon::Server => {
                "M4 4h16v6.5H4zM4 13.5h16V20H4zM7.5 7.25h.01M7.5 16.75h.01M11 7.25h5.5M11 16.75h5.5"
            }
            Icon::Monitor => "M3 5h18v11H3zM8.5 20h7M12 16v4",
            Icon::Sliders => {
                "M4 7h9M17 7h3M4 17h3M11 17h9M15 9.2a2.2 2.2 0 1 0 0-4.4 2.2 2.2 0 0 0 0 4.4zM9 19.2a2.2 2.2 0 1 0 0-4.4 2.2 2.2 0 0 0 0 4.4z"
            }
            Icon::Pulse => "M3 12h4l3-7 4 14 3-7h4",
            Icon::Page => "M6 3h8.5L19 7.5V21H6zM14 3v5h5M9 12.5h6.5M9 16.5h6.5",
            Icon::Lock => "M5.5 10.5h13V20h-13zM8 10.5V8a4 4 0 0 1 8 0v2.5",
            Icon::Unlock => "M5.5 10.5h13V20h-13zM8 10.5V8a4 4 0 0 1 7.7-1.5",
            Icon::Shield => "M12 3l7.5 2.8v5.7c0 4.7-3.2 7.9-7.5 9.5-4.3-1.6-7.5-4.8-7.5-9.5V5.8z",
            Icon::Clock => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7v5.5l3.5 2",
            Icon::Calendar => "M4 5.500h16V20H4zM4 10h16M8.500 3v4M15.500 3v4",
            Icon::Globe => {
                "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM3 12h18M12 3c5 5.5 5 12.5 0 18M12 3c-5 5.500-5 12.500 0 18"
            }
            Icon::Network => "M9.5 4h5v5h-5zM3.5 15h5v5h-5zM15.5 15h5v5h-5zM12 9v3M6 15v-3h12v3",
            Icon::Key => {
                "M8 16.500a4.500 4.500 0 1 0 0-9 4.500 4.500 0 0 0 0 9zM12.500 12H21v3.500M17 12v2.500"
            }
            Icon::Chat => "M4 5h16v11h-8.500L7 20v-4H4z",
            Icon::Palette => {
                "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 3v18M12 8l7.500-1.500M12 13h9M12 18l6-0.500"
            }
            Icon::Plug => "M9 3v5M15 3v5M6.500 8h11v3.500a5.500 5.500 0 0 1-11 0zM12 17v4",
            Icon::Tag => "M4 4h8l8 8-8 8-8-8zM8.500 8.500h.01",
            Icon::Check => "M5 12.5l4.5 4.5L19 7.5",
            // Points onward: right in LTR, left in RTL.
            Icon::Chevron if is_rtl() => "M14.5 6l-6 6 6 6",
            Icon::Chevron => "M9.5 6l6 6-6 6",
            Icon::Down => "M6 9.5l6 6 6-6",
            Icon::Up => "M6 14.5l6-6 6 6",
            Icon::More => "M5.500 12h.01M12 12h.01M18.500 12h.01",
            Icon::Info => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11v5.500M12 7.500h.01",
            Icon::Warning => "M12 4l9 16H3zM12 10v4.500M12 17.200h.01",
            Icon::Error => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM9 9l6 6M15 9l-6 6",
            Icon::Success => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM8 12.500l2.800 2.800L16 9.500",
            Icon::Book => {
                "M6 3.6h13.2v16.8H6a1.8 1.8 0 0 1 0-3.6h13.2M6 3.6a1.8 1.8 0 0 0-1.8 1.8v13.2"
            }
            Icon::Document => "M6 3h8.4l4.2 4.2V21H6zM14.4 3v4.2h4.2M9 12h6M9 15.6h6",
            Icon::Wallet => "M3 6h18v13.2H3zM3 10.2h18M15 15h2.4",
            Icon::Chart => "M3.6 20.4h16.8M6.6 16.8v-6M12 16.8v-12M17.4 16.8V8.4",
            Icon::Wrench => {
                "M15 3.6a4.8 4.8 0 0 0-4.6 6.4L3.6 16.8l3.6 3.6 6.8-6.8A4.8 4.8 0 0 0 20.4 9l-3 2.4-3.6-1.2-1.2-3.6z"
            }
            Icon::Minimize => "M5 12h14",
            Icon::Maximize => "M5 5h14v14H5z",
            Icon::Close => "M5 5l14 14M19 5L5 19",
        }
    }
}

pub fn icon(i: Icon, size: f32, color: Hsla) -> Svg {
    let width = if i == Icon::More { 2.6 } else { 1.6 };
    let data = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"><path d="{}"/></svg>"##,
        i.path()
    );
    svg()
        .data(data.as_bytes())
        .size(px(size))
        .flex_none()
        .text_color(color)
}

// ---------------------------------------------------------------- layout

/// Horizontal flex that mirrors in RTL (first child on the right in Hebrew).
pub fn row() -> Div {
    let d = div().flex();
    if is_rtl() {
        d.flex_row_reverse()
    } else {
        d.flex_row()
    }
}

/// Vertical flex whose children hug the start side (right in Hebrew).
pub fn col() -> Div {
    let d = div().flex().flex_col();
    if is_rtl() {
        d.items_end()
    } else {
        d.items_start()
    }
}

/// Stretch a text line to its column so it wraps, keeping start-side alignment.
pub fn fill(d: Div) -> Div {
    let d = d.w_full().min_w(px(0.));
    if is_rtl() { d.text_right() } else { d }
}

/// Body text on the start side (use for paragraphs that may wrap).
pub fn para(text: impl Into<SharedString>) -> Div {
    let d = div()
        .text_size(px(th::FS_14))
        .text_color(th::muted())
        .child(text.into());
    if is_rtl() { d.text_right() } else { d }
}

pub fn small(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(th::FS_12))
        .text_color(th::muted())
        .child(text.into())
}

pub fn strong(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(th::FS_14))
        .font_weight(FontWeight::BOLD)
        .text_color(th::ink())
        .child(text.into())
}

/// A heading inside a card, on the start side.
pub fn heading(text: impl Into<SharedString>) -> Div {
    fill(strong(text))
}

/// A fact on the end side of a settings row. Only a grand total is `strong`.
pub fn value(text: impl Into<SharedString>) -> Div {
    para(text).text_color(th::ink()).truncate()
}

/// A field under its caption.
pub fn labelled(label: &str, control: Div) -> Div {
    col().gap(px(th::S_4)).child(small(t(label))).child(control)
}

/// The filters above a list or a report: captioned fields on one line.
pub fn filter_bar() -> Div {
    row().items_start().flex_wrap().gap(px(th::S_12))
}

/// The columns of a line editor and of its headings: plain text in a cell starts on the same side
/// as the text of the fields.
pub fn columns() -> Div {
    let d = row().w_full().items_center().gap(px(th::S_8));
    if is_rtl() { d.text_right() } else { d }
}

/// Machine text (addresses in tables, fingerprints, log lines).
pub fn mono(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(th::MONO_FONT)
        .text_size(px(th::FS_12))
        .text_color(th::ink())
        .child(text.into())
}

/// A Hebrew label: GPUI has no text direction of its own, so it is wrapped in RLE ... PDF.
pub fn t(label: &str) -> SharedString {
    format!("\u{202B}{label}\u{202C}").into()
}

/// Data inside Hebrew copy keeps its own left-to-right order (LRE … PDF: the shaper honours
/// embeddings, like the RLE wrap in `t()`, but not the newer isolates).
pub fn ltr(s: impl AsRef<str>) -> String {
    format!("\u{202A}{}\u{202C}", s.as_ref())
}

/// Page header row: the title over one line about the page, and its actions on the end side.
pub fn page_title(title: SharedString, subtitle: SharedString, actions: Option<AnyElement>) -> Div {
    let words = col()
        .flex_1()
        .min_w(px(0.))
        .child(
            fill(div())
                .text_size(px(th::FS_24))
                .line_height(px(30.))
                .font_weight(FontWeight::BOLD)
                .child(title),
        )
        .child(fill(para(subtitle)).truncate());
    row()
        .items_center()
        .justify_between()
        .gap(px(th::S_16))
        .child(words)
        .children(actions)
}

fn scroll_area(id: &'static str) -> Stateful<Div> {
    let scroll = PAGE_SCROLL.with(|p| p.borrow_mut().entry(id).or_default().clone());
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .on_action(move |_: &RevealFocus, window, cx| {
            reveal_in(&scroll, window);
            cx.propagate();
        })
        .px(px(th::S_24))
}

/// A scrollable page: title row and a body column, no wider than `PAGE_W`.
pub fn page(
    id: &'static str,
    title: SharedString,
    subtitle: SharedString,
    actions: Option<AnyElement>,
    body: impl IntoElement,
) -> Stateful<Div> {
    page_with_header(id, page_title(title, subtitle, actions), body)
}

/// `page` under a title row of the caller's own.
pub fn page_with_header(id: &'static str, header: Div, body: impl IntoElement) -> Stateful<Div> {
    scroll_area(id).py(px(th::S_20)).child(
        div()
            .w_full()
            .max_w(px(th::PAGE_W))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(th::S_16))
            .child(header)
            .child(body),
    )
}

/// `page` whose title row (with its Save) stays put while a long form scrolls.
pub fn page_with_pinned_title(
    id: &'static str,
    title: SharedString,
    subtitle: SharedString,
    actions: Option<AnyElement>,
    body: impl IntoElement,
) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .px(px(th::S_24))
                .pt(px(th::S_20))
                .pb(px(th::S_16))
                .child(
                    div()
                        .w_full()
                        .max_w(px(th::PAGE_W))
                        .mx_auto()
                        .child(page_title(title, subtitle, actions)),
                ),
        )
        .child(
            div().flex_1().min_h(px(0.)).child(
                scroll_area(id)
                    .pb(px(th::S_24))
                    .child(div().w_full().max_w(px(th::PAGE_W)).mx_auto().child(body)),
            ),
        )
}

/// The page body: groups one under the other.
pub fn groups() -> Div {
    div().flex().flex_col().gap(px(th::S_24))
}

/// A titled stack of cards. The gap to the next group (24) is wider than title to card (8).
pub fn group(title: SharedString) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(th::S_4))
        .child(row().pb(px(th::S_4)).child(strong(title)))
}

/// One wrapping line under a group: what its settings have in common.
pub fn note(text: SharedString) -> Div {
    fill(small(text)).pt(px(th::S_4))
}

/// An empty card, for content that is not a settings row (tables, forms).
pub fn card() -> Div {
    div()
        .p(px(th::S_16))
        .rounded(px(th::R_POP))
        .bg(th::surface())
        .border_1()
        .border_color(th::line())
        .shadow(th::lift())
        .flex()
        .flex_col()
        .gap(px(th::S_12))
}

/// Several settings in one card with hairlines between them.
pub fn stack(rows: Vec<Div>) -> Div {
    card().p(px(0.)).gap(px(0.)).children(
        rows.into_iter()
            .enumerate()
            .map(|(i, r)| r.when(i > 0, |d| d.border_t_1().border_color(th::line()))),
    )
}

/// The settings row, the app's main building block: icon, name, one line about it, and its control
/// on the end side. `end` gives the bare row (for `stack`), `card` frames it, `link` makes it a way
/// to another page.
pub struct Setting {
    icon: Option<Icon>,
    title: SharedString,
    sub: Option<SharedString>,
    err: Option<SharedString>,
}

pub fn setting(title: SharedString) -> Setting {
    Setting {
        icon: None,
        title,
        sub: None,
        err: None,
    }
}

impl Setting {
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn sub(mut self, s: impl Into<Option<SharedString>>) -> Self {
        self.sub = s.into();
        self
    }
    /// Replaces the description while the value is not acceptable.
    pub fn err(mut self, e: Option<SharedString>) -> Self {
        self.err = e;
        self
    }
    pub fn end(self, control: impl IntoElement) -> Div {
        let sub = match (self.err, self.sub) {
            (Some(e), _) => Some(small(e).text_color(th::danger())),
            (None, Some(s)) => Some(small(s)),
            _ => None,
        };
        row()
            .items_center()
            .gap(px(th::S_16))
            .px(px(th::S_16))
            .py(px(th::S_8))
            .min_h(px(if sub.is_some() { 60. } else { 48. }))
            .children(self.icon.map(|i| icon(i, 20., th::ink())))
            .child(
                col()
                    .flex_1()
                    .min_w(px(120.))
                    .child(fill(para(self.title).text_color(th::ink())).truncate())
                    .children(sub.map(fill)),
            )
            .child(div().flex_none().max_w(gpui::relative(0.66)).child(control))
    }
    pub fn card(self, control: impl IntoElement) -> Div {
        self.end(control)
            .rounded(px(th::R_POP))
            .bg(th::surface())
            .border_1()
            .border_color(th::line())
            .shadow(th::lift())
    }
    pub fn link(
        self,
        id: impl Into<ElementId>,
        value: Option<SharedString>,
        open: impl Fn(&mut App) + 'static,
    ) -> Stateful<Div> {
        let value = row()
            .items_center()
            .gap(px(th::S_12))
            .children(value.map(para))
            .child(icon(Icon::Chevron, 16., th::muted()));
        tabbable(self.card(value).id(id))
            .cursor_pointer()
            .hover(hover_card)
            .active(press_box)
            .on_click(move |_, _, cx| open(cx))
    }
}

/// A number box and its unit after it; the unit ends where the other controls of the card do.
pub fn number(input: impl IntoElement, unit: SharedString) -> Div {
    row()
        .items_center()
        .gap(px(th::S_8))
        .child(div().w(px(96.)).child(input))
        .child(small(unit))
}

// ---------------------------------------------------------------- controls

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// Accent fill: the one suggested action of a page or form.
    Primary,
    /// Outline: every other action.
    Standard,
    /// A thin frame and plain text: the way out of a confirmation, beside the action it backs off from.
    Quiet,
    /// Outline with a danger label: destructive, available at rest without shouting.
    DangerQuiet,
    /// Red fill: the destructive button of a confirmation dialog only.
    Danger,
    /// Accent text without a frame: small actions inside rows and lists.
    Subtle,
    /// The same with danger text: removing something from a row.
    SubtleDanger,
}

/// The box every button shares.
fn frame_button(id: impl Into<ElementId>, label: SharedString) -> Stateful<Div> {
    ring_border(div().id(id))
        .h(px(th::CTL_H))
        .px(px(18.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(th::S_8))
        .rounded(px(th::R_CTL))
        .text_size(px(th::FS_14))
        .child(label)
}

pub fn button(id: impl Into<ElementId>, label: SharedString, variant: Variant) -> Stateful<Div> {
    let base = tabbable(frame_button(id, label)).cursor_pointer();
    let fill = |b: Stateful<Div>, bg: Hsla, fg: Hsla| {
        b.bg(bg).text_color(fg).font_weight(FontWeight::BOLD)
    };
    let base = match variant {
        Variant::Primary => fill(base, th::signal(), th::on_signal()).shadow(th::glow(false)),
        Variant::Danger => fill(base, th::danger(), th::on_danger()),
        Variant::Standard | Variant::DangerQuiet => base
            .bg(th::surface())
            .border_color(th::line_strong())
            .shadow(th::lift())
            .font_weight(FontWeight::BOLD)
            .text_color(if variant == Variant::Standard {
                th::ink()
            } else {
                th::danger()
            }),
        Variant::Quiet => base.border_color(th::line_strong()).text_color(th::ink()),
        Variant::Subtle | Variant::SubtleDanger => {
            base.px(px(th::S_8))
                .text_color(if variant == Variant::Subtle {
                    th::signal()
                } else {
                    th::danger()
                })
        }
    };
    base.hover(move |s| button_hover(variant, s))
        .active(move |s| button_press(variant, s))
}

/// A `Subtle` button that reads as a link before the pointer reaches it: a thin underline at rest,
/// the thicker, washed one of `hover_link` under the pointer.
pub fn link(id: impl Into<ElementId>, label: SharedString) -> Stateful<Div> {
    // Square corners: rounded ones would bend the ends of the line.
    button(id, label, Variant::Subtle)
        .rounded(px(0.))
        .shadow(vec![BoxShadow {
            offset: point(px(0.), px(-1.)),
            ..halo(th::signal(), 0., true)
        }])
}

fn button_hover<S: Styled>(variant: Variant, s: S) -> S {
    match variant {
        Variant::Primary => s.bg(th::signal_hover()).shadow(th::glow(true)),
        Variant::Danger => s.bg(th::step(th::danger(), 0.05)).shadow(th::raise()),
        Variant::Standard | Variant::DangerQuiet | Variant::Quiet => hover_card(s),
        Variant::Subtle => hover_link(s),
        Variant::SubtleDanger => underline(s, th::danger()),
    }
}

fn button_press<S: Styled>(variant: Variant, s: S) -> S {
    match variant {
        Variant::Subtle | Variant::SubtleDanger => press_link(s),
        _ => press_box(s),
    }
}

/// A state a button is drawn in without the pointer or the keyboard putting it there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Rest,
    Hover,
    Focus,
    Pressed,
}

/// `button` held in `state`, for the gallery.
pub fn button_in(
    id: impl Into<ElementId>,
    label: SharedString,
    variant: Variant,
    state: State,
) -> Stateful<Div> {
    let b = button(id, label, variant);
    match state {
        State::Rest => b,
        State::Hover => button_hover(variant, b),
        State::Focus => ring(b),
        // The pointer is still over a button that is held down.
        State::Pressed => button_press(variant, button_hover(variant, b)),
    }
}

/// A button with nothing to do right now: same box as `button`, but neutral and flat, so it does
/// not read as a faded active one, with no hover and no tab stop.
pub fn disabled_button(id: impl Into<ElementId>, label: SharedString) -> Stateful<Div> {
    frame_button(id, label)
        .bg(th::wash())
        .border_color(th::line())
        .text_color(th::subtle())
        .cursor_default()
}

/// Switch with its state in words beside it. The caller adds `.on_click(...)` to flip the value.
pub fn toggle(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    let knob =
        div()
            .size(px(12.))
            .rounded_full()
            .bg(if on { th::on_signal() } else { th::muted() });
    let track = div()
        .w(px(40.))
        .h(px(20.))
        .px(px(3.))
        .rounded_full()
        .flex()
        .items_center()
        .border_1()
        .border_color(if on { th::signal() } else { th::muted() })
        .when(on, |d| d.bg(th::signal()))
        .child(knob);
    // The knob sits at the "on" end: right in LTR, left in RTL.
    let track = if on != is_rtl() {
        track.justify_end()
    } else {
        track.justify_start()
    };
    tabbable(ring_border(row().id(id)))
        .items_center()
        .gap(px(th::S_12))
        // Room for the focus ring, taken back outside so the track lines up with the other controls.
        .p(px(3.))
        .mx(px(-4.))
        .rounded(px(th::R_CTL))
        .cursor_pointer()
        .hover(hover_card)
        .active(press_box)
        .child(para(if on { t("פועל") } else { t("כבוי") }).text_color(th::ink()))
        .child(track)
}

/// Views of one page: text with an accent underline on the open one. `on_select(index)`.
pub fn tabs(
    id: &'static str,
    options: Vec<SharedString>,
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let on_select = Rc::new(on_select);
    // Pulled out by a tab's own padding, so the first label starts on the page's edge.
    row()
        .mx(px(-th::S_12))
        .gap(px(th::S_4))
        .children(options.into_iter().enumerate().map(|(i, label)| {
            let active = i == selected;
            let f = on_select.clone();
            tab((id, i), label, active).on_click(move |_, w, cx| f(i, w, cx))
        }))
}

/// One tab of `tabs`.
pub fn tab(id: impl Into<ElementId>, label: SharedString, active: bool) -> Stateful<Div> {
    tabbable(ring_border(div().id(id)))
        .h(px(th::CTL_H))
        .px(px(th::S_12))
        .flex()
        .flex_col()
        .items_center()
        .justify_between()
        .rounded(px(th::R_CTL))
        .text_size(px(th::FS_14))
        .cursor_pointer()
        .text_color(if active { th::ink() } else { th::muted() })
        .when(active, |d| d.font_weight(FontWeight::BOLD))
        .hover(hover_tab)
        .active(press_tab)
        .child(div().pt(px(5.)).child(label))
        .child(
            div()
                .w(px(20.))
                .h(px(3.))
                .rounded(px(2.))
                .when(active, |d| d.bg(th::signal())),
        )
}

// ---------------------------------------------------------------- menus

pub struct MenuItem {
    pub label: SharedString,
    pub sub: Option<SharedString>,
    pub checked: bool,
    pub danger: bool,
}

impl MenuItem {
    pub fn new(label: SharedString) -> Self {
        MenuItem {
            label,
            sub: None,
            checked: false,
            danger: false,
        }
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn sub(mut self, s: impl Into<Option<SharedString>>) -> Self {
        self.sub = s.into();
        self
    }
}

thread_local! {
    /// The open menu (at most one), its highlighted item and whether the keyboard put it there.
    static MENU: RefCell<Option<(SharedString, usize, bool)>> = const { RefCell::new(None) };
    /// The menu that a mouse press just closed, and when: a press on its own button closes it here
    /// first, and the click that follows must not open it again.
    static CLOSED: RefCell<Option<(SharedString, Instant)>> = const { RefCell::new(None) };
    static SWALLOW: Cell<bool> = const { Cell::new(false) };
    /// Scroll position of the open menu, for one longer than `MENU_MAX_H`.
    static MENU_SCROLL: gpui::ScrollHandle = gpui::ScrollHandle::new();
}

const MENU_MAX_H: f32 = 320.;

/// Close the open menu (Tab moves on, a dialog opened, …).
pub fn close_menu() {
    MENU.with(|m| m.borrow_mut().take());
}

/// Show the menu `id` as open, on its first item.
pub fn open_menu(id: SharedString) {
    MENU.with(|m| *m.borrow_mut() = Some((id, 0, false)));
}

/// `trigger` with a menu under it. Mouse: click opens, click elsewhere closes. Keyboard, on the
/// trigger: Enter / Space open and pick, Up / Down move, Esc closes.
fn menu(
    id: SharedString,
    trigger: Stateful<Div>,
    items: Vec<MenuItem>,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let pick = Rc::new(pick);
    let open = MENU.with(|m| {
        m.borrow()
            .as_ref()
            .filter(|(o, ..)| *o == id)
            .map(|&(_, i, keyed)| (i, keyed))
    });
    let (n, first) = (
        items.len(),
        items.iter().position(|i| i.checked).unwrap_or(0),
    );
    let set = |id: &SharedString, i: usize, keyed: bool, w: &mut Window| {
        MENU.with(|m| *m.borrow_mut() = Some((id.clone(), i, keyed)));
        w.refresh();
    };
    let (id1, id2, id3, id4) = (id.clone(), id.clone(), id.clone(), id.clone());
    let pick1 = pick.clone();
    let trigger = trigger
        .on_mouse_down(MouseButton::Left, move |_, _, _| {
            // Same press as the one that closed it: both run in one dispatch.
            let same = CLOSED
                .with(|c| c.borrow_mut().take())
                .is_some_and(|(c, at)| c == id1 && at.elapsed() < Duration::from_millis(50));
            SWALLOW.with(|s| s.set(same));
        })
        .on_click(move |ev, w, cx| {
            let swallow = SWALLOW.with(|s| s.replace(false));
            match open {
                Some((i, _)) if ev.is_keyboard() => {
                    close_menu();
                    w.refresh();
                    pick1(i, w, cx);
                }
                None if ev.is_keyboard() || !swallow => set(&id2, first, ev.is_keyboard(), w),
                _ => {}
            }
        })
        .on_key_down(move |ev, w, cx| {
            let to = match (ev.keystroke.key.as_str(), open) {
                ("escape", Some(_)) => {
                    close_menu();
                    w.refresh();
                    return cx.stop_propagation();
                }
                ("down", Some((i, _))) => (i + 1) % n.max(1),
                ("up", Some((i, _))) => (i + n.max(1) - 1) % n.max(1),
                ("down" | "up", None) => first,
                _ => return,
            };
            cx.stop_propagation();
            set(&id3, to, true, w);
            MENU_SCROLL.with(|s| s.scroll_to_item(to));
        })
        // Tab leaves the menu behind.
        .on_action(|_: &FocusNext, w, cx| {
            close_menu();
            w.refresh();
            cx.propagate();
        })
        .on_action(|_: &FocusPrev, w, cx| {
            close_menu();
            w.refresh();
            cx.propagate();
        });
    let list = open.map(|(hot, keyed)| {
        let rows = menu_rows(&id, items, hot, keyed, move |i, w, cx| {
            close_menu();
            w.refresh();
            pick(i, w, cx);
        });
        let list = menu_box("menu")
            .track_scroll(&MENU_SCROLL.with(Clone::clone))
            .on_mouse_down_out(move |_, w, _| {
                close_menu();
                CLOSED.with(|c| *c.borrow_mut() = Some((id4.clone(), Instant::now())));
                w.refresh();
            })
            .children(rows);
        // Hangs from the trigger's end edge, where the controls line up, and grows toward the page.
        let corner = if is_rtl() {
            Anchor::TopLeft
        } else {
            Anchor::TopRight
        };
        let hang = div().absolute().top(px(th::CTL_H));
        let hang = if is_rtl() {
            hang.left(px(0.))
        } else {
            hang.right(px(0.))
        };
        hang.child(
            deferred(
                anchored()
                    .anchor(corner)
                    .snap_to_window_with_margin(px(8.))
                    .child(list),
            )
            .with_priority(1),
        )
    });
    div().relative().flex_none().child(trigger).children(list)
}

/// The floating box of an open menu.
pub fn menu_box(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .min_w(px(180.))
        .p(px(th::S_4))
        .rounded(px(th::R_POP))
        .bg(th::overlay())
        .border_1()
        .border_color(th::divider())
        .shadow(th::float())
        .flex()
        .flex_col()
        .gap(px(2.))
        .max_h(px(MENU_MAX_H))
        .overflow_y_scroll()
}

/// The items of an open menu, `hot` highlighted (and ringed when `keyed`); a destructive one stands apart under a rule.
pub fn menu_rows(
    id: &SharedString,
    items: Vec<MenuItem>,
    hot: usize,
    keyed: bool,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Vec<AnyElement> {
    let pick = Rc::new(pick);
    let any_checked = items.iter().any(|i| i.checked);
    let rows = items.into_iter().enumerate().flat_map(|(i, item)| {
        let pick = pick.clone();
        let apart = (item.danger && i > 0).then(|| {
            div()
                .h(px(1.))
                .my(px(th::S_4))
                .bg(th::line())
                .into_any_element()
        });
        let entry = ring_border(row().id((id.clone(), i)))
            .items_center()
            .gap(px(th::S_12))
            .px(px(th::S_12))
            .py(px(6.))
            .min_h(px(34.))
            .rounded(px(th::R_CTL))
            .cursor_pointer()
            .when(i == hot, hover_item)
            // The keyboard's ring stays when the pointer rests on the same item.
            .map(|d| {
                if i == hot && keyed {
                    ring(d)
                } else {
                    d.hover(hover_item).active(press_item)
                }
            })
            .on_click(move |_, w, cx| pick(i, w, cx))
            .when(any_checked, |d| {
                d.child(div().size(px(16.)).flex_none().when(item.checked, |d| {
                    d.child(icon(Icon::Check, 16., th::signal()))
                }))
            })
            .child(
                col()
                    .flex_1()
                    .child(
                        para(item.label)
                            .whitespace_nowrap()
                            .text_color(if item.danger { th::danger() } else { th::ink() }),
                    )
                    .children(item.sub.map(|s| small(s).whitespace_nowrap())),
            );
        apart.into_iter().chain([entry.into_any_element()])
    });
    rows.collect()
}

/// Pick one of a few values: shows the current one, opens a menu of all.
pub fn combo(
    id: impl Into<SharedString>,
    mut options: Vec<MenuItem>,
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let label = options
        .get(selected)
        .map(|o| o.label.clone())
        .unwrap_or_default();
    if let Some(o) = options.get_mut(selected) {
        o.checked = true;
    }
    let id: SharedString = id.into();
    // The value on the start side and the chevron on the end side, also in a stretched box.
    let trigger = button(id.clone(), label, Variant::Standard)
        .px(px(th::S_12))
        .justify_between()
        .when(is_rtl(), |d| d.flex_row_reverse())
        .child(icon(Icon::Down, 14., th::muted()));
    menu(id, trigger, options, move |i, w, cx| {
        if i != selected {
            on_select(i, w, cx)
        }
    })
}

/// `combo` for plain labels.
pub fn choices(labels: impl IntoIterator<Item = SharedString>) -> Vec<MenuItem> {
    labels.into_iter().map(MenuItem::new).collect()
}

/// The "…" button of a table row: every action that is not the row's main one.
pub fn more(
    id: SharedString,
    items: Vec<MenuItem>,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    more_in_row(id, true, items, on_pick)
}

/// `more` inside a row of `RowNav`: a tab stop only while the row is the current one.
pub fn more_in_row(
    id: SharedString,
    stop: bool,
    items: Vec<MenuItem>,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let trigger = icon_button(id.clone(), Icon::More, 18., th::ink()).tab_stop(stop);
    menu(id, trigger, items, on_pick)
}

// ---------------------------------------------------------------- status pieces

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Ok,
    Warn,
    Bad,
    Accent,
}

pub fn tone_color(tone: Tone) -> Hsla {
    match tone {
        Tone::Neutral => th::muted(),
        Tone::Ok => th::ok(),
        Tone::Warn => th::warn(),
        Tone::Bad => th::danger(),
        Tone::Accent => th::signal(),
    }
}

/// The quiet fill behind a state.
pub fn tone_fill(tone: Tone) -> Hsla {
    match tone {
        Tone::Neutral => th::wash(),
        Tone::Ok => th::ok_fill(),
        Tone::Warn => th::warn_fill(),
        Tone::Bad => th::danger_fill(),
        Tone::Accent => th::signal_fill(),
    }
}

fn tone_icon(tone: Tone) -> Icon {
    match tone {
        Tone::Ok => Icon::Success,
        Tone::Warn => Icon::Warning,
        Tone::Bad => Icon::Error,
        Tone::Neutral | Tone::Accent => Icon::Info,
    }
}

/// The answer at the top of a page: a big round mark, a sentence, a line under it.
pub fn hero(i: Icon, tone: Tone, title: SharedString, sub: SharedString) -> Div {
    let c = tone_color(tone);
    row()
        .items_center()
        .gap(px(th::S_20))
        .child(
            div()
                .size(px(68.))
                .flex_none()
                .rounded_full()
                .bg(tone_fill(tone))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(i, 34., c)),
        )
        .child(
            col()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(fill(
                    div()
                        .text_size(px(th::FS_20))
                        .line_height(px(28.))
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                ))
                .child(fill(para(sub)).truncate()),
        )
}

/// A state as a dot and a word. What waits (open) is a ring, the rest are filled; late is also
/// bold, so no state is told by color alone.
pub fn status(text: SharedString, tone: Tone) -> Div {
    let dot = div().size(px(th::S_8)).flex_none().rounded_full();
    let dot = match tone {
        Tone::Accent => dot.border_2().border_color(th::signal()),
        Tone::Neutral => dot.bg(th::subtle()),
        _ => dot.bg(tone_color(tone)),
    };
    let word = div().text_size(px(th::FS_14)).child(text);
    let word = match tone {
        Tone::Bad => word.text_color(th::danger()).font_weight(FontWeight::BOLD),
        Tone::Neutral => word.text_color(th::muted()),
        _ => word.text_color(th::ink()),
    };
    row()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .child(dot)
        .child(word)
}

/// Inline message strip. Append its button with `.child(...)`.
pub fn banner(tone: Tone, title: SharedString, body: Option<SharedString>) -> Div {
    let c = tone_color(tone);
    row()
        .items_center()
        .gap(px(th::S_12))
        .px(px(th::S_16))
        .py(px(th::S_12))
        .rounded(px(th::R_CTL))
        .bg(tone_fill(tone))
        .border_1()
        .border_color(th::line())
        .child(icon(tone_icon(tone), 20., c))
        // min_w(0) + full-width lines let long text wrap instead of pushing trailing actions off-screen.
        .child(
            col()
                .flex_1()
                .min_w(px(0.))
                .child(fill(strong(title)))
                .children(body.map(|b| fill(small(b).text_color(th::ink())))),
        )
}

/// Nothing here yet: one sentence saying why and, when the user can act, the button that does it.
pub fn empty_state(i: Icon, why: SharedString, action: Option<Stateful<Div>>) -> Div {
    card()
        .py(px(th::S_24))
        .items_center()
        .gap(px(th::S_12))
        .child(icon(i, 28., th::subtle()))
        .child(strong(why))
        .children(action)
}

/// A filter that matched nothing. The book is not empty, so it looks unlike `empty_state`: one
/// line on the start side, no mark, no alarm colour, and the way to drop the filter at its end.
pub fn no_results(why: SharedString, clear: Stateful<Div>) -> Div {
    card().child(
        row()
            .items_center()
            .justify_between()
            .gap(px(th::S_16))
            .child(para(why).flex_1().min_w(px(0.)))
            .child(clear),
    )
}

/// The `no_results` button.
pub fn clear_filter(id: impl Into<ElementId>) -> Stateful<Div> {
    button(id, t("ניקוי הסינון"), Variant::Standard)
}

/// The empty book's button on screens that are filled by issuing documents.
pub fn first_document(id: impl Into<ElementId>) -> Stateful<Div> {
    button(id, t("הפקת המסמך הראשון"), Variant::Primary)
        .on_click(|_, window, cx| window.dispatch_action(Box::new(NewDocument), cx))
}

/// A page of the workspace with no business behind it; the button leads to the list of businesses.
pub fn no_business(i: Icon, why: &str) -> Div {
    let go = button("to-launcher", t("לרשימת העוסקים"), Variant::Primary)
        .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowLauncher), cx));
    empty_state(i, t(why), Some(go))
}

/// One quiet line in a card ("Loading…").
pub fn empty(text: SharedString) -> Div {
    div()
        .py(px(th::S_20))
        .flex()
        .justify_center()
        .child(para(text))
}

// ---------------------------------------------------------------- rows
//
// The rows of a list are one tab stop: arrows, Home and End move between them, Enter opens the one
// in focus. The controls inside a row are tab stops in the current row only.

/// The focus of one list, kept by its view across renders.
#[derive(Default)]
pub struct RowNav(Rc<RefCell<NavState>>);

#[derive(Default)]
struct NavState {
    /// By record id, so the focus stays on its record when the list is filtered.
    handles: HashMap<i64, FocusHandle>,
    current: Option<i64>,
}

/// One row's place in its list.
pub struct NavRow {
    id: i64,
    at: usize,
    /// The ids and handles of the list, in the order shown.
    list: Rc<[(i64, FocusHandle)]>,
    state: Rc<RefCell<NavState>>,
    current: bool,
}

impl RowNav {
    /// The rows of this frame, one for each of `ids`, in the order shown.
    pub fn rows(&self, ids: &[i64], cx: &mut App) -> Vec<NavRow> {
        let mut state = self.0.borrow_mut();
        state.handles.retain(|id, _| ids.contains(id));
        let current = state.current.filter(|id| ids.contains(id));
        let current = current.or_else(|| ids.first().copied());
        let list: Rc<[(i64, FocusHandle)]> = ids
            .iter()
            .map(|&id| {
                let handle = state.handles.entry(id).or_insert_with(|| cx.focus_handle());
                let stop = Some(id) == current;
                (id, handle.clone().tab_index(0).tab_stop(stop))
            })
            .collect();
        ids.iter()
            .enumerate()
            .map(|(at, &id)| NavRow {
                id,
                at,
                list: list.clone(),
                state: self.0.clone(),
                current: Some(id) == current,
            })
            .collect()
    }
}

impl RowNav {
    /// Puts the focus on the row of `id`, which need not be drawn yet.
    pub fn focus(&self, id: i64, window: &mut Window, cx: &mut App) {
        let handle = {
            let mut state = self.0.borrow_mut();
            state.current = Some(id);
            let handle = state.handles.entry(id).or_insert_with(|| cx.focus_handle());
            handle.clone().tab_index(0).tab_stop(true)
        };
        window.focus(&handle, cx);
        window.on_next_frame(reveal_focus);
    }
}

#[cfg(test)]
impl RowNav {
    /// The row in focus.
    pub fn focused(&self, window: &Window) -> Option<i64> {
        let state = self.0.borrow();
        let mut handles = state.handles.iter();
        handles
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(&id, _)| id)
    }
}

impl NavRow {
    pub fn id(&self) -> i64 {
        self.id
    }

    /// Whether Tab stops here; the controls inside follow it.
    pub fn is_current(&self) -> bool {
        self.current
    }

    /// Make `el` this row's focusable part. What Enter does is the caller's `on_click`.
    pub fn attach(self, el: Stateful<Div>) -> Stateful<Div> {
        let NavRow {
            id,
            at,
            list,
            state,
            ..
        } = self;
        let handle = list[at].1.clone();
        let pressed = state.clone();
        revealable(el.track_focus(&handle).focus_visible(ring))
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                pressed.borrow_mut().current = Some(id);
            })
            .on_key_down(move |event, window, cx| {
                // A control inside the row keeps its own keys.
                if !handle.is_focused(window) || event.keystroke.modifiers.modified() {
                    return;
                }
                let last = list.len() - 1;
                let to = match event.keystroke.key.as_str() {
                    "up" => at.saturating_sub(1),
                    "down" => (at + 1).min(last),
                    "home" => 0,
                    "end" => last,
                    _ => return,
                };
                cx.stop_propagation();
                let (id, next) = &list[to];
                state.borrow_mut().current = Some(*id);
                window.focus(next, cx);
                reveal_focus(window, cx);
            })
    }
}

// ---------------------------------------------------------------- table

/// An amount as every screen shows it: shekels, two decimals.
pub fn money(agorot: i64) -> Div {
    div().child(ltr(ils(agorot)))
}

/// A date as every screen shows it: dd/mm/yyyy.
pub fn date(date: NaiveDate) -> Div {
    div().child(ltr(day(date)))
}

/// A figure or a date in a fixed-width column of a line editor, or its heading: flush right.
pub fn figure(content: impl IntoElement) -> Div {
    div().w_full().flex().justify_end().child(content)
}

/// Table in its own card. `widths[i]` = flex weight of column i. Columns mirror in RTL; an empty
/// last header is the actions column and hugs the end side. The columns named in `figures`
/// (amounts, dates, counts) are flush right under their headings in both directions and are never
/// cut; text in the others ends in "…". The row under the pointer is marked.
pub fn table(
    headers: Vec<SharedString>,
    widths: &[f32],
    figures: &[usize],
    rows: Vec<Vec<AnyElement>>,
) -> Div {
    table_in(headers, widths, figures, rows, &[])
}

/// `table` whose rows are one navigation unit (`RowNav`); Enter on a row calls `open` with its id.
/// A click beside a row's controls opens nothing, as before.
pub fn table_nav(
    headers: Vec<SharedString>,
    widths: &[f32],
    figures: &[usize],
    rows: Vec<(NavRow, Vec<AnyElement>)>,
    open: impl Fn(i64, &mut Window, &mut App) + 'static,
) -> Div {
    let (nav, rows): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
    let open: RowOpen = Rc::new(open);
    let nav = nav
        .into_iter()
        .map(|row| Some((row, open.clone())))
        .collect();
    table_of(headers, widths, figures, rows, &[], nav)
}

/// `table_nav` between a first and a last row that are only read: balances, totals.
pub fn table_framed(
    headers: Vec<SharedString>,
    widths: &[f32],
    figures: &[usize],
    before: Vec<AnyElement>,
    rows: Vec<(NavRow, Vec<AnyElement>)>,
    after: Vec<AnyElement>,
    open: impl Fn(i64, &mut Window, &mut App) + 'static,
) -> Div {
    let open: RowOpen = Rc::new(open);
    let (mut nav, mut all) = (vec![None], vec![before]);
    for (row, cells) in rows {
        nav.push(Some((row, open.clone())));
        all.push(cells);
    }
    all.push(after);
    table_of(headers, widths, figures, all, &[], nav)
}

type RowOpen = Rc<dyn Fn(i64, &mut Window, &mut App)>;

/// How the gallery holds a row of `table_in`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Hover,
    Pressed,
    Selected,
}

/// `table` with the rows named in `forced` (by index) held in a state.
pub fn table_in(
    headers: Vec<SharedString>,
    widths: &[f32],
    figures: &[usize],
    rows: Vec<Vec<AnyElement>>,
    forced: &[(usize, RowState)],
) -> Div {
    table_of(headers, widths, figures, rows, forced, Vec::new())
}

fn table_of(
    headers: Vec<SharedString>,
    widths: &[f32],
    figures: &[usize],
    rows: Vec<Vec<AnyElement>>,
    forced: &[(usize, RowState)],
    nav: Vec<Option<(NavRow, RowOpen)>>,
) -> Div {
    let actions = headers
        .last()
        .is_some_and(|h| h.is_empty())
        .then(|| headers.len() - 1);
    let weights: Vec<f32> = widths.to_vec();
    let figures: Vec<usize> = figures.to_vec();
    let right = figures.clone();
    let cell = move |i: usize| {
        let d = div()
            .min_w(px(0.))
            .flex()
            .items_center()
            .flex_grow(weights.get(i).copied().unwrap_or(1.))
            .flex_shrink(1.)
            .flex_basis(px(0.));
        if right.contains(&i) || is_rtl() != (Some(i) == actions) {
            d.justify_end()
        } else {
            d
        }
    };
    let line = || row().px(px(th::S_16)).gap(px(th::S_12));
    let header = line()
        .h(px(th::TABLE_HEAD_H))
        .items_center()
        .rounded_t(px(th::R_POP))
        .bg(th::surface())
        .border_b_1()
        .border_color(th::line())
        // The rows that pass under it take no clicks.
        .occlude()
        .children(
            headers
                .into_iter()
                .enumerate()
                .map(|(i, h)| cell(i).child(small(h))),
        );
    let last = rows.len().saturating_sub(1);
    let mut nav = nav.into_iter();
    let body = rows.into_iter().enumerate().map(|(n, cells)| {
        let row = line()
            .min_h(px(th::ROW_H))
            .py(px(6.))
            .items_center()
            .when(n > 0, |d| d.border_t_1().border_color(th::line()))
            // The marker follows the card's corners.
            .when(n == last, |d| d.rounded_b(px(th::R_POP)))
            .hover(hover_row)
            .map(|d| match forced.iter().find(|(row, _)| *row == n) {
                Some((_, RowState::Hover)) => hover_row(d),
                Some((_, RowState::Pressed)) => press_row(d),
                Some((_, RowState::Selected)) => selected_row(d),
                None => d,
            })
            .children(cells.into_iter().enumerate().map(|(i, c)| {
                // A long name ends in "…" inside its column; figures and actions are never cut.
                if Some(i) == actions {
                    cell(i).child(c)
                } else if figures.contains(&i) {
                    cell(i).child(div().flex_none().whitespace_nowrap().child(c))
                } else {
                    cell(i).child(div().min_w(px(0.)).truncate().child(c))
                }
            }));
        match nav.next().flatten() {
            Some((place, open)) => {
                let id = place.id();
                let row = place.attach(row.id(("row", id as u64)));
                row.on_click(move |event, window, cx| {
                    if matches!(event, ClickEvent::Keyboard(_)) {
                        open(id, window, cx);
                    }
                })
                .into_any_element()
            }
            None => row.into_any_element(),
        }
    });
    // The heading is painted after the rows, over a gap of its height, so it can stay on top.
    let pinned = Pinned {
        child: div().size_full().child(header).into_any_element(),
    };
    card()
        .relative()
        .p(px(0.))
        .gap(px(0.))
        .text_size(px(th::FS_14))
        .child(div().h(px(th::TABLE_HEAD_H)))
        .children(body)
        .child(div().absolute().inset_0().child(pinned))
}

/// A table's heading: it follows the top of the scrolled view for as long as its table is in it.
/// The child is as large as the table, with the heading at its top.
struct Pinned {
    child: AnyElement,
}

impl Element for Pinned {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let above = window.content_mask().bounds.top() - bounds.top();
        // It leaves together with the last row.
        let room = bounds.size.height - px(th::TABLE_HEAD_H + th::ROW_H);
        let down = above.min(room).max(px(0.));
        window.with_element_offset(point(px(0.), down), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

// ---------------------------------------------------------------- toasts and dialog

#[derive(Clone)]
pub struct Toast {
    /// Unique per toast: it keys the animation.
    pub id: usize,
    pub tone: Tone,
    pub text: SharedString,
}

/// Toasts in the bottom corner of the page side. The owner drops each after `TOAST_LIFETIME`.
pub fn toasts(list: &[Toast]) -> Option<Div> {
    if list.is_empty() {
        return None;
    }
    let stack = div()
        .absolute()
        .bottom(px(th::S_20))
        .flex()
        .flex_col()
        .gap(px(th::S_8));
    // Bottom corner on the content side (left in RTL, right in LTR).
    let stack = if is_rtl() {
        stack.left(px(th::S_24))
    } else {
        stack.right(px(th::S_24))
    };
    Some(stack.children(list.iter().map(|toast| {
        let life = TOAST_LIFETIME.as_secs_f32() * 1000.;
        toast_box(toast).with_animation(
            ("toast", toast.id),
            Animation::new(TOAST_LIFETIME),
            move |el, d| toast_at(el, d * life),
        )
    })))
}

/// One toast, at rest.
pub fn toast_box(toast: &Toast) -> Div {
    row()
        .max_w(px(420.))
        .gap(px(th::S_12))
        .items_center()
        .px(px(th::S_16))
        .py(px(th::S_12))
        .rounded(px(th::R_POP))
        .bg(th::overlay())
        .border_1()
        .border_color(th::divider())
        .shadow(th::float())
        .child(icon(tone_icon(toast.tone), 20., tone_color(toast.tone)))
        .child(para(toast.text.clone()).min_w(px(0.)).text_color(th::ink()))
}

/// A toast `ms` into its life: 180 ms in (fade + rise), hold, 260 ms out.
pub fn toast_at<E: Styled>(el: E, ms: f32) -> E {
    let life = TOAST_LIFETIME.as_secs_f32() * 1000.;
    let fade_in = (ms / 180.).min(1.);
    let a = fade_in.min(((life - ms) / 260.).max(0.));
    let rise = 1. - ease_out_quint()(fade_in);
    el.opacity(a).relative().top(px(10. * rise))
}

pub type DialogAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a confirmation dialog asks and does.
pub struct Dialog {
    /// The question.
    pub title: SharedString,
    pub body: SharedString,
    /// Repeats the verb of the question.
    pub ok_label: SharedString,
    pub danger: bool,
    pub on_ok: DialogAction,
    /// Removes the dialog from its owner; runs after both buttons.
    pub on_close: DialogAction,
}

/// The confirm dialog: a title that says what will happen, one sentence about what follows, the
/// action (in the danger tone when it destroys) and a quiet Cancel. `ok`/`cancel` are its buttons' focus handles: the owner focuses `cancel` (the safe
/// choice) when it opens; Tab cycles between the two only; Enter presses the focused one (GPUI's
/// keyboard click, so no binding of our own may take the key), Esc cancels.
pub fn dialog(d: &Dialog, ok: &FocusHandle, cancel: &FocusHandle) -> Div {
    let (on_ok, on_close) = (d.on_ok.clone(), d.on_close.clone());
    let confirm = Rc::new(move |window: &mut Window, cx: &mut App| {
        on_ok(window, cx);
        on_close(window, cx);
    });
    let (close, close2) = (d.on_close.clone(), d.on_close.clone());
    let (ok2, cancel2) = (ok.clone(), cancel.clone());
    let swap = move |window: &mut Window, cx: &mut App| {
        let to = if ok2.is_focused(window) {
            &cancel2
        } else {
            &ok2
        };
        window.focus(to, cx);
    };
    let swap = Rc::new(swap);
    let swap2 = swap.clone();
    let ok_variant = if d.danger {
        Variant::Danger
    } else {
        Variant::Primary
    };
    div()
        .absolute()
        .inset_0()
        .occlude() // modal: the page under the veil takes no clicks
        .bg(gpui::transparent_black())
        .flex()
        .items_center()
        .justify_center()
        // The veil fades in under the card; the card fades and settles.
        .child(enter_veil("dlg-veil"))
        .child(enter_dialog(
            "dlg-card",
            dialog_frame(
                d.title.clone(),
                d.body.clone(),
                button("dlg-ok", d.ok_label.clone(), ok_variant)
                    .track_focus(ok)
                    .on_click(move |_, window, cx| confirm(window, cx)),
                button("dlg-cancel", t("ביטול"), Variant::Quiet)
                    .track_focus(cancel)
                    .on_click(move |_, window, cx| close2(window, cx)),
            )
            .id("dialog")
            .key_context("Dialog")
            .on_action(move |_: &DialogCancel, window, cx| close(window, cx))
            .on_action(move |_: &FocusNext, window, cx| swap(window, cx))
            .on_action(move |_: &FocusPrev, window, cx| swap2(window, cx))
            .on_click(|_, _, cx| cx.stop_propagation()),
            CONFIRM_W,
        ))
}

/// The card of the confirm dialog: the question, what follows from it, and the two buttons.
pub fn dialog_frame(
    title: SharedString,
    body: SharedString,
    ok: Stateful<Div>,
    cancel: Stateful<Div>,
) -> Div {
    div()
        .w(px(CONFIRM_W))
        .rounded(px(th::R_POP))
        .bg(th::overlay())
        .border_1()
        .border_color(th::divider())
        .shadow(th::float())
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .w(px(CONFIRM_W - 2.))
                .p(px(th::S_24))
                .flex()
                .flex_col()
                .gap(px(th::S_12))
                .child(fill(
                    div()
                        .text_size(px(th::FS_20))
                        .line_height(px(28.))
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                ))
                .child(para(body).text_color(th::ink())),
        )
        // Buttons on their own strip, two equal halves, as in Windows' dialogs.
        .child(
            row()
                .w(px(CONFIRM_W - 2.))
                .gap(px(th::S_8))
                .p(px(th::S_24))
                // The dialog's own rounding does not clip its children.
                .rounded_b(px(th::R_POP))
                .bg(th::ground())
                .border_t_1()
                .border_color(th::line())
                .child(ok.flex_1())
                .child(cancel.flex_1()),
        )
}

/// A dialog with a form: title row with its buttons, then the rows, scrolling when they are many.
/// It covers the whole window; Tab stays inside and Esc runs `on_escape`.
pub fn form_dialog(
    id: &'static str,
    focus: &FocusHandle,
    title: SharedString,
    buttons: [Stateful<Div>; 2],
    failed: Option<SharedString>,
    rows: Vec<Div>,
    on_escape: impl Fn(&mut App) + 'static,
) -> Div {
    // Step on until the focus is back in the dialog.
    let inside = focus.clone();
    let step = move |forward: bool, window: &mut Window, cx: &mut App| {
        for _ in 0..64 {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            if inside.contains_focused(window, cx) {
                break;
            }
        }
        reveal_focus(window, cx);
    };
    let step_back = step.clone();
    let card = form_card(title, buttons, failed, rows)
        .id(id)
        .key_context("FormDialog")
        .track_focus(focus)
        .on_action(move |_: &FocusNext, window, cx| step(true, window, cx))
        .on_action(move |_: &FocusPrev, window, cx| step_back(false, window, cx))
        .on_key_down(move |event, _, cx| {
            if event.keystroke.key == "escape" {
                on_escape(cx);
            }
        });
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(enter_veil((id, 1usize)))
        .child(enter_dialog((id, 0usize), card, FORM_W))
}

/// The card of `form_dialog`.
pub fn form_card(
    title: SharedString,
    buttons: [Stateful<Div>; 2],
    failed: Option<SharedString>,
    rows: Vec<Div>,
) -> Div {
    let rows = rows.into_iter().enumerate().map(|(i, r)| {
        // Tight enough that a field of full height still makes a row of `DIALOG_ROW_H`.
        r.min_h(px(th::DIALOG_ROW_H))
            .py(px(3.))
            .when(i > 0, |d| d.border_t_1().border_color(th::line()))
    });
    // Inside the card's border.
    let inner = px(FORM_W - 2.);
    let title = row()
        .w(inner)
        .items_center()
        .gap(px(th::S_8))
        .px(px(th::S_16))
        .py(px(th::S_12))
        .border_b_1()
        .border_color(th::line())
        .child(
            fill(div().flex_1())
                .text_size(px(th::FS_20))
                .line_height(px(28.))
                .font_weight(FontWeight::BOLD)
                .child(title),
        )
        .children(buttons);
    div()
        .w(px(FORM_W))
        .max_h(gpui::relative(0.96))
        .flex()
        .flex_col()
        .items_center()
        .overflow_hidden()
        .rounded(px(th::R_POP))
        .bg(th::overlay())
        .border_1()
        .border_color(th::divider())
        .shadow(th::float())
        .child(title)
        .children(failed.map(|e| {
            div()
                .w(inner)
                .p(px(th::S_12))
                .child(banner(Tone::Bad, e, None))
        }))
        .child(
            div()
                .id("form-rows")
                .w(inner)
                .min_h(px(0.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(rows),
        )
}

/// The key driver of the UI tests.
///
/// GPUI 0.3.0 has `VisualTestContext::simulate_keystrokes`, but it sends the key-down alone, while
/// the keyboard click of a focused control fires on the key-up: through it Enter and Space press
/// nothing. `press` sends both halves.
#[cfg(test)]
pub mod keys {
    use gpui::{Bounds, KeyDownEvent, KeyUpEvent, Keystroke, Pixels, VisualTestContext};

    thread_local! {
        pub(super) static PROBING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Where the focused control is now, if it is one that can be scrolled to. Scrolls nothing.
    pub fn focused_bounds(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
        PROBING.set(true);
        cx.update(super::reveal_focus);
        cx.run_until_parked();
        PROBING.set(false);
        super::REVEAL.get()
    }

    /// Whole presses of the space-separated `keys` ("tab shift-tab enter space escape down"), each
    /// one sent to whatever has the focus after the one before it.
    pub fn press(cx: &mut VisualTestContext, keys: &'static str) {
        for key in keys.split_whitespace() {
            let keystroke = Keystroke::parse(key).unwrap();
            cx.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            cx.simulate_event(KeyUpEvent { keystroke });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::keys::press;
    use super::*;
    use gpui::{Context, Render, TestAppContext, VisualTestContext};

    type Log = Rc<RefCell<Vec<String>>>;

    /// Two buttons and a combo under a root that walks the tab stops as `Shell` does, or the
    /// confirm dialog alone while `asking`.
    struct Host {
        root: FocusHandle,
        ok: FocusHandle,
        cancel: FocusHandle,
        asking: bool,
        picked: usize,
        log: Log,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = cx.entity();
            let note = |name: &'static str| {
                let log = self.log.clone();
                move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| {
                    log.borrow_mut().push(name.into())
                }
            };
            let root = div()
                .size_full()
                .track_focus(&self.root)
                .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &FocusPrev, window, cx| window.focus_prev(cx));
            if self.asking {
                let log = self.log.clone();
                let answer = move |name: &'static str| -> DialogAction {
                    let log = log.clone();
                    Rc::new(move |_, _| log.borrow_mut().push(name.into()))
                };
                let close = view.clone();
                let log = self.log.clone();
                let question = Dialog {
                    title: t("למחוק?"),
                    body: t("אי אפשר לבטל."),
                    ok_label: t("מחיקה"),
                    danger: true,
                    on_ok: answer("ok"),
                    on_close: Rc::new(move |_, cx| {
                        log.borrow_mut().push("closed".into());
                        close.update(cx, |host, cx| {
                            host.asking = false;
                            cx.notify();
                        });
                    }),
                };
                return root.child(dialog(&question, &self.ok, &self.cancel));
            }
            let options = choices([t("א"), t("ב"), t("ג")]);
            root.child(button("first", t("ראשון"), Variant::Standard).on_click(note("first")))
                .child(button("second", t("שני"), Variant::Standard).on_click(note("second")))
                .child(combo("pick", options, self.picked, move |i, _, cx| {
                    view.update(cx, |host, cx| {
                        host.picked = i;
                        host.log.borrow_mut().push(format!("picked {i}"));
                        cx.notify();
                    })
                }))
        }
    }

    fn open(cx: &mut TestAppContext) -> (gpui::Entity<Host>, Log, &mut VisualTestContext) {
        cx.update(bind_keys);
        let log = Log::default();
        let seen = log.clone();
        let (host, cx) = cx.add_window_view(|window, cx| {
            let root = cx.focus_handle();
            window.focus(&root, cx);
            Host {
                root,
                ok: cx.focus_handle(),
                cancel: cx.focus_handle(),
                asking: false,
                picked: 0,
                log: seen,
            }
        });
        cx.run_until_parked();
        (host, log, cx)
    }

    fn take(log: &Log) -> Vec<String> {
        std::mem::take(&mut *log.borrow_mut())
    }

    #[test]
    fn no_key_is_bound_twice() {
        let mut seen = std::collections::HashSet::new();
        for binding in bindings() {
            let keys: Vec<_> = binding
                .keystrokes()
                .iter()
                .map(|k| k.inner().unparse(gpui::OperatingSystem::Linux))
                .collect();
            assert!(seen.insert(keys.join(" ")), "bound twice: {keys:?}");
        }
        // The keys the screens handle themselves are not global ones too.
        for key in ["f11", "f12", "="] {
            assert!(!seen.contains(key), "a screen's key is global: {key}");
        }
    }

    #[test]
    fn keys_are_printed_as_on_the_keyboard() {
        assert_eq!(key_name("ctrl-f1"), "Ctrl+F1");
        assert_eq!(key_name("?"), "?");
    }

    #[gpui::test]
    fn tab_walks_the_controls_and_enter_or_space_presses_one(cx: &mut TestAppContext) {
        let (_, log, cx) = open(cx);
        press(cx, "tab enter");
        assert_eq!(take(&log), ["first"]);
        press(cx, "tab space");
        assert_eq!(take(&log), ["second"]);
        press(cx, "shift-tab enter");
        assert_eq!(take(&log), ["first"]);
    }

    #[gpui::test]
    fn arrows_pick_from_a_menu_and_escape_leaves_it(cx: &mut TestAppContext) {
        let (host, log, cx) = open(cx);
        press(cx, "tab tab tab enter down down enter");
        assert_eq!(take(&log), ["picked 2"]);
        press(cx, "enter up escape");
        assert_eq!(take(&log), Vec::<String>::new());
        assert_eq!(host.read_with(cx, |host, _| host.picked), 2);
        // Closed, with the focus still on the combo: Enter opens it again and picks nothing.
        press(cx, "enter up enter");
        assert_eq!(take(&log), ["picked 1"]);
    }

    #[gpui::test]
    fn tab_closes_an_open_menu(cx: &mut TestAppContext) {
        let (_, log, cx) = open(cx);
        // Back on the combo, Enter opens the menu again; were it still open, it would pick.
        press(cx, "tab tab tab enter down tab shift-tab enter");
        assert_eq!(take(&log), Vec::<String>::new());
    }

    #[gpui::test]
    fn the_dialog_keeps_tab_inside_and_escape_cancels_it(cx: &mut TestAppContext) {
        let (host, log, cx) = open(cx);
        let ask = |cx: &mut VisualTestContext| {
            host.update_in(cx, |host, window, cx| {
                host.asking = true;
                window.focus(&host.cancel, cx);
                cx.notify();
            });
            cx.run_until_parked();
        };
        ask(cx);
        press(cx, "tab enter");
        assert_eq!(take(&log), ["ok", "closed"]);
        ask(cx);
        press(cx, "shift-tab tab enter");
        assert_eq!(take(&log), ["closed"]);
        ask(cx);
        press(cx, "tab escape");
        assert_eq!(take(&log), ["closed"]);
    }
}
