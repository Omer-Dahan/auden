//! The ledger page (כרטסת): the movements of one account over a period, from its opening balance
//! to its closing one, each line leading to its journal entry.

use std::collections::HashMap;
use std::path::PathBuf;

use auden_core::report::{Ledger as Card, LedgerLine, Period, balance_side, contra_accounts};
use auden_core::{account::Side, journal::JournalEntry};
use auden_store::{BookDb, JournalFilter, ReportPeriod};
use chrono::{Datelike, NaiveDate};
use gpui::{
    AnyElement, Context, Div, Entity, EventEmitter, Focusable, KeyDownEvent, Window, div,
    prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::{day, ils, parse_day};
use crate::field::{AccountPicker, Field, Picked};
use crate::kit::{self, Icon, Progress, RowNav, Tone, Variant, ltr, t};
use crate::print_action;
use crate::reports::{CSV, export_dir, open_book, period_text, write_text};
use crate::theme as th;

/// The most lines the table draws: the latest ones.
const SHOWN: usize = 200;

const KEYS: &str = "F11 לבחירת חשבון, חצים בין השורות, Enter לפקודה, Ctrl+Enter לייצוא CSV";

/// What the page asks of the shell.
#[derive(Debug, Clone, Copy)]
pub enum Event {
    /// Show this journal entry.
    Entry(i64),
    /// Show the journal, where an entry still waits to be saved.
    Journal,
}

struct Loaded {
    period: Period,
    card: Card,
    /// The other side of each entry, by entry id.
    contra: HashMap<i64, JournalEntry>,
}

pub struct Ledger {
    db: PathBuf,
    book: Option<String>,
    accounts: Vec<(u32, String)>,
    account: Option<u32>,
    picker: Entity<AccountPicker>,
    from: Entity<Field>,
    to: Entity<Field>,
    /// The dates the data below was read for, as typed.
    shown: (String, String),
    data: Option<Result<Loaded, String>>,
    /// Its ids are places in the card's lines: one entry may have two lines of an account.
    nav: RowNav,
    /// The row an entry was last opened from, and whether the focus goes back to it.
    opened: Option<i64>,
    returning: bool,
    /// The journal holds an unsaved entry, so the one asked for was not opened.
    busy: bool,
    exported: Option<Progress>,
    printed: Option<Progress>,
}

impl EventEmitter<Event> for Ledger {}

fn read(book: &BookDb, account: u32, period: Period) -> Result<Loaded, String> {
    let text = |e: auden_store::StoreError| e.to_string();
    let card = book.ledger(account, period).map_err(text)?;
    let filter = JournalFilter {
        from: Some(period.from()),
        to: Some(period.to()),
        account: Some(account),
        ..Default::default()
    };
    let contra = book
        .find_entries(&filter)
        .map_err(text)?
        .into_iter()
        .map(|found| (found.id, found.entry))
        .collect();
    Ok(Loaded {
        period,
        card,
        contra,
    })
}

/// A balance with its side in words.
fn balance_text(balance: i64) -> String {
    let amount = ltr(ils(balance.saturating_abs()));
    match balance_side(balance) {
        Some(side) => format!("{amount} {}", side.label()),
        None => amount,
    }
}

/// The debit and credit sums of every line.
fn sums(lines: &[LedgerLine]) -> (i64, i64) {
    let of = |side: Side| {
        let amounts = lines.iter().filter(|l| l.side == side).map(|l| l.amount);
        amounts.fold(0_i64, i64::saturating_add)
    };
    (of(Side::Debit), of(Side::Credit))
}

impl Ledger {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let mut date_field = || {
            let field = cx.new(|cx| Field::new(true, cx));
            cx.observe(&field, |this: &mut Self, _, cx| {
                if this.typed(cx) != this.shown {
                    this.nav = RowNav::default();
                    this.reload(cx);
                }
            })
            .detach();
            field
        };
        let (from, to) = (date_field(), date_field());
        let picker = cx.new(|cx| AccountPicker::new("בחירת חשבון", cx));
        cx.subscribe(&picker, |this, _, &Picked(code), cx| this.select(code, cx))
            .detach();
        let mut this = Ledger {
            db,
            book: None,
            accounts: Vec::new(),
            account: None,
            picker,
            from,
            to,
            shown: Default::default(),
            data: None,
            nav: RowNav::default(),
            opened: None,
            returning: false,
            busy: false,
            exported: None,
            printed: None,
        };
        this.open_book(book, cx);
        this
    }

    /// Another business: no account, and the year so far.
    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.account = None;
        self.nav = RowNav::default();
        self.opened = None;
        self.returning = false;
        let today = chrono::Local::now().date_naive();
        let new_year = today.with_ordinal(1).unwrap_or(today);
        self.from.update(cx, |f, cx| f.set(&day(new_year), cx));
        self.to.update(cx, |f, cx| f.set(&day(today), cx));
        self.visit(cx);
    }

    /// The book may have changed since the last visit.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.busy = false;
        self.reload(cx);
    }

    fn open(&self) -> Result<BookDb, String> {
        let book = self.book.as_deref().ok_or_else(String::new)?;
        open_book(&self.db, book).map_err(|e| e.to_string())
    }

    fn typed(&self, cx: &gpui::App) -> (String, String) {
        let text = |field: &Entity<Field>| field.read(cx).text().to_owned();
        (text(&self.from), text(&self.to))
    }

    fn period(&self) -> Result<Period, String> {
        let date = |text: &str| parse_day(text)?.ok_or_else(|| "יש למלא את התאריך".to_owned());
        let (from, to): (NaiveDate, NaiveDate) = (date(&self.shown.0)?, date(&self.shown.1)?);
        Period::new(from, to).map_err(|e| e.to_string())
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.shown = self.typed(cx);
        self.exported = None;
        self.printed = None;
        let listed = self
            .open()
            .and_then(|book| book.list_accounts().map_err(|e| e.to_string()));
        let failed = self.book.is_some().then(|| listed.as_ref().err().cloned());
        self.accounts = listed
            .unwrap_or_default()
            .into_iter()
            .map(|a| (a.code, a.name))
            .collect();
        // A date that cannot be read leaves nothing to show; the period row says why.
        self.data = match (failed.flatten(), self.account, self.period()) {
            (Some(e), ..) => Some(Err(e)),
            (None, Some(account), Ok(period)) => {
                Some(self.open().and_then(|book| read(&book, account, period)))
            }
            _ => None,
        };
        let (accounts, account) = (self.accounts.clone(), self.account);
        self.picker
            .update(cx, |picker, cx| picker.show(accounts, account, cx));
        cx.notify();
    }

    fn select(&mut self, account: Option<u32>, cx: &mut Context<Self>) {
        self.account = account;
        self.nav = RowNav::default();
        self.busy = false;
        self.reload(cx);
    }

    /// The account `by` places from the chosen one.
    fn neighbour(&self, by: isize) -> Option<u32> {
        let at = self
            .accounts
            .iter()
            .position(|a| Some(a.0) == self.account)?;
        let to = at.checked_add_signed(by)?;
        self.accounts.get(to).map(|a| a.0)
    }

    fn open_entry(&mut self, row: i64, cx: &mut Context<Self>) {
        kit::close_menu();
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let line = usize::try_from(row)
            .ok()
            .and_then(|at| data.card.lines.get(at));
        if let Some(id) = line.and_then(|line| line.entry_id) {
            self.opened = Some(row);
            cx.emit(Event::Entry(id));
        }
    }

    /// Back from the entry: the focus goes to the row it was opened from.
    pub fn come_back(&mut self) {
        self.returning = true;
    }

    pub fn refuse(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
    }

    /// Puts the focus back on the opened row, once after `come_back`.
    pub fn land(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.returning) {
            return;
        }
        if let Some(row) = self.opened {
            // After the frame: by then the rows are drawn.
            cx.defer_in(window, move |this, window, cx| {
                this.nav.focus(row, window, cx)
            });
        }
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let (Some(book), Some(account), Some(Ok(data))) = (&self.book, self.account, &self.data)
        else {
            return;
        };
        let period = data.period;
        let name = format!(
            "{book}-ledger-{account}-{}_{}.csv",
            period.from(),
            period.to()
        );
        let (dir, db, book) = (export_dir(&self.db), self.db.clone(), book.clone());
        let job = move || {
            let csv = open_book(&db, &book)
                .and_then(|book| book.ledger_csv(account, period))
                .map_err(|e| e.to_string())?;
            write_text(&dir, &name, &csv)
                .map(|path| path.display().to_string())
                .map_err(|e| e.to_string())
        };
        kit::in_background(self, job, |view| &mut view.exported, cx);
    }

    /// Saves the ledger as printable sheets in a folder the user picks.
    fn print(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let (Some(book), Some(account), Some(Ok(data))) = (&self.book, self.account, &self.data)
        else {
            return;
        };
        let (db, book, period) = (self.db.clone(), book.clone(), data.period);
        let job = move |folder: PathBuf| {
            open_book(&db, &book)?.export_ledger_print(account, period, &folder)
        };
        print_action::save_with(job, |view: &mut Self| &mut view.printed, cx);
    }

    /// F11 opens the account list, Ctrl+Enter writes the CSV file, Enter goes from one date to
    /// the next.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let taken = if key.key == "f11" && !key.modifiers.modified() {
            self.picker.update(cx, |picker, cx| picker.open(window, cx));
            true
        } else {
            match doc_new::form_key(event, cx) {
                Some(FormKey::Save) => {
                    self.export(cx);
                    true
                }
                Some(FormKey::Next) => {
                    let boxes = [self.from.focus_handle(cx), self.to.focus_handle(cx)];
                    doc_new::walk_boxes(&boxes, window, cx)
                }
                _ => false,
            }
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    /// `AUDEN_DIALOG=empty|account|drafts|account-export`: an account with no movements, the
    /// bank account, one a draft touches, and the bank account's CSV file written.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        const BANK: u32 = 1020;
        let Ok(book) = self.open() else {
            return;
        };
        let account = match step {
            "account" | "account-export" => Some(BANK),
            "drafts" => book
                .find_entries(&JournalFilter::default())
                .unwrap_or_default()
                .into_iter()
                .find(|f| f.entry.status == auden_core::journal::EntryStatus::Draft)
                .and_then(|f| f.entry.lines.first().map(|l| l.account)),
            "empty" => {
                let used: Vec<u32> = book
                    .find_entries(&JournalFilter::default())
                    .unwrap_or_default()
                    .iter()
                    .flat_map(|f| f.entry.lines.iter().map(|l| l.account))
                    .collect();
                let free = self.accounts.iter().find(|a| !used.contains(&a.0));
                free.map(|a| a.0)
            }
            _ => return,
        };
        self.select(account, cx);
        if step == "account-export" {
            self.export(cx);
        }
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            return div().child(kit::no_business(Icon::Book, "הכרטסת נפתחת אחרי בחירת עסק"));
        }
        let page = kit::groups().child(self.controls(cx));
        let page = match &self.data {
            None if self.account.is_none() => page.child(kit::empty_state(
                Icon::Book,
                t("בוחרים חשבון כדי לראות את הכרטסת"),
                None,
            )),
            None => page,
            Some(Err(e)) => page.child(kit::banner(
                Tone::Bad,
                t("אי אפשר להציג את הכרטסת"),
                Some(t(e)),
            )),
            Some(Ok(data)) => {
                let busy = self.busy.then(|| self.busy_banner(cx));
                page.children(busy).child(self.card(data, cx))
            }
        };
        page.child(kit::note(t(KEYS)))
    }

    fn busy_banner(&self, cx: &mut Context<Self>) -> Div {
        let go = kit::button("ledger-to-journal", t("מעבר לפקודה"), Variant::Standard)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Journal)));
        let what = "כדי לצפות בפקודה אחרת צריך קודם לשמור אותה או לצאת ממנה";
        div()
            .flex()
            .flex_col()
            .gap(px(th::S_8))
            .child(kit::banner(
                Tone::Warn,
                t("ביומן יש פקודה שעוד לא נשמרה"),
                Some(t(what)),
            ))
            .child(kit::row().child(go))
    }

    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let step = |id: &'static str, label: &str, to: Option<u32>, cx: &mut Context<Self>| {
            let button = match to {
                Some(code) => kit::button(id, t(label), Variant::Standard)
                    .on_click(cx.listener(move |this, _, _, cx| this.select(Some(code), cx))),
                None => kit::disabled_button(id, t(label)),
            };
            // Level with the fields, which carry a label above them.
            div().self_end().child(button)
        };
        let dated = |label: &str, field: &Entity<Field>| {
            kit::labelled(label, div().w(px(140.)).child(field.clone()))
        };
        let row = kit::filter_bar()
            .child(kit::labelled("חשבון", div().child(self.picker.clone())))
            .child(dated("מתאריך", &self.from))
            .child(dated("עד תאריך", &self.to))
            .child(step("ledger-previous", "הקודם", self.neighbour(-1), cx))
            .child(step("ledger-next", "הבא", self.neighbour(1), cx));
        let date_error = self.period().err();
        kit::card()
            .child(row)
            .children(date_error.map(|e| kit::small(t(&e)).text_color(th::danger())))
    }

    fn name(&self, code: u32) -> String {
        let name = self.accounts.iter().find(|a| a.0 == code);
        let name = name.map_or("", |a| a.1.as_str());
        format!("{} {name}", ltr(code.to_string()))
    }

    /// The title, the table, what it leaves out, and the export.
    fn card(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let Some(account) = self.account else {
            return div();
        };
        let card = &data.card;
        let period = period_text(ReportPeriod::Range(data.period));
        let title = kit::col()
            .gap(px(th::S_4))
            .child(kit::heading(t(&self.name(account))).text_size(px(th::FS_20)))
            .child(kit::small(t(&period)));
        let drafts = (card.drafts > 0).then(|| {
            let text = match card.drafts {
                1 => "טיוטה אחת לא נכללת".to_owned(),
                n => format!("{} טיוטות לא נכללות", ltr(n.to_string())),
            };
            kit::row().child(kit::status(t(&text), Tone::Warn))
        });
        // A plain column: `kit::col` would shrink the table to its content.
        let page = div()
            .flex()
            .flex_col()
            .gap(px(th::S_12))
            .child(title)
            .children(drafts);
        if card.lines.is_empty() {
            let why = format!("אין תנועות בתקופה. היתרה: {}", balance_text(card.closing));
            return page.child(kit::empty_state(Icon::Book, t(&why), None));
        }
        let hidden = card.lines.len().saturating_sub(SHOWN);
        let more = (hidden > 0).then(|| {
            kit::note(t(&format!(
                "{} שורות קודמות לא מוצגות. הסיכומים כוללים אותן, וקובץ ה-CSV מכיל את כולן",
                ltr(hidden.to_string())
            )))
        });
        let csv = kit::button("ledger-export", t("ייצוא CSV"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.export(cx)));
        let print = kit::button("ledger-print", t("הדפסה"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.print(cx)));
        let state = self.exported.as_ref().map(|s| kit::progress(s, &CSV));
        let printed = self.printed.as_ref().map(print_action::banner);
        page.child(self.table(data, account, hidden, cx))
            .children(more)
            .child(kit::filter_bar().child(print).child(csv))
            .children(state)
            .children(printed)
    }

    fn table(&self, data: &Loaded, account: u32, hidden: usize, cx: &mut Context<Self>) -> Div {
        let card = &data.card;
        let text = |value: &str| div().child(t(value)).into_any_element();
        let blank = || div().into_any_element();
        let balance = |value: i64| text(&balance_text(value));
        let summary = |label: &str, debit: AnyElement, credit: AnyElement, value: i64| {
            vec![
                blank(),
                blank(),
                kit::strong(t(label)).into_any_element(),
                blank(),
                debit,
                credit,
                kit::strong(t(&balance_text(value))).into_any_element(),
                blank(),
            ]
        };
        let before = match hidden.checked_sub(1) {
            Some(last) => summary("יתרה מועברת", blank(), blank(), card.lines[last].balance),
            None => summary("יתרת פתיחה", blank(), blank(), card.opening),
        };
        let (debit, credit) = sums(&card.lines);
        let after = summary(
            "סה\"כ ויתרת סגירה",
            kit::money(debit).into_any_element(),
            kit::money(credit).into_any_element(),
            card.closing,
        );
        let ids: Vec<i64> = (0..).take(card.lines.len()).skip(hidden).collect();
        let rows = self
            .nav
            .rows(&ids, cx)
            .into_iter()
            .zip(&card.lines[hidden..])
            .map(|(nav, line)| {
                let id = nav.id();
                let contra = line
                    .entry_id
                    .and_then(|entry| data.contra.get(&entry))
                    .map(|entry| contra_accounts(entry, line.side, account))
                    .unwrap_or_default();
                let contra = match contra[..] {
                    [] => String::new(),
                    [one] => self.name(one),
                    _ => "כמה חשבונות".to_owned(),
                };
                let amount = |side: Side| match line.side == side {
                    true => kit::money(line.amount).into_any_element(),
                    false => blank(),
                };
                let view = kit::button(("ledger-view", id as u64), t("צפייה"), Variant::Subtle)
                    .tab_stop(nav.is_current())
                    .on_click(cx.listener(move |this, _, _, cx| this.open_entry(id, cx)));
                let reference = format!("{} ({})", line.reference, ltr(line.number.to_string()));
                let cells = vec![
                    kit::date(line.date).into_any_element(),
                    text(&reference),
                    text(&line.description),
                    text(&contra),
                    amount(Side::Debit),
                    amount(Side::Credit),
                    balance(line.balance),
                    view.into_any_element(),
                ];
                (nav, cells)
            })
            .collect();
        let mut headers = [
            "תאריך",
            "אסמכתא",
            "תיאור",
            "חשבון נגדי",
            "חובה",
            "זכות",
            "יתרה",
        ]
        .map(t)
        .to_vec();
        headers.push("".into());
        let view = cx.entity();
        kit::table_framed(
            headers,
            &[1.1, 1.3, 2.2, 1.4, 1.1, 1.1, 1.5, 0.8],
            &[0, 4, 5, 6],
            before,
            rows,
            after,
            move |id, _, cx| view.update(cx, |this, cx| this.open_entry(id, cx)),
        )
        .font_features(th::tabular())
    }
}

