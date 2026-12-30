//! Design tokens of the approved Windows 11 mockup: a quiet mica page, near-white cards with a soft
//! lift, one blue accent. Values only live here; the dark set mirrors the light one token by token.
//! Color rule: the accent means "you can act here", green/amber/red mean a state, nothing else is
//! colored.

use gpui::{BoxShadow, FontFeatures, Hsla, Rgba, point, px};
use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct Palette {
    /// Window frame: the title strip.
    frame: u32,
    /// The page, and text fields.
    ground: u32,
    /// Cards on the page.
    surface: u32,
    surface_hover: u32,
    /// Menus, dialogs, toasts.
    overlay: u32,
    ink: u32,
    /// Secondary text: descriptions, units.
    muted: u32,
    /// Placeholders, table headers, "off" marks.
    subtle: u32,
    line: u32,
    /// Control outlines.
    line_strong: u32,
    /// The rule between the business name and the categories.
    divider: u32,
    /// The row of a drop-down under the pointer.
    menu_hover: u32,
    signal: u32,
    signal_hover: u32,
    on_signal: u32,
    danger: u32,
    on_danger: u32,
    ok: u32,
    warn: u32,
    /// Quiet fills behind a state.
    ok_fill: u32,
    signal_fill: u32,
    warn_fill: u32,
    danger_fill: u32,
}

const LIGHT: Palette = Palette {
    frame: 0xe9eef5,
    ground: 0xeef1f5,
    surface: 0xfdfdfe,
    surface_hover: 0xf0f5fc,
    overlay: 0xfdfdfe,
    ink: 0x1b1f26,
    muted: 0x5b6472,
    subtle: 0x5c6573,
    line: 0xe3e7ec,
    line_strong: 0xcdd4de,
    divider: 0xcfd5dd,
    menu_hover: 0xe8f0fb,
    signal: 0x0f62c4,
    signal_hover: 0x0b4f9f,
    on_signal: 0xffffff,
    danger: 0xb3261e,
    on_danger: 0xffffff,
    ok: 0x1a7041,
    warn: 0x8a5200,
    ok_fill: 0xe1f9eb,
    signal_fill: 0xdfecfa,
    warn_fill: 0xfbefdf,
    danger_fill: 0xfae2e0,
};

const DARK: Palette = Palette {
    frame: 0x1b1e23,
    ground: 0x20242a,
    surface: 0x2a2f36,
    surface_hover: 0x333b46,
    overlay: 0x2e343c,
    ink: 0xf3f5f7,
    muted: 0xb4bcc6,
    subtle: 0xa3acb7,
    line: 0x3a414b,
    line_strong: 0x505a66,
    divider: 0x454d58,
    menu_hover: 0x2f3f55,
    signal: 0x6cb8ff,
    signal_hover: 0x8ac7ff,
    on_signal: 0x06233d,
    danger: 0xff9a92,
    on_danger: 0x3d0a06,
    ok: 0x6fd598,
    warn: 0xf2c661,
    ok_fill: 0x2a3f3c,
    signal_fill: 0x2a3b4d,
    warn_fill: 0x403c33,
    danger_fill: 0x42363a,
};

static DARK_MODE: AtomicBool = AtomicBool::new(false);
static RTL: AtomicBool = AtomicBool::new(true);

/// `AUDEN_THEME=light|dark` and `AUDEN_DIR=rtl|ltr`; light and RTL unless told otherwise.
pub fn load_env() {
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    DARK_MODE.store(is("AUDEN_THEME", "dark"), Ordering::Relaxed);
    RTL.store(!is("AUDEN_DIR", "ltr"), Ordering::Relaxed);
}
pub fn is_dark() -> bool {
    DARK_MODE.load(Ordering::Relaxed)
}
pub fn is_rtl() -> bool {
    RTL.load(Ordering::Relaxed)
}
fn p() -> &'static Palette {
    if is_dark() { &DARK } else { &LIGHT }
}

fn color(v: u32) -> Hsla {
    Rgba::into(gpui::rgb(v))
}
fn alpha(v: u32, a: f32) -> Hsla {
    let mut c = color(v);
    c.a = a;
    c
}

macro_rules! colors {
    ($($name:ident),+) => {
        $(pub fn $name() -> Hsla {
            color(p().$name)
        })+
    };
}
colors!(
    frame,
    ground,
    surface,
    surface_hover,
    overlay,
    ink,
    muted,
    subtle,
    line,
    line_strong,
    divider,
    menu_hover
);
colors!(signal, signal_hover, on_signal, danger, on_danger, ok, warn);
colors!(ok_fill, signal_fill, warn_fill, danger_fill);

/// Hover fill.
pub fn wash() -> Hsla {
    alpha(p().ink, 0.05)
}
/// Selected / pressed fill.
pub fn wash_strong() -> Hsla {
    alpha(p().ink, 0.09)
}
/// A fill one step toward the ink (lighter on dark, darker on light): hover/press of filled buttons.
pub fn step(c: Hsla, amount: f32) -> Hsla {
    let mut c = c;
    c.l = if is_dark() {
        (c.l + amount).min(1.)
    } else {
        (c.l - amount).max(0.)
    };
    c
}

