//! The first screen: every registered business (רשימת עוסקים) as a row of a ledger. Entering one
//! opens its workspace; `businesses` holds the dialogs that add, edit and delete one.

use std::path::{Path, PathBuf};

use auden_core::business::{Business, BusinessNumber};
use auden_store::BusinessDb;
use chrono::NaiveDate;
use gpui::{
    Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    MouseButton, SharedString, Stateful, Window, div, prelude::*, px,
};

use crate::businesses::{Deletion, Form};
use crate::doc_new::{self, FormKey};
use crate::documents::ils;
use crate::field::Field;
use crate::kit::{self, Icon, MenuItem, Tone, Variant, ltr, t};
use crate::theme as th;

/// What the shell has to know about.
pub enum Event {
    /// The user asked to work in this business's book.
    Selected(String),
    /// The registry changed.
    Changed,
    /// The user asked to restore from a backup.
    Restore,
}

/// What a card says about a book.
#[derive(Debug, PartialEq)]
struct Figures {
    open_documents: usize,
    /// What the open documents still ask for, in agorot.
    balance: i64,
}

/// `None` when the book cannot be read. A book that was never opened is not created just to be
/// counted.
fn figures(db: &Path, number: &BusinessNumber, today: NaiveDate) -> Option<Figures> {
    let registry = BusinessDb::open(db).ok()?;
    if !registry.book_path(number).ok()?.exists() {
        return None;
    }
    let book = registry.open_book(number).ok()?;
    let open = book.open_entries(None, Some(today)).ok()?;
    Some(Figures {
        open_documents: open.len(),
        balance: open.iter().map(|entry| entry.item.balance).sum(),
    })
}

/// The search rule: part of the name or of the number.
fn matches(business: &Business, search: &str) -> bool {
    let search = search.trim().to_lowercase();
    business.name.to_lowercase().contains(&search) || business.number.as_str().contains(&search)
}

pub struct Launcher {
    pub(crate) db: PathBuf,
    list: Result<Vec<Business>, String>,
    /// One per business of `list`, in the same order.
    figures: Vec<Option<Figures>>,
    search: Entity<Field>,
    pub(crate) form: Option<Form>,
    /// The business the user asked to delete.
    pub(crate) deletion: Option<Deletion>,
    /// Focus handles of the deletion question's buttons.
    pub(crate) confirm: FocusHandle,
    pub(crate) cancel: FocusHandle,
    /// One per business of `list`: its row.
    entries: Vec<FocusHandle>,
    /// The business picked with the arrows or the mouse. While the search hides it, or before
    /// any pick, the first one shown stands in.
    selected: Option<BusinessNumber>,
    /// Focus handle of the empty state's button.
    first: FocusHandle,
    /// The focus goes to the search box once it is drawn.
    landing: bool,
}

impl EventEmitter<Event> for Launcher {}

impl Launcher {
    pub fn new(db: PathBuf, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new(false, cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let mut this = Launcher {
            db,
            list: Ok(Vec::new()),
            figures: Vec::new(),
            search,
            form: None,
            deletion: None,
            confirm: cx.focus_handle(),
            cancel: cx.focus_handle(),
            entries: Vec::new(),
            selected: None,
            first: cx.focus_handle().tab_index(0).tab_stop(true),
            landing: true,
        };
        this.reload();
        this
    }

    pub(crate) fn reload(&mut self) {
        self.list = BusinessDb::open(&self.db)
            .and_then(|db| db.list_businesses())
            .map_err(|e| e.to_string());
        let today = chrono::Local::now().date_naive();
        self.figures = self
            .taken()
            .iter()
            .map(|b| figures(&self.db, &b.number, today))
            .collect();
    }

    /// Back on the screen: the books may have changed since the last visit.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.deletion = None;
        self.search.update(cx, |f, cx| f.set("", cx));
        self.reload();
        self.selected = None;
        self.landing = true;
        cx.notify();
    }

    pub fn take_land(&mut self, cx: &gpui::App) -> Option<FocusHandle> {
        let free = self.form.is_none() && self.deletion.is_none();
        (std::mem::take(&mut self.landing) && free).then(|| {
            if self.is_empty() {
                self.first.clone()
            } else {
                self.search.focus_handle(cx)
            }
        })
    }

    /// The businesses the search shows, by their place in the list.
    fn found(&self, cx: &gpui::App) -> Vec<usize> {
        let search = self.search.read(cx).text();
        let all = self.taken().iter().enumerate();
        all.filter(|(_, b)| matches(b, search))
            .map(|(i, _)| i)
            .collect()
    }