#[cfg(test)]
impl Ledger {
    pub fn cover_the_demo(&mut self, cx: &mut Context<Self>) {
        self.from.update(cx, |f, cx| f.set("01/01/2025", cx));
        self.to.update(cx, |f, cx| f.set("31/12/2027", cx));
    }

    /// The chosen account and the row in focus.
    pub fn state(&self, window: &Window) -> (Option<u32>, Option<i64>) {
        (self.account, self.nav.focused(window))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_balance_says_its_side_and_the_counter_account_is_the_other_one() {
        assert!(balance_text(500).ends_with(Side::Debit.label()));
        assert!(balance_text(-500).ends_with(Side::Credit.label()));
        assert_eq!(balance_text(0), ltr(ils(0)));

        let dir = tempfile::tempdir().unwrap();
        let today = chrono::Local::now().date_naive();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let book = open_book(&source.db, &source.book.unwrap()).unwrap();
        let from = today - chrono::Days::new(400);
        let data = read(&book, 1020, Period::new(from, today).unwrap()).unwrap();
        assert!(!data.card.lines.is_empty());
        for line in &data.card.lines {
            let entry = &data.contra[&line.entry_id.unwrap()];
            let contra = contra_accounts(entry, line.side, 1020);
            assert!(!contra.is_empty() && !contra.contains(&1020));
        }
        let (debit, credit) = sums(&data.card.lines);
        assert_eq!(data.card.opening + debit - credit, data.card.closing);
    }
}
