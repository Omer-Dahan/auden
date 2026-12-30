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
    /// Outlines of text boxes and buttons: they show where the control is, so 3:1.
    line_strong: u32,
    /// Decoration only: the rule in the category bar, the edge of floating boxes.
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
    muted: 0x58616f,
    subtle: 0x5c6573,
    line: 0xe3e7ec,
    line_strong: 0x818a98,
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
    line_strong: 0x737e8d,
    divider: 0x454d58,
    menu_hover: 0x2f3f55,
    signal: 0x80c3ff,
    signal_hover: 0x9ed1ff,
    on_signal: 0x06233d,
    danger: 0xffa8a1,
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

const WASH: f32 = 0.05;
const WASH_STRONG: f32 = 0.09;
/// How far a filled box deepens while it is held down.
pub const PRESS_STEP: f32 = 0.05;

/// Hover fill.
pub fn wash() -> Hsla {
    alpha(p().ink, WASH)
}
/// Selected / pressed fill.
pub fn wash_strong() -> Hsla {
    alpha(p().ink, WASH_STRONG)
}
/// A fill one step toward the ink (lighter on dark, darker on light): hover/press of filled buttons.
pub fn step(c: Hsla, amount: f32) -> Hsla {
    shift(c, amount, is_dark())
}
fn shift(mut c: Hsla, amount: f32, dark: bool) -> Hsla {
    c.l = if dark {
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

/// Asks a face for equal-width digits. The built-in one has no such feature: `fonts` evens its
/// digits instead.
pub fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

/// The two weights the app draws with, built in so no machine falls back to another face.
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    [
        &include_bytes!("../../../assets/fonts/Assistant-Regular.ttf")[..],
        &include_bytes!("../../../assets/fonts/Assistant-Bold.ttf")[..],
    ]
    .map(|font| Cow::Owned(tabular_digits(font)))
    .into()
}

/// Big-endian number of `len` bytes at `at`.
fn be(font: &[u8], at: usize, len: usize) -> usize {
    font[at..at + len]
        .iter()
        .fold(0, |n, &b| n << 8 | usize::from(b))
}

/// Where a table of a TrueType file starts.
fn sfnt_table(font: &[u8], tag: &[u8; 4]) -> Option<usize> {
    (0..be(font, 4, 2))
        .map(|i| 12 + 16 * i)
        .find(|&at| font[at..at + 4] == *tag)
        .map(|at| be(font, at + 8, 4))
}

/// Where the `hmtx` entry (advance, left side bearing) of each digit's glyph is.
fn digit_metrics(font: &[u8]) -> Option<[usize; 10]> {
    let cmap = sfnt_table(font, b"cmap")?;
    let hmtx = sfnt_table(font, b"hmtx")?;
    let long = be(font, sfnt_table(font, b"hhea")? + 34, 2);
    // The segmented Unicode subtable.
    let sub = (0..be(font, cmap + 2, 2))
        .map(|i| cmap + be(font, cmap + 8 + 8 * i, 4))
        .find(|&at| be(font, at, 2) == 4)?;
    let twice = be(font, sub + 6, 2);
    let (ends, starts) = (sub + 14, sub + 16 + twice);
    let (deltas, offsets) = (starts + twice, starts + 2 * twice);
    let mut found = [0; 10];
    for (digit, entry) in found.iter_mut().enumerate() {
        let code = usize::from(b'0') + digit;
        let segment = (0..twice)
            .step_by(2)
            .find(|&s| code <= be(font, ends + s, 2) && code >= be(font, starts + s, 2))?;
        let glyph = match be(font, offsets + segment, 2) {
            0 => code,
            offset => {
                let start = be(font, starts + segment, 2);
                be(font, offsets + segment + offset + 2 * (code - start), 2)
            }
        };
        let glyph = (glyph + be(font, deltas + segment, 2)) & 0xffff;
        // Glyphs past the long entries share one advance and cannot be widened alone.
        (glyph < long).then_some(())?;
        *entry = hmtx + 4 * glyph;
    }
    Some(found)
}

/// The font with every digit as wide as the widest, a narrower one centred in that width.
fn tabular_digits(font: &[u8]) -> Vec<u8> {
    let mut out = font.to_vec();
    let Some(digits) = digit_metrics(font) else {
        return out;
    };
    let widest = digits.iter().map(|&at| be(font, at, 2)).max().unwrap_or(0);
    for at in digits {
        let spare = widest - be(font, at, 2);
        let bearing = i16::from_be_bytes([font[at + 2], font[at + 3]]) + (spare / 2) as i16;
        out[at..at + 2].copy_from_slice(&(widest as u16).to_be_bytes());
        out[at + 2..at + 4].copy_from_slice(&bearing.to_be_bytes());
    }
    out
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

    #[test]
    fn every_digit_of_the_built_in_font_is_equally_wide() {
        for font in fonts() {
            let digits = digit_metrics(&font).expect("the digits are in the font");
            let widths = digits.map(|at| be(&font, at, 2));
            assert_eq!(widths, [widths[0]; 10]);
        }
    }

    /// Body text. Nothing below is large enough for the 3:1 that large text is allowed, so
    /// placeholders, headings and disabled labels are held to it too.
    const TEXT: f32 = 4.5;
    /// Edges and marks that carry meaning.
    const EDGE: f32 = 3.0;

    fn solid(v: u32) -> Rgba {
        gpui::rgb(v)
    }
    /// The ink at `a` over `bg`: what `wash` and `wash_strong` come to on screen.
    fn washed(p: &Palette, bg: Rgba, a: f32) -> Rgba {
        let ink = solid(p.ink);
        let mix = |i: f32, b: f32| i * a + b * (1. - a);
        Rgba {
            r: mix(ink.r, bg.r),
            g: mix(ink.g, bg.g),
            b: mix(ink.b, bg.b),
            a: 1.,
        }
    }
    fn lum(c: Rgba) -> f32 {
        let lin = |x: f32| {
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }
    fn ratio(a: Rgba, b: Rgba) -> f32 {
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Every pair the app draws, as (what, foreground, background, least ratio).
    fn pairs(p: &Palette, dark: bool) -> Vec<(String, Rgba, Rgba, f32)> {
        let mut out = Vec::new();
        let mut add = |what: String, fg: Rgba, bg: Rgba, least: f32| {
            out.push((what, fg, bg, least));
        };
        let [frame, ground, surface, surface_hover, overlay, menu_hover] = [
            p.frame,
            p.ground,
            p.surface,
            p.surface_hover,
            p.overlay,
            p.menu_hover,
        ]
        .map(solid);
        let ink = solid(p.ink);
        let muted = solid(p.muted);
        // Also the placeholder color.
        let subtle = solid(p.subtle);
        let link = solid(p.signal);
        let danger = solid(p.danger);
        let ok = solid(p.ok);
        let warn = solid(p.warn);

        let backgrounds = [
            ("frame", frame),
            ("ground", ground),
            ("surface", surface),
            ("surface_hover", surface_hover),
            ("overlay", overlay),
        ];
        let texts = [
            ("body", ink),
            ("secondary/muted", muted),
            ("placeholder", subtle),
            ("link", link),
            ("danger", danger),
            ("ok", ok),
            ("warn", warn),
        ];
        for (bg_name, bg) in backgrounds {
            for (fg_name, fg) in texts {
                add(format!("{fg_name} on {bg_name}"), fg, bg, TEXT);
            }
        }

        add("table header on its fill".into(), muted, surface, TEXT);
        for (bg_name, bg) in [
            ("ground", ground),
            ("surface", surface),
            ("overlay", overlay),
        ] {
            let off = washed(p, bg, WASH);
            add(format!("disabled text on {bg_name}"), subtle, off, TEXT);
        }
        // Tabs under the pointer and held down sit on the page.
        for a in [WASH, WASH_STRONG] {
            let bg = washed(p, ground, a);
            add(format!("tab on ground, wash {a}"), muted, bg, TEXT);
        }
        // A picked row, and a link in a row: hovered or held, on a plain or a hovered row.
        let picked = washed(p, surface, WASH_STRONG);
        for (fg_name, fg) in texts {
            if fg_name != "placeholder" {
                add(format!("{fg_name} on a picked row"), fg, picked, TEXT);
            }
        }
        for (fg_name, fg) in [("link", link), ("danger link", danger)] {
            for a in [WASH, WASH_STRONG] {
                let bg = washed(p, surface_hover, a);
                add(
                    format!("{fg_name}, wash {a} on a hovered row"),
                    fg,
                    bg,
                    TEXT,
                );
            }
        }
        // Rows and menu items under the pointer and held down.
        let held = |v: u32| Rgba::from(shift(color(v), PRESS_STEP, dark));
        for (bg_name, bg) in [
            ("menu row", menu_hover),
            ("held menu row", held(p.menu_hover)),
            ("held table row", held(p.surface_hover)),
        ] {
            for (fg_name, fg) in [("body", ink), ("muted", muted), ("danger", danger)] {
                add(format!("{fg_name} on a {bg_name}"), fg, bg, TEXT);
            }
        }

        for (bg_name, fg, bg) in [
            ("accent", p.on_signal, p.signal),
            ("hovered accent", p.on_signal, p.signal_hover),
            ("danger fill", p.on_danger, p.danger),
        ] {
            add(format!("text on {bg_name}"), solid(fg), solid(bg), TEXT);
        }
        for (name, fg, bg) in [
            ("ok", ok, p.ok_fill),
            ("warn", warn, p.warn_fill),
            ("accent", link, p.signal_fill),
            ("danger", danger, p.danger_fill),
        ] {
            add(format!("{name} on its soft tone"), fg, solid(bg), TEXT);
            add(format!("body on the {name} tone"), ink, solid(bg), TEXT);
        }

        let line_strong = solid(p.line_strong);
        for (bg_name, bg) in [
            ("ground", ground),
            ("surface", surface),
            ("overlay", overlay),
        ] {
            add(
                format!("control outline on {bg_name}"),
                line_strong,
                bg,
                EDGE,
            );
        }
        // Focus ring, hover edge, selected tab, row marker.
        for (bg_name, bg) in backgrounds {
            add(format!("accent edge on {bg_name}"), link, bg, EDGE);
        }
        add("accent marker on a menu row".into(), link, menu_hover, EDGE);
        add("switch that is off".into(), muted, surface, EDGE);
        add("neutral status dot".into(), subtle, surface, EDGE);
        out
    }

    #[test]
    fn every_pair_has_enough_contrast_in_both_themes() {
        let mut failures = Vec::new();
        for (theme, p, dark) in [("light", &LIGHT, false), ("dark", &DARK, true)] {
            for (what, fg, bg, least) in pairs(p, dark) {
                let got = ratio(fg, bg);
                if got < least {
                    failures.push(format!("{theme}: {what}: {got:.2} < {least}"));
                }
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }
}
