//! The first screen: every registered business (רשימת עוסקים) as a card. Entering one opens its
//! workspace; `businesses` holds the dialogs that add, edit and delete one.

use std::path::{Path, PathBuf};

use auden_core::business::{Business, BusinessNumber};
use auden_store::BusinessDb;
use chrono::NaiveDate;
use gpui::{
    Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    SharedString, Stateful, Window, div, prelude::*, px,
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
    /// One per business of `list`: its enter button.
    entries: Vec<FocusHandle>,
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
        self.landing = true;
        cx.notify();
    }

    pub fn take_land(&mut self, cx: &gpui::App) -> Option<FocusHandle> {
        let free = self.form.is_none() && self.deletion.is_none() && !self.is_empty();
        (std::mem::take(&mut self.landing) && free).then(|| self.search.focus_handle(cx))
    }

    /// The businesses the search shows, by their place in the list.
    fn found(&self, cx: &gpui::App) -> Vec<usize> {
        let search = self.search.read(cx).text();
        let all = self.taken().iter().enumerate();
        all.filter(|(_, b)| matches(b, search))
            .map(|(i, _)| i)
            .collect()
    }

    /// Down and Up walk the cards from the search box; Enter there opens the first one.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.found(cx);
        let search = self.search.focus_handle(cx);
        let shown: Vec<FocusHandle> = found
            .iter()
            .filter_map(|&i| self.entries.get(i).cloned())
            .collect();
        let taken = match doc_new::form_key(event, cx) {
            Some(FormKey::Next) if search.is_focused(window) => {
                if let Some(business) = found.first().and_then(|&i| self.taken().get(i)) {
                    cx.emit(Event::Selected(business.number.as_str().to_owned()));
                }
                true
            }
            Some(FormKey::Up) => doc_new::walk_offers(&search, &shown, false, window, cx),
            Some(FormKey::Down) => doc_new::walk_offers(&search, &shown, true, window, cx),
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub fn escape(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if doc_new::is_escape(event) && !self.search.read(cx).text().is_empty() {
            self.search.update(cx, |f, cx| f.set("", cx));
            doc_new::focus_on(&self.search.focus_handle(cx), window, cx);
            cx.stop_propagation();
        }
    }

    pub fn find(&self, number: &str) -> Option<&Business> {
        self.taken().iter().find(|b| b.number.as_str() == number)
    }

    /// There is nothing to show yet, so the empty state holds the screen's one action.
    pub fn is_empty(&self) -> bool {
        self.list.as_ref().is_ok_and(|list| list.is_empty())
    }

    /// The screen's one filled button.
    pub fn add_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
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
            let empty = kit::empty_state(
                Icon::Server,
                t("עדיין אין עוסקים רשומים"),
                Some(self.add_button(cx)),
            );
            return page.child(empty);
        }
        while self.entries.len() < self.taken().len() {
            self.entries
                .push(cx.focus_handle().tab_index(0).tab_stop(true));
        }
        let search = kit::setting(t("חיפוש"))
            .sub(t("לפי שם העסק או מספרו"))
            .card(div().w(px(260.)).child(self.search.clone()));
        let text = self.search.read(cx).text().to_owned();
        let cards: Vec<_> = self
            .taken()
            .iter()
            .zip(&self.figures)
            .enumerate()
            .filter(|(_, (business, _))| matches(business, &text))
            .map(|(i, (business, figures))| {
                let refused = self.refusal(&business.number, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(th::S_4))
                    .children(refused)
                    .child(card(i, business, figures.as_ref(), &self.entries[i], cx))
            })
            .collect();
        let found = if cards.is_empty() {
            let clear = kit::clear_filter("launcher-clear").on_click(
                cx.listener(|this, _, _, cx| this.search.update(cx, |f, cx| f.set("", cx))),
            );
            kit::no_results(t("אין עוסק שמתאים לחיפוש"), clear)
        } else {
            div().flex().flex_col().gap(px(th::S_8)).children(cards)
        };
        let keys = "Enter כניסה לראשון, חצים בין העסקים, Esc ניקוי החיפוש";
        page.child(search).child(found).child(kit::note(t(keys)))
    }
}

/// A click anywhere on the card enters; the button is the keyboard's way in.
fn card(
    i: usize,
    business: &Business,
    figures: Option<&Figures>,
    focus: &FocusHandle,
    cx: &mut Context<Launcher>,
) -> Stateful<Div> {
    let number = business.number.as_str().to_owned();
    let about = format!("{} · {}", business.kind.label(), ltr(&number));
    let figures = figures.map(|f| {
        let count = match f.open_documents {
            0 => "אין מסמכים פתוחים".to_owned(),
            1 => "מסמך פתוח אחד".to_owned(),
            n => format!("{n} מסמכים פתוחים"),
        };
        let balance = format!("יתרה פתוחה {}", ltr(ils(f.balance)));
        kit::col()
            .flex_none()
            .child(kit::para(t(&balance)).text_color(th::ink()))
            .child(kit::small(t(&count)))
    });
    let state = (!business.active).then(|| kit::status(t("לא פעיל"), Tone::Neutral));
    let enter = {
        let number = number.clone();
        kit::button(("enter-business", i), t("כניסה"), Variant::Standard)
            .track_focus(focus)
            .on_click(cx.listener(move |_, _, _, cx| {
                // The card under the button would enter a second time.
                cx.stop_propagation();
                cx.emit(Event::Selected(number.clone()));
            }))
    };
    let menu = div()
        .id(("business-menu", i))
        // The card under the menu must not be entered.
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(more(&business.number, cx));
    kit::row()
        .id(("business", i))
        .items_center()
        .gap(px(th::S_20))
        .p(px(th::S_16))
        .rounded(px(th::R_POP))
        .bg(th::surface())
        .border_1()
        .border_color(th::line())
        .shadow(th::lift())
        .cursor_pointer()
        .hover(kit::hover_card)
        .active(kit::press_box)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Event::Selected(number.clone()))))
        .child(
            kit::col()
                .flex_1()
                .min_w(px(0.))
                .gap(px(th::S_4))
                .child(
                    kit::fill(
                        kit::strong(t(&business.name))
                            .text_size(px(th::FS_20))
                            .font_weight(FontWeight::BOLD),
                    )
                    .truncate(),
                )
                .child(kit::fill(kit::small(t(&about)))),
        )
        .children(state)
        .children(figures)
        .child(enter)
        .child(menu)
}

/// The id of a card's "…" menu.
pub(crate) fn menu_id(number: &BusinessNumber) -> SharedString {
    format!("business-more-{number}").into()
}

fn more(number: &BusinessNumber, cx: &mut Context<Launcher>) -> Div {
    let items = vec![
        MenuItem::new(t("עריכת פרטים")),
        MenuItem::new(t("מחיקה")).danger(),
    ];
    let (view, chosen) = (cx.entity(), number.clone());
    kit::more(menu_id(number), items, move |i, window, cx| {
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
