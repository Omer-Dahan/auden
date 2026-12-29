//! Design tokens, ported value by value from the design system's `tokens.css`: Windows 11 Settings
//! language, a quiet page, flat cards with a hairline, one accent. Values only live here.
//! Color rule: the accent means "you can act here", green/amber/red mean a state, nothing else is
//! colored.

use gpui::{Hsla, Rgba};
use std::sync::atomic::{AtomicBool, Ordering};

struct Palette {
    /// Window frame: title bar and sidebar.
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
    signal: u32,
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
    frame: 0xeef1f5,
    ground: 0xf7f9fb,
    surface: 0xffffff,
    surface_hover: 0xf3f6f9,
    overlay: 0xffffff,
    ink: 0x1a1c1f,
    muted: 0x575d65,
    subtle: 0x666d76,
    line: 0xe1e5ea,
    line_strong: 0xc3cad3,
    signal: 0x0a5fb4,
    on_signal: 0xffffff,
    danger: 0xb3261e,
    on_danger: 0xffffff,
    ok: 0x0f7a3d,
    warn: 0x8a5200,
    ok_fill: 0xe1f9eb,
    signal_fill: 0xdfecfa,
    warn_fill: 0xfbefdf,
    danger_fill: 0xfae2e0,
};

const DARK: Palette = Palette {
    frame: 0x1d2126,
    ground: 0x252a30,
    surface: 0x2d333a,
    surface_hover: 0x353c44,
    overlay: 0x343b43,
    ink: 0xf3f5f7,
    muted: 0xb4bcc6,
    subtle: 0xa3acb7,
    line: 0x3b424b,
    line_strong: 0x56606c,
    signal: 0x6cb8ff,
    on_signal: 0x06233d,
    danger: 0xff9a92,
    on_danger: 0x3d0a06,
    ok: 0x6fd598,
    warn: 0xf2c661,
    ok_fill: 0x2f423f,
    signal_fill: 0x2f3e4d,
    warn_fill: 0x424037,
    danger_fill: 0x443a3e,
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
    line_strong
);
colors!(signal, on_signal, danger, on_danger, ok, warn);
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

pub const S_4: f32 = 4.;
pub const S_8: f32 = 8.;
pub const S_12: f32 = 12.;
pub const S_16: f32 = 16.;
pub const S_20: f32 = 20.;
pub const S_24: f32 = 24.;
pub const S_36: f32 = 36.;
/// Table rows and the heading over them.
pub const ROW_H: f32 = 48.;
pub const TABLE_HEAD_H: f32 = 36.;
/// Rows of a form dialog: dense enough that the longest form fits a 600 px high window.
pub const DIALOG_ROW_H: f32 = 42.;
/// Buttons, text boxes, rows, cards.
pub const R_CTL: f32 = 5.;
/// Menus, dialogs, toasts, the page's corner.
pub const R_POP: f32 = 8.;
/// Type ramp: caption, body, subtitle, title. Weight (regular / semibold) does the rest.
pub const FS_12: f32 = 12.;
pub const FS_14: f32 = 14.;
pub const FS_20: f32 = 20.;
pub const FS_28: f32 = 28.;
/// Widest a page's content gets; beyond it the label and its control lose each other.
pub const PAGE_W: f32 = 960.;
/// Chosen over the tokens' Segoe UI: it has real Hebrew glyphs, a real semibold, and is installed
/// on the development server.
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