    /// The row Enter opens, by its place in the list: the picked one while it is shown.
    fn current(&self, found: &[usize]) -> Option<usize> {
        let picked = found.iter().copied().find(|&i| {
            let business = self.taken().get(i);
            business.is_some_and(|b| Some(&b.number) == self.selected.as_ref())
        });
        picked.or_else(|| found.first().copied())
    }

    /// Down from the search box goes to the selected row, then Down and Up move between the rows
    /// and Up from the first goes back. Enter in the search box opens the selected one.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.found(cx);
        let Some(current) = self.current(&found) else {
            return;
        };
        let search = self.search.focus_handle(cx);
        let searching = search.is_focused(window);
        let in_rows = found
            .iter()
            .filter_map(|&i| self.entries.get(i))
            .any(|row| row.contains_focused(window, cx));
        let at = found.iter().position(|&i| i == current).unwrap_or(0);
        let to = match doc_new::form_key(event, cx) {
            Some(FormKey::Next) if searching => {
                if let Some(business) = self.taken().get(current) {
                    cx.emit(Event::Selected(business.number.as_str().to_owned()));
                }
                Some(None)
            }
            Some(FormKey::Down) if searching => Some(Some(current)),
            Some(FormKey::Down) if in_rows => Some(found.get(at + 1).copied().or(Some(current))),
            Some(FormKey::Up) if in_rows && at == 0 => {
                doc_new::focus_on(&search, window, cx);
                Some(None)
            }
            Some(FormKey::Up) if in_rows => Some(Some(found[at - 1])),
            _ => None,
        };
        let Some(to) = to else { return };
        if let Some(i) = to {
            self.selected = self.taken().get(i).map(|b| b.number.clone());
            if let Some(row) = self.entries.get(i) {
                doc_new::focus_on(row, window, cx);
            }
            cx.notify();
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    pub fn escape(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if doc_new::is_escape(event) && !self.search.read(cx).text().is_empty() {
            self.search.update(cx, |f, cx| f.set("", cx));
            doc_new::focus_on(&self.search.focus_handle(cx), window, cx);
            cx.stop_propagation();
        }
    }

    pub(crate) fn script_search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |f, cx| f.set(text, cx));
    }

    pub fn find(&self, number: &str) -> Option<&Business> {
        self.taken().iter().find(|b| b.number.as_str() == number)
    }

    /// There is nothing to show yet, so the empty state holds the screen's one action.
    pub fn is_empty(&self) -> bool {
        self.list.as_ref().is_ok_and(|list| list.is_empty())
    }

    /// Back from a dialog of the shell: the focus returns to the screen.
    pub fn land_again(&mut self, cx: &mut Context<Self>) {
        self.landing = true;
        cx.notify();
    }

    fn restore_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        kit::button("launcher-restore", t("שחזור מגיבוי"), Variant::Quiet)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Restore)))
    }

    /// The header's buttons once there are businesses.
    pub fn actions(&self, cx: &mut Context<Self>) -> Div {
        kit::row()
            .gap(px(th::S_8))
            .child(self.add_button(cx))
            .child(self.restore_button(cx))
    }

    /// The screen's one filled button.
    fn add_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        kit::button("add-business-open", t("עוסק חדש"), Variant::Primary)
            .on_click(cx.listener(|this, _, window, cx| this.open_form(window, cx)))
    }

    pub(crate) fn taken(&self) -> &[Business] {
        self.list.as_deref().unwrap_or_default()
    }

    /// Everything under the title.
    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        let subtitle = kit::fill(kit::para(t("הנהלת חשבונות לכל העוסקים שלך"))).mt(px(-th::S_16));
        let page = kit::groups().child(subtitle);
        if let Err(error) = &self.list {
            return page.child(kit::banner(
                Tone::Bad,
                t("לא הצלחנו לקרוא את רשימת העוסקים"),
                Some(t(error)),
            ));
        }
        if self.is_empty() {
            return page.child(self.first_business(cx));
        }
        while self.entries.len() < self.taken().len() {
            self.entries.push(cx.focus_handle().tab_index(0));
        }
        let search = kit::setting(t("חיפוש"))
            .sub(t("לפי שם העסק או מספרו"))
            .card(div().w(px(260.)).child(self.search.clone()));
        let found = self.found(cx);
        let current = self.current(&found);
        let total = self.taken().len();
        let filtered = found.len() < total && !found.is_empty();
        let count = filtered.then(|| {
            let line = format!("מוצגים {} מתוך {total} עסקים", found.len());
            kit::note(t(&line))
        });
        let rows: Vec<Div> = found
            .iter()
            .enumerate()
            .map(|(at, &i)| {
                let business = &self.list.as_deref().unwrap_or_default()[i];
                let refused = self.refusal(&business.number, cx);
                let place = Place {
                    i,
                    selected: current == Some(i),
                    focus: self.entries[i].clone().tab_stop(current == Some(i)),
                };
                let business = &self.taken()[i];
                div()
                    .flex()
                    .flex_col()
                    .when(at > 0, |d| d.border_t_1().border_color(th::line()))
                    .children(refused)
                    .child(ledger_row(place, business, self.figures[i].as_ref(), cx))
            })
            .collect();
        let ledger = if rows.is_empty() {
            let clear =
                kit::clear_filter("launcher-clear").on_click(cx.listener(|this, _, window, cx| {
                    this.search.update(cx, |f, cx| f.set("", cx));
                    doc_new::focus_on(&this.search.focus_handle(cx), window, cx);
                }));
            kit::no_results(t("אין עוסק שמתאים לחיפוש"), clear)
        } else {
            kit::card()
                .p(px(th::S_4))
                .gap(px(0.))
                .child(headings())
                .children(rows)
        };
        let keys = "חצים לבחירת עסק, Enter לכניסה, Tab לתפריט, Esc לניקוי החיפוש";
        page.child(search)
            .children(count)
            .child(ledger)
            .child(kit::note(t(keys)))
    }

    /// The empty registry: what the screen is for and the way to start.
    fn first_business(&self, cx: &mut Context<Self>) -> Div {
        let add = kit::button(
            "add-first-business",
            t("הוספת העסק הראשון"),
            Variant::Primary,
        )
        .track_focus(&self.first)
        .on_click(cx.listener(|this, _, window, cx| this.open_form(window, cx)));
        let why = "לכל עסק ספר חשבונות נפרד. מתחילים בשם העסק ובמספר העוסק או הח.פ.";
        kit::card()
            .py(px(th::S_24))
            .items_center()
            .gap(px(th::S_12))
            .child(kit::icon(Icon::Server, 28., th::subtle()))
            .child(kit::strong(t("עדיין אין עוסקים רשומים")))
            .child(kit::para(t(why)))
            .child(
                kit::row()
                    .gap(px(th::S_8))
                    .child(add)
                    .child(self.restore_button(cx)),
            )
    }
}