fn drop_shadow(color: Hsla, y: f32, blur: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// The cool shade shadows are cast in; deeper on dark, where a faint one disappears.
fn shade(light: f32, dark: f32) -> Hsla {
    if is_dark() {
        alpha(0x000000, dark)
    } else {
        alpha(0x14233c, light)
    }
}

/// The gentle lift of cards, the open category and secondary buttons.
pub fn lift() -> Vec<BoxShadow> {
    vec![
        drop_shadow(shade(0.07, 0.30), 1., 2.),
        drop_shadow(shade(0.06, 0.25), 4., 14.),
    ]
}
/// The deeper lift of a box under the pointer.
pub fn raise() -> Vec<BoxShadow> {
    vec![
        drop_shadow(shade(0.12, 0.40), 2., 4.),
        drop_shadow(shade(0.12, 0.40), 7., 18.),
    ]
}
/// A floating drop-down.
pub fn float() -> Vec<BoxShadow> {
    vec![drop_shadow(shade(0.18, 0.55), 12., 32.)]
}
/// The accent glow of the primary button, at rest and under the pointer.
pub fn glow(hovered: bool) -> Vec<BoxShadow> {
    let (y, blur, a) = if hovered {
        (4., 12., 0.32)
    } else {
        (1., 3., 0.35)
    };
    let color = if is_dark() {
        alpha(0x000000, a)
    } else {
        alpha(p().signal, a)
    };
    vec![drop_shadow(color, y, blur)]
}
/// The shade inside a button while it is held down.
pub fn pressed() -> Vec<BoxShadow> {
    vec![BoxShadow {
        inset: true,
        ..drop_shadow(alpha(0x000000, 0.18), 2., 4.)
    }]
}

/// The dimmed page behind a dialog.
pub fn veil() -> Hsla {
    alpha(0x000000, 0.45)
}

/// Equal-width digits, so amounts line up down a column.
pub fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

/// The two weights the app draws with, built in so no machine falls back to another face.
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!(
            "../../../assets/fonts/Assistant-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/Assistant-Bold.ttf")),
    ]
}

pub const S_4: f32 = 4.;
pub const S_8: f32 = 8.;
pub const S_12: f32 = 12.;
pub const S_16: f32 = 16.;
pub const S_20: f32 = 20.;
pub const S_24: f32 = 24.;
/// Table rows and the heading over them.
pub const ROW_H: f32 = 48.;
pub const TABLE_HEAD_H: f32 = 36.;
/// Rows of a form dialog: dense enough that the longest form fits a 600 px high window.
pub const DIALOG_ROW_H: f32 = 42.;
/// Height of every button and text box.
pub const CTL_H: f32 = 36.;
/// Buttons, text boxes, rows.
pub const R_CTL: f32 = 6.;
/// Cards, menus, dialogs, toasts.
pub const R_POP: f32 = 8.;
/// Height of the window's title strip and of the category bar under it.
pub const STRIP_H: f32 = 34.;
pub const BAR_H: f32 = 44.;
/// Type ramp: caption, body, heading, page title, figure. Weight (regular / bold) does the rest.
pub const FS_12: f32 = 12.;
pub const FS_14: f32 = 14.;
pub const FS_16: f32 = 16.;
pub const FS_20: f32 = 20.;
pub const FS_24: f32 = 24.;
pub const FS_28: f32 = 28.;
/// Widest a page's content gets; beyond it the label and its control lose each other.
pub const PAGE_W: f32 = 960.;
/// Real Hebrew glyphs; embedded from `assets/fonts` (see `fonts`).
pub const UI_FONT: &str = "Assistant";
pub const MONO_FONT: &str = if cfg!(windows) {
    "Cascadia Mono"
} else {
    "DejaVu Sans Mono"
};

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(v: u32) -> f32 {
        let c = |s: u32| {
            let x = (v >> s & 0xff) as f32 / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * c(16) + 0.7152 * c(8) + 0.0722 * c(0)
    }
    fn ratio(a: u32, b: u32) -> f32 {
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// WCAG AA: every text color on every surface, and the button labels.
    #[test]
    fn text_is_readable_in_both_themes() {
        for (name, p) in [("light", &LIGHT), ("dark", &DARK)] {
            assert!(ratio(p.on_signal, p.signal_hover) >= 4.5, "{name}: hover");
            assert!(ratio(p.ink, p.menu_hover) >= 4.5, "{name}: menu row");
            for bg in [p.frame, p.ground, p.surface, p.surface_hover, p.overlay] {
                for fg in [p.ink, p.muted, p.subtle, p.signal, p.danger, p.ok, p.warn] {
                    assert!(ratio(fg, bg) >= 4.5, "{name}: {fg:06x} on {bg:06x}");
                }
            }
            for fill in [p.ok_fill, p.signal_fill, p.warn_fill, p.danger_fill] {
                assert!(ratio(p.ink, fill) >= 4.5, "{name}: ink on {fill:06x}");
            }
            assert!(
                ratio(p.on_signal, p.signal) >= 4.5,
                "{name}: primary button"
            );
            assert!(ratio(p.on_danger, p.danger) >= 4.5, "{name}: danger button");
        }
    }
}
