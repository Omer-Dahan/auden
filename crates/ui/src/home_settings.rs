//! The home screen section of the settings: presets, a preview, and the cards and quick actions
//! with their switches and order.

use auden_store::{HomeItem, HomeLayout, HomePreset, HomeSection};
use gpui::{Context, Div, Stateful, div, prelude::*, px};

use crate::dashboard;
use crate::kit::{self, Icon, Variant, t};
use crate::settings::Settings;
use crate::theme as th;

fn items(layout: &HomeLayout, section: HomeSection) -> &[HomeItem] {
    match section {
        HomeSection::Card => &layout.cards,
        HomeSection::Action => &layout.actions,
    }
}

/// `layout` with one entry switched or moved to `position`, counted from 1.
fn changed(
    layout: &HomeLayout,
    section: HomeSection,
    id: &str,
    enabled: bool,
    position: Option<usize>,
) -> HomeLayout {
    let mut next = layout.clone();
    // The rows only offer ids and positions the layout holds, so nothing is refused here.
    let _ = next.change(section, id, enabled, position);
    next
}

/// A layout that differs from the default in both sections, for scripted runs.
pub fn sample() -> HomeLayout {
    let mut layout = HomeLayout::preset(HomePreset::Accountant);
    for (section, id, position) in [
        (HomeSection::Card, "top_debtors", 1),
        (HomeSection::Card, "expenses_month", 3),
        (HomeSection::Action, "new_expense", 1),
        (HomeSection::Action, "new_quote", 4),
    ] {
        layout = changed(&layout, section, id, true, Some(position));
    }
    layout
}

/// `layout` with every entry off, for scripted runs.
pub fn nothing(layout: &HomeLayout) -> HomeLayout {
    let mut next = layout.clone();
    for item in next.cards.iter_mut().chain(&mut next.actions) {
        item.enabled = false;
    }
    next
}

fn preset_button(
    id: &'static str,
    label: &str,
    preset: HomePreset,
    cx: &mut Context<Settings>,
) -> Stateful<Div> {
    kit::button(id, t(label), Variant::Standard)
        .on_click(cx.listener(move |this, _, _, cx| this.set_home(HomeLayout::preset(preset), cx)))
}

/// The home screen in small: the page's title and actions over the cards.
fn preview(layout: &HomeLayout, data: &Result<dashboard::Data, String>) -> Div {
    let frame = div()
        .flex()
        .flex_col()
        .gap(px(th::S_12))
        .p(px(th::S_16))
        .rounded(px(th::R_POP))
        .border_1()
        .border_color(th::line_strong())
        .bg(th::ground());
    let data = match data {
        Ok(data) => data,
        Err(why) => return frame.child(kit::fill(kit::small(t(why)))),
    };
    // Only a picture of the buttons: they lead nowhere and Tab passes over them.
    let buttons = dashboard::action_buttons(layout, |id| format!("preview-{id}").into())
        .into_iter()
        .map(|(_, button)| button.tab_stop(false).cursor_default());
    let head = kit::row()
        .items_center()
        .justify_between()
        .gap(px(th::S_16))
        .child(kit::strong(t("בית")))
        .child(dashboard::action_row().children(buttons));
    frame.child(head).children(dashboard::cards(data, layout))
}

fn arrow(
    id: (&'static str, usize),
    icon: Icon,
    to: Option<HomeLayout>,
    cx: &mut Context<Settings>,
) -> Stateful<Div> {
    let color = if to.is_some() {
        th::ink()
    } else {
        th::subtle()
    };
    let button = kit::tabbable(kit::ring_border(div().id(id)))
        .size(px(28.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(th::R_CTL))
        .child(kit::icon(icon, 16., color));
    match to {
        Some(layout) => button
            .cursor_pointer()
            .hover(|s| s.bg(th::wash_strong()))
            .on_click(cx.listener(move |this, _, _, cx| this.set_home(layout.clone(), cx))),
        None => button.tab_stop(false),
    }
}

/// One section's whole catalog in display order.
fn list(layout: &HomeLayout, section: HomeSection, cx: &mut Context<Settings>) -> Div {
    let (title, ids) = match section {
        HomeSection::Card => ("כרטיסים", ["card-up", "card-down", "card-on"]),
        HomeSection::Action => ("פעולות מהירות", ["action-up", "action-down", "action-on"]),
    };
    let entries = items(layout, section);
    let rows = entries
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let (name, hint) = match section {
                HomeSection::Card => (dashboard::card_name(item.id), None),
                HomeSection::Action => (
                    dashboard::action_name(item.id),
                    (!dashboard::action_built(item.id)).then_some("המסך עוד לא נבנה"),
                ),
            };
            let (id, on) = (item.id, item.enabled);
            // Positions count from 1, so the row above is `i` and the one below `i + 2`.
            let to = |position| changed(layout, section, id, on, Some(position));
            let up = arrow((ids[0], i), Icon::Up, (i > 0).then(|| to(i)), cx);
            let below = (i + 1 < entries.len()).then(|| to(i + 2));
            let down = arrow((ids[1], i), Icon::Down, below, cx);
            let flipped = changed(layout, section, id, !on, None);
            let switch = kit::toggle((ids[2], i), on)
                .on_click(cx.listener(move |this, _, _, cx| this.set_home(flipped.clone(), cx)));
            let controls = kit::row()
                .items_center()
                .gap(px(th::S_4))
                .child(up)
                .child(down)
                .child(div().px(px(th::S_8)).child(switch));
            kit::setting(t(name)).sub(hint.map(t)).end(controls)
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(360.))
        .gap(px(th::S_4))
        .child(kit::heading(t(title)))
        .child(kit::stack(rows))
}

/// The section as `layout` stands now.
pub fn section(
    layout: &HomeLayout,
    data: &Result<dashboard::Data, String>,
    cx: &mut Context<Settings>,
) -> Div {
    let presets = kit::row()
        .items_center()
        .flex_wrap()
        .gap(px(th::S_8))
        .child(kit::small(t("פריסה מוכנה:")))
        .child(preset_button(
            "home-accountant",
            "רואה חשבון",
            HomePreset::Accountant,
            cx,
        ))
        .child(preset_button(
            "home-business",
            "בעל עסק",
            HomePreset::Business,
            cx,
        ));
    let lists = kit::row()
        .flex_wrap()
        .items_start()
        .gap(px(th::S_12))
        .child(list(layout, HomeSection::Card, cx))
        .child(list(layout, HomeSection::Action, cx));
    kit::group(t("מסך הבית"))
        .gap(px(th::S_12))
        .child(presets)
        .child(preview(layout, data))
        .child(lists)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(layout: &HomeLayout, section: HomeSection) -> Vec<&str> {
        items(layout, section)
            .iter()
            .filter(|item| item.enabled)
            .map(|item| item.id)
            .collect()
    }

    #[test]
    fn a_switch_and_a_move_change_one_entry() {
        let start = HomeLayout::default();
        let off = changed(&start, HomeSection::Card, "overdue", false, None);
        assert_eq!(
            shown(&off, HomeSection::Card),
            ["open_collect", "income_month", "vat_due"]
        );
        let up = changed(&start, HomeSection::Action, "new_receipt", true, Some(1));
        assert_eq!(
            shown(&up, HomeSection::Action),
            ["new_receipt", "new_invoice"]
        );
        assert!(shown(&nothing(&start), HomeSection::Card).is_empty());
    }
}