/// Widths of the ledger's columns after the name.
const OPEN_W: f32 = 150.;
const BALANCE_W: f32 = 130.;
/// The enter button and the menu.
const ACTIONS_W: f32 = 116.;

/// The columns every row of the ledger lines up under.
fn columns_row() -> Div {
    kit::row().items_center().gap(px(th::S_16)).px(px(th::S_12))
}

fn headings() -> Div {
    columns_row()
        .h(px(th::TABLE_HEAD_H))
        .border_b_1()
        .border_color(th::divider())
        .child(kit::fill(kit::small(t("עסק"))).flex_1().min_w(px(0.)))
        .child(
            div()
                .w(px(OPEN_W))
                .child(kit::figure(kit::small(t("מסמכים פתוחים")))),
        )
        .child(
            div()
                .w(px(BALANCE_W))
                .child(kit::figure(kit::small(t("יתרה פתוחה")))),
        )
        .child(div().w(px(ACTIONS_W)))
}

/// Where a row stands in the ledger.
struct Place {
    i: usize,
    selected: bool,
    focus: FocusHandle,
}

/// A click anywhere on the row enters, as do Enter and Space on the focused row.
fn ledger_row(
    place: Place,
    business: &Business,
    figures: Option<&Figures>,
    cx: &mut Context<Launcher>,
) -> Stateful<Div> {
    let Place { i, selected, focus } = place;
    let number = business.number.as_str().to_owned();
    let about = format!("{} · {}", business.kind.label(), ltr(&number));
    // A book that was never opened, or cannot be read, has no figures.
    let open = figures.map_or_else(|| "-".to_owned(), |f| f.open_documents.to_string());
    let balance = figures.map_or_else(|| "-".to_owned(), |f| ils(f.balance));
    let state = (!business.active).then(|| kit::status(t("לא פעיל"), Tone::Neutral));
    let enter = {
        let number = number.clone();
        kit::button(("enter-business", i), t("כניסה"), Variant::Standard)
            .tab_stop(selected)
            .on_click(cx.listener(move |_, _, _, cx| {
                // The row under the button would enter a second time.
                cx.stop_propagation();
                cx.emit(Event::Selected(number.clone()));
            }))
    };
    let menu = div()
        .id(("business-menu", i))
        // The row under the menu must not be entered.
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(more(&business.number, selected, cx));
    let picked = business.number.clone();
    let row = columns_row()
        .id(("business", i))
        .min_h(px(64.))
        .py(px(th::S_8))
        .rounded(px(th::R_CTL))
        .cursor_pointer();
    kit::revealable(kit::ring_border(row).track_focus(&focus))
        .focus_visible(kit::ring)
        .map(|row| {
            if selected {
                kit::selected_row(kit::hover_row(row))
            } else {
                row.hover(kit::hover_row)
            }
        })
        .active(kit::press_row)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.selected = Some(picked.clone());
                cx.notify();
            }),
        )
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Event::Selected(number.clone()))))
        .child(
            kit::col()
                .flex_1()
                .min_w(px(0.))
                .gap(px(th::S_4))
                .child(
                    kit::row()
                        .items_center()
                        .gap(px(th::S_8))
                        .child(
                            kit::strong(t(&business.name))
                                .min_w(px(0.))
                                .text_size(px(th::FS_16))
                                .font_weight(FontWeight::BOLD)
                                .truncate(),
                        )
                        .children(state),
                )
                .child(kit::fill(kit::small(t(&about)))),
        )
        .child(div().w(px(OPEN_W)).child(kit::figure(kit::para(ltr(open)))))
        .child(
            div()
                .w(px(BALANCE_W))
                .child(kit::figure(kit::para(ltr(balance)).text_color(th::ink()))),
        )
        .child(
            kit::row()
                .w(px(ACTIONS_W))
                .items_center()
                .justify_end()
                .gap(px(th::S_8))
                .child(enter)
                .child(menu),
        )
}

