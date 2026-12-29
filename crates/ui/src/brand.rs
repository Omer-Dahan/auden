//! The product's mark: the wordmark at the head of the launcher and the window's icon.

use std::sync::Arc;

use gpui::{AnyElement, Div, Image, ImageFormat, div, img, prelude::*, px};

use crate::kit::{self, t};
use crate::theme as th;

const WORDMARK_LIGHT: &str = include_str!("../../../assets/brand/auden-wordmark-light.svg");
const WORDMARK_DARK: &str = include_str!("../../../assets/brand/auden-wordmark.svg");
const ICON: &[u8] = include_bytes!("../../../assets/brand/icons/auden-256.png");

const WORDMARK_HEIGHT: f32 = 36.;
/// Width over height of the wordmark's view box.
const WORDMARK_RATIO: f32 = 2348. / 848.;

/// The wordmark drawn for the current theme. GPUI rasterises an SVG at its own size, so the size
/// is brought down to twice the displayed one to keep the edges smooth.
fn wordmark() -> Arc<Image> {
    let svg = if th::is_dark() {
        WORDMARK_DARK
    } else {
        WORDMARK_LIGHT
    };
    let height = WORDMARK_HEIGHT * 2.;
    let svg = svg.replacen(
        r#"width="2348" height="848""#,
        &format!(
            r#"width="{}" height="{height}""#,
            (height * WORDMARK_RATIO).round()
        ),
        1,
    );
    Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
}

/// The launcher's title row: the wordmark with the Hebrew name, and the screen's action.
pub fn header(actions: Option<AnyElement>) -> Div {
    let name = kit::row()
        .items_center()
        .gap(px(th::S_16))
        .child(
            img(wordmark())
                .w(px(WORDMARK_HEIGHT * WORDMARK_RATIO))
                .h(px(WORDMARK_HEIGHT)),
        )
        .child(
            div()
                .text_size(px(th::FS_28))
                .line_height(px(36.))
                .font_weight(gpui::FontWeight::BOLD)
                .child(t("אודן")),
        );
    kit::row()
        .items_center()
        .justify_between()
        .gap(px(th::S_16))
        .min_h(px(36.))
        .child(name)
        .children(actions)
}

/// The small mark of the window's title strip.
pub fn mark() -> Arc<Image> {
    static MARK: std::sync::LazyLock<Arc<Image>> =
        std::sync::LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Png, ICON.to_vec())));
    MARK.clone()
}

/// Shown by X11. Windows takes the icon embedded by the build script.
pub fn window_icon() -> Option<Arc<image::RgbaImage>> {
    let icon = image::load_from_memory_with_format(ICON, image::ImageFormat::Png);
    icon.ok().map(|icon| Arc::new(icon.into_rgba8()))
}