/// The id of a card's "…" menu.
pub(crate) fn menu_id(number: &BusinessNumber) -> SharedString {
    format!("business-more-{number}").into()
}

fn more(number: &BusinessNumber, stop: bool, cx: &mut Context<Launcher>) -> Div {
    let items = vec![
        MenuItem::new(t("עריכת פרטים")),
        MenuItem::new(t("מחיקה")).danger(),
    ];
    let (view, chosen) = (cx.entity(), number.clone());
    kit::more_in_row(menu_id(number), stop, items, move |i, window, cx| {
        view.update(cx, |this, cx| match i {
            0 => this.open_edit(&chosen, window, cx),
            _ => this.ask_delete(&chosen, window, cx),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::keys::press;
    use gpui::{TestAppContext, VisualTestContext, Window};

    /// The launcher's dialog alone, as the shell lays it over the page.
    struct Host(Entity<Launcher>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .children(self.0.update(cx, |view, cx| view.dialog(cx)))
        }
    }

    #[gpui::test]
    fn enter_presses_the_focused_button_of_the_deletion_question(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let demo = crate::demo::create(dir.path(), today).unwrap();
        // A business without a book, so it may be deleted.
        let number: BusinessNumber = "515327120".parse().unwrap();
        cx.update(kit::bind_keys);
        let (host, cx) =
            cx.add_window_view(|_, cx| Host(cx.new(|cx| Launcher::new(demo.db.clone(), cx))));
        let launcher = host.read_with(cx, |host, _| host.0.clone());
        let count = launcher.read_with(cx, |view, _| view.taken().len());
        let ask = |cx: &mut VisualTestContext| {
            launcher.update_in(cx, |view, window, cx| view.ask_delete(&number, window, cx));
            cx.run_until_parked();
        };

        // Cancel has the focus when the question opens.
        ask(cx);
        press(cx, "enter");
        launcher.read_with(cx, |view, _| {
            assert!(view.deletion.is_none());
            assert_eq!(view.taken().len(), count);
        });

        ask(cx);
        press(cx, "tab");
        press(cx, "enter");
        launcher.read_with(cx, |view, _| {
            assert!(view.deletion.is_none());
            assert!(view.find(number.as_str()).is_none());
            assert_eq!(view.taken().len(), count - 1);
        });
    }

    #[test]
    fn a_card_counts_the_open_book_and_creates_none() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let demo = crate::demo::create(dir.path(), today).unwrap();
        let registry = BusinessDb::open(&demo.db).unwrap();
        let [with_book, without]: [BusinessNumber; 2] =
            ["513456780", "515327120"].map(|n| n.parse().unwrap());
        let open = figures(&demo.db, &with_book, today).unwrap();
        assert_eq!(open.open_documents, 3);
        assert!(open.balance > 0);
        assert_eq!(figures(&demo.db, &without, today), None);
        assert!(!registry.book_path(&without).unwrap().exists());
    }

    #[test]
    fn search_finds_by_name_or_number() {
        let business = Business {
            name: "נגרות אלון".to_owned(),
            number: "513456780".parse().unwrap(),
            kind: auden_core::business::BusinessType::Licensed,
            address: String::new(),
            phone: String::new(),
            email: String::new(),
            start_year: None,
            active: true,
            vat_status: auden_core::business::VatStatus::Liable,
        };
        for search in ["", " אלון ", "51345"] {
            assert!(matches(&business, search), "{search}");
        }
        assert!(!matches(&business, "לוי"));
    }
}
