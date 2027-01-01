//! The bank page (בנק): the statement of one bank account beside its ledger balance, matching a
//! statement row to the book, and the reconciliation report.

use std::collections::HashSet;
use std::path::PathBuf;

use auden_core::account::{Account, AccountType, Side};
use auden_core::bank::StatementEntry;
use auden_core::bank_recon::{BookLine, BookLineId, DEFAULT_WINDOW_DAYS, Reconciliation};
use auden_core::business::BusinessType;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_store::{
    BankAccount, BankAccountCard, BankMatch, BankProposal, BookDb, BusinessDb, ReportTable,
    StatementRow,
};
use chrono::{Datelike, NaiveDate};
use gpui::{
    Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Stateful, Window,
    div, prelude::*, px,
};

use crate::bank_ai::{self, BankAi};
use crate::card_match::report_text;
use crate::doc_new::{self, FormKey};
use crate::documents::{day, ils, parse_day};
use crate::field::{AccountPicker, Field, Picked};
use crate::journal;
use crate::kit::{self, Icon, MenuItem, Progress, RowNav, Tone, Variant, ltr, t};
use crate::reports::{CSV, export_dir, figure_columns, open_book, write_csv};
use crate::theme as th;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Statement,
    Matched,
    Report,
}

impl Tab {
    const ALL: [Self; 3] = [Self::Statement, Self::Matched, Self::Report];

    fn name(self) -> &'static str {
        match self {
            Self::Statement => "דף בנק",
            Self::Matched => "התאמות שנרשמו",
            Self::Report => "דוח התאמה",
        }
    }
}

/// What is open above the table, for one statement row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Match(i64),
    Entry(i64),
    Undo(i64),
}

/// The state of a row, always said in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowStatus {
    Open,
    Proposed,
    Matched,
}

impl RowStatus {
    fn of(row: &StatementRow, proposed: &HashSet<i64>) -> Self {
        match (row.matched, proposed.contains(&row.id)) {
            (true, _) => Self::Matched,
            (false, true) => Self::Proposed,
            (false, false) => Self::Open,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Open => "פתוחה",
            Self::Proposed => "יש הצעה",
            Self::Matched => "מותאמת",
        }
    }

    fn tone(self) -> Tone {
        match self {
            Self::Open => Tone::Warn,
            Self::Proposed => Tone::Neutral,
            Self::Matched => Tone::Ok,
        }
    }
}

/// The signed amount of a row: positive is money into the account.
fn signed(row: &StatementRow) -> i64 {
    row.credit.saturating_sub(row.debit)
}

/// What the book holds for one account and period.
struct Loaded {
    /// Rows of the period, oldest first.
    rows: Vec<StatementRow>,
    /// Whether the account has any statement row, in any period.
    any_rows: bool,
    /// The state as of the end of the period.
    state: Reconciliation,
    /// Every open book line, whatever its date: the candidates of a match.
    open_book: Vec<BookLine>,
    matches: Vec<BankMatch>,
    /// The pairs of the period that need no choice, in the order of the rows.
    proposals: Vec<BankProposal>,
    proposed: HashSet<i64>,
    report: ReportTable,
}

fn read(
    book: &BookDb,
    card: &BankAccountCard,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Loaded, String> {
    let text = |e: auden_store::StoreError| e.to_string();
    let account = card.account;
    let first = NaiveDate::from_ymd_opt(1, 1, 1).unwrap_or_default();
    let last = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap_or_default();
    let rows = book.bank_page(account, from, to).map_err(text)?;
    let any_rows = !book
        .bank_page(account, first, last)
        .map_err(text)?
        .is_empty();
    let matches = book.bank_matches().map_err(text)?;
    let mut open_book = book
        .bank_reconciliation(account, last)
        .map_err(text)?
        .unmatched_book;
    open_book.retain(|line| !matches.iter().any(|m| m.book_line == line.id));
    let mut proposals = book
        .bank_proposals(account, DEFAULT_WINDOW_DAYS)
        .map_err(text)?;
    let place = |id: i64| rows.iter().position(|r| r.id == id);
    proposals.retain(|p| place(p.statement_row).is_some());
    proposals.sort_by_key(|p| place(p.statement_row));
    let proposed = proposals.iter().map(|p| p.statement_row).collect();
    Ok(Loaded {
        rows,
        any_rows,
        state: book.bank_reconciliation(account, to).map_err(text)?,
        open_book,
        matches,
        proposals,
        proposed,
        report: book.bank_recon_table(account, to).map_err(text)?,
    })
}

pub(crate) fn account_label(card: &BankAccountCard) -> String {
    let a = card.account;
    let name = [card.nickname.as_str(), card.bank_name.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let number = ltr(format!("{}-{}", a.branch, a.number));
    let mut label = format!("{name} {number} (כרטיס {})", ltr(card.ledger.to_string()));
    if !card.active {
        label.push_str(" · לא פעיל");
    }
    label
}

/// What the page asks of the shell.
#[derive(Debug, Clone, Copy)]
pub enum Event {
    /// Take a statement file into this account.
    Import(BankAccount),
    /// Open the assistant's settings.
    AiSettings,
}

pub struct Banking {
    db: PathBuf,
    book: Option<String>,
    /// A single-entry business has no ledger: no balances and no entry from a row.
    single_entry: bool,
    accounts: Vec<BankAccountCard>,
    selected: usize,
    from: Entity<Field>,
    to: Entity<Field>,
    /// The dates the data below was read for, as typed.
    shown: (String, String),
    data: Option<Result<Loaded, String>>,
    tab: Tab,
    panel: Option<Panel>,
    contra: Entity<AccountPicker>,
    contra_code: Option<u32>,
    description: Entity<Field>,
    /// Why a match is undone.
    reason: Entity<Field>,
    nav: RowNav,
    proposal_nav: RowNav,
    /// The book lines offered in the match panel, by their place in the list.
    candidate_nav: RowNav,
    /// Where the match panel puts the focus when it has no line to offer.
    close_focus: FocusHandle,
    failed: Option<(&'static str, String)>,
    done: Option<String>,
    exported: Option<Progress>,
    /// The search for matches the rules do not close.
    ai: Entity<BankAi>,
}

const KEYS: &str = "חצים בין השורות, Enter לאישור הצעה או לפעולה על השורה, \
                    Ctrl+Enter לשמירה בחלונית, Esc לסגירתה. בחיפוש התאמות: רווח לסימון, Ctrl+Enter לאישור, \
                    Esc לעצירה";

impl EventEmitter<Event> for Banking {}

impl Banking {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let today = chrono::Local::now().date_naive();
        let new_year = today.with_ordinal(1).unwrap_or(today);
        let mut date_field = |date: NaiveDate| {
            let field = cx.new(|cx| Field::new(true, cx));
            field.update(cx, |f, cx| f.set(&day(date), cx));
            cx.observe(&field, |this: &mut Self, _, cx| {
                if this.typed(cx) != this.shown {
                    this.forget();
                    this.reload(cx);
                }
            })
            .detach();
            field
        };
        let (from, to) = (date_field(new_year), date_field(today));
        let contra = cx.new(|cx| AccountPicker::new("בחירת חשבון נגדי", cx));
        cx.subscribe(&contra, |this, _, &Picked(code), cx| {
            this.contra_code = code;
            this.failed = None;
            this.show_contra(cx);
            cx.notify();
        })
        .detach();
        let description = cx.new(|cx| Field::new(false, cx));
        cx.observe(&description, |_, _, cx| cx.notify()).detach();
        let reason = cx.new(|cx| Field::new(false, cx));
        cx.observe(&reason, |_, _, cx| cx.notify()).detach();
        let ai = cx.new(|cx| BankAi::new(db.clone(), book.clone(), cx));
        cx.observe(&ai, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&ai, |this, _, event: &bank_ai::Event, cx| match event {
            bank_ai::Event::Saved => this.reload(cx),
            bank_ai::Event::Settings => cx.emit(Event::AiSettings),
        })
        .detach();
        let mut this = Banking {
            db,
            book,
            single_entry: false,
            accounts: Vec::new(),
            selected: 0,
            from,
            to,
            shown: Default::default(),
            data: None,
            tab: Tab::Statement,
            panel: None,
            contra,
            contra_code: None,
            description,
            reason,
            nav: RowNav::default(),
            proposal_nav: RowNav::default(),
            candidate_nav: RowNav::default(),
            close_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            failed: None,
            done: None,
            exported: None,
            ai,
        };
        this.reload(cx);
        this
    }

    fn open(&self) -> Result<BookDb, String> {
        let book = self.book.as_deref().ok_or_else(String::new)?;
        open_book(&self.db, book).map_err(|e| e.to_string())
    }

    fn typed(&self, cx: &gpui::App) -> (String, String) {
        let text = |field: &Entity<Field>| field.read(cx).text().to_owned();
        (text(&self.from), text(&self.to))
    }

    fn card(&self) -> Option<&BankAccountCard> {
        self.accounts.get(self.selected)
    }

    /// Drops what belongs to what was on screen.
    fn forget(&mut self) {
        self.panel = None;
        self.failed = None;
        self.done = None;
        self.exported = None;
    }

    /// The dates as typed, or what is wrong with them.
    fn period(&self) -> Result<(NaiveDate, NaiveDate), String> {
        let date = |text: &str| parse_day(text)?.ok_or_else(|| "יש למלא את התאריך".to_owned());
        Ok((date(&self.shown.0)?, date(&self.shown.1)?))
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.shown = self.typed(cx);
        self.single_entry = self.book.as_deref().is_some_and(|number| {
            BusinessDb::open(&self.db)
                .and_then(|db| db.list_businesses())
                .unwrap_or_default()
                .iter()
                .any(|b| b.number.to_string() == number && b.kind != BusinessType::Company)
        });
        let listed = self
            .open()
            .and_then(|book| book.list_bank_accounts().map_err(|e| e.to_string()));
        let failed = listed.as_ref().err().cloned();
        self.accounts = listed.unwrap_or_default();
        self.selected = self.selected.min(self.accounts.len().saturating_sub(1));
        // A date that cannot be read leaves nothing to show; the period row says why.
        self.data = match (failed, self.card(), self.period()) {
            (Some(e), ..) => Some(Err(e)),
            (None, Some(card), Ok((from, to))) => {
                Some(self.open().and_then(|book| read(&book, card, from, to)))
            }
            _ => None,
        };
        self.show_contra(cx);
        cx.notify();
    }

    /// Offers every account but the bank's own as the other side of an entry.
    fn show_contra(&mut self, cx: &mut Context<Self>) {
        let own = self.card().map(|card| card.ledger);
        let accounts = self
            .open()
            .and_then(|book| book.list_accounts().map_err(|e| e.to_string()))
            .unwrap_or_default()
            .into_iter()
            // Income and expense are the usual other side of a bank row, so nothing is left out.
            .filter(|a| Some(a.code) != own)
            .map(|a| (a.code, a.name))
            .collect();
        let code = self.contra_code;
        self.contra
            .update(cx, |picker, cx| picker.show(accounts, code, cx));
    }

    /// The book may have changed since the last visit.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.forget();
        self.reload(cx);
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.selected = 0;
        self.contra_code = None;
        self.tab = Tab::Statement;
        self.nav = RowNav::default();
        self.reason.update(cx, |f, cx| f.set("", cx));
        let book = self.book.clone();
        self.ai.update(cx, |ai, cx| ai.open_book(book, cx));
        self.visit(cx);
    }

    pub fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        kit::close_menu();
        self.tab = tab;
        self.forget();
        cx.notify();
    }

    fn select_account(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.contra_code = None;
        self.forget();
        self.ai.update(cx, |ai, cx| ai.close(cx));
        self.reload(cx);
    }

    /// Where the focus goes after a run.
    pub fn take_land(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ai.update(cx, |ai, cx| ai.take_land(window, cx));
    }

    /// The window is closing: a run is cancelled and what it showed is dropped.
    pub fn cancel_search(&mut self, cx: &mut Context<Self>) {
        self.ai.update(cx, |ai, cx| ai.close(cx));
    }

    fn row(&self, id: i64) -> Option<&StatementRow> {
        match &self.data {
            Some(Ok(data)) => data.rows.iter().find(|r| r.id == id),
            _ => None,
        }
    }

    fn open_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        self.forget();
        self.panel = Some(panel);
        match panel {
            Panel::Entry(id) => {
                self.contra_code = None;
                let text = self
                    .row(id)
                    .map_or_else(String::new, |r| r.description.clone());
                self.description.update(cx, |f, cx| f.set(&text, cx));
                self.show_contra(cx);
            }
            Panel::Undo(_) => self.reason.update(cx, |f, cx| f.set("", cx)),
            Panel::Match(_) => {}
        }
        cx.notify();
        // After the menu it may have been picked from has let go of the focus.
        cx.defer_in(window, |this, window, cx| this.enter_panel(window, cx));
    }

    /// The focus goes to the first thing the open panel asks for.
    fn enter_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.panel {
            Some(Panel::Match(id)) => {
                if self.candidate_lines(id).is_empty() {
                    doc_new::focus_on(&self.close_focus, window, cx);
                } else {
                    self.candidate_nav.focus(0, window, cx);
                }
            }
            Some(Panel::Entry(_)) => {
                doc_new::focus_on(&self.contra.focus_handle(cx), window, cx);
            }
            Some(Panel::Undo(_)) => {
                doc_new::focus_on(&self.reason.focus_handle(cx), window, cx);
            }
            None => {}
        }
    }

    /// Closes the panel and goes back to the row it was opened for.
    fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Panel::Match(id) | Panel::Entry(id) | Panel::Undo(id)) = self.panel else {
            return;
        };
        self.forget();
        self.nav.focus(id, window, cx);
        cx.notify();
    }

    /// The rows the table of the open tab shows.
    fn shown_ids(&self) -> Vec<i64> {
        let Some(Ok(data)) = &self.data else {
            return Vec::new();
        };
        let matched_only = self.tab == Tab::Matched;
        data.rows
            .iter()
            .filter(|r| r.matched || !matched_only)
            .map(|r| r.id)
            .collect()
    }

    /// What Enter on a row does.
    fn act(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(matched) = self.row(id).map(|r| r.matched) else {
            return;
        };
        let panel = if matched {
            Panel::Undo(id)
        } else {
            Panel::Match(id)
        };
        self.open_panel(panel, window, cx);
    }

    /// The panel closes, the message stays and the data is read again. True when it was done.
    fn settle(
        &mut self,
        outcome: Result<String, (&'static str, String)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let made = outcome.is_ok();
        match outcome {
            Ok(done) => {
                self.forget();
                self.done = Some(done);
            }
            Err(failed) => {
                self.done = None;
                self.failed = Some(failed);
            }
        }
        self.reload(cx);
        made
    }

    /// `settle` for the panel of `row`: once done, the focus goes back to that row, or to the one
    /// that took its place.
    fn settle_row(
        &mut self,
        row: i64,
        outcome: Result<String, (&'static str, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.shown_ids().iter().position(|&id| id == row);
        if !self.settle(outcome, cx) {
            return;
        }
        let ids = self.shown_ids();
        let beside = || {
            let last = ids.len().checked_sub(1)?;
            ids.get(at.unwrap_or(0).min(last)).copied()
        };
        let next = ids.contains(&row).then_some(row).or_else(beside);
        if let Some(next) = next {
            self.nav.focus(next, window, cx);
        }
    }

    fn matched(
        &mut self,
        row: i64,
        line: BookLineId,
        days: u32,
    ) -> Option<Result<String, (&'static str, String)>> {
        kit::close_menu();
        let account = self.card().map(|c| c.account)?;
        let made = self.open().and_then(|book| {
            book.match_bank_line(account, line, row, days, &journal::user())
                .map_err(|e| e.to_string())
        });
        Some(
            made.map(|id| format!("נרשמה התאמה מספר {}", ltr(id.to_string())))
                .map_err(|e| ("ההתאמה לא נרשמה", e)),
        )
    }

    /// Approves the proposal of `row` and moves on to the next one.
    fn approve(&mut self, row: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let Some(at) = data.proposals.iter().position(|p| p.statement_row == row) else {
            return;
        };
        let line = data.proposals[at].book_line;
        let Some(made) = self.matched(row, line, DEFAULT_WINDOW_DAYS) else {
            return;
        };
        if !self.settle(made, cx) {
            return;
        }
        let next = match &self.data {
            Some(Ok(data)) => {
                let last = data.proposals.len().checked_sub(1);
                last.map(|last| data.proposals[at.min(last)].statement_row)
            }
            _ => None,
        };
        match next {
            Some(next) => self.proposal_nav.focus(next, window, cx),
            None => self.nav.focus(row, window, cx),
        }
    }

    /// Matches `row` to the line in place `at` of the match panel.
    fn match_candidate(&mut self, row: i64, at: i64, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.candidate_lines(row);
        let Some((line, days)) = usize::try_from(at).ok().and_then(|at| lines.get(at)) else {
            return;
        };
        // A wider gap was shown beside the line, so choosing it accepts it.
        let days = (*days).max(DEFAULT_WINDOW_DAYS);
        if let Some(made) = self.matched(row, line.id, days) {
            self.settle_row(row, made, window, cx);
        }
    }

    fn post(&mut self, row: i64, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        let (Some(account), Some(contra)) = (self.card().map(|c| c.account), self.contra_code)
        else {
            return;
        };
        let description = self.description.read(cx).text().to_owned();
        let made = self.open().and_then(|book| {
            let mut entry = book
                .bank_row_entry(account, row, contra)
                .map_err(|e| e.to_string())?;
            entry.description = description;
            book.post_bank_entry(account, row, &entry, DEFAULT_WINDOW_DAYS, &journal::user())
                .map_err(|e| e.to_string())
        });
        let made = made
            .map(|_| "הפקודה נרשמה והותאמה לשורה".to_owned())
            .map_err(|e| ("הפקודה לא נרשמה", e));
        self.settle_row(row, made, window, cx);
    }

    fn unmatch(&mut self, row: i64, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let Some(id) = data
            .matches
            .iter()
            .find(|m| m.statement_row == row)
            .map(|m| m.id)
        else {
            return;
        };
        let reason = self.reason.read(cx).text().to_owned();
        let undone = self.open().and_then(|book| {
            book.unmatch_bank_line(id, &journal::user(), &reason)
                .map_err(|e| e.to_string())
        });
        let undone = undone
            .map(|()| format!("התאמה מספר {} בוטלה", ltr(id.to_string())))
            .map_err(|e| ("ההתאמה לא בוטלה", e));
        self.settle_row(row, undone, window, cx);
    }

    /// Hands the chosen account to the import screen.
    fn import(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        if let Some(account) = self.card().filter(|c| c.active).map(|c| c.account) {
            cx.emit(Event::Import(account));
        }
    }

    fn import_button(&self, variant: Variant, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let button = kit::button("bank-import", t("קליטת דף בנק"), variant)
            .on_click(cx.listener(|this, _, _, cx| this.import(cx)));
        self.card().is_some_and(|c| c.active).then_some(button)
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let (Some(book), Some(card), Some(Ok(data))) = (&self.book, self.card(), &self.data) else {
            return;
        };
        if data.report.empty && self.single_entry {
            return;
        }
        let a = card.account;
        let to = data.state.to;
        let name = format!("{book}-bank-{}-{}-{}-{to}.csv", a.bank, a.branch, a.number);
        let (dir, table) = (export_dir(&self.db), data.report.clone());
        let job = move || match write_csv(&dir, &name, &table) {
            Ok(path) => Ok(path.display().to_string()),
            Err(error) => Err(error.to_string()),
        };
        kit::in_background(self, job, |view| &mut view.exported, cx);
    }

    /// Ctrl+Enter saves what is open: the entry of a row, the undo of a match, or the report's
    /// CSV file. Enter in a box of the entry form goes to the next one.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel.is_none()
            && matches!(doc_new::form_key(event, cx), Some(FormKey::Save))
            && self.ai.update(cx, |ai, cx| ai.confirm(window, cx))
        {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let taken = match (doc_new::form_key(event, cx), self.panel) {
            (Some(FormKey::Save), Some(Panel::Entry(row))) => {
                self.post(row, window, cx);
                true
            }
            (Some(FormKey::Save), Some(Panel::Undo(row))) => {
                self.unmatch(row, window, cx);
                true
            }
            (Some(FormKey::Save), None) if self.tab == Tab::Report => {
                self.export(cx);
                true
            }
            // With no account picked the key is left to the box, which opens its list.
            (Some(FormKey::Next), Some(Panel::Entry(_))) if self.contra_code.is_some() => {
                let boxes = [
                    self.contra.focus_handle(cx),
                    self.description.focus_handle(cx),
                ];
                doc_new::walk_boxes(&boxes, window, cx)
            }
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub fn escape(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !doc_new::is_escape(event) {
            return;
        }
        if self.panel.is_some() {
            self.close_panel(window, cx);
            cx.stop_propagation();
        } else if self.ai.update(cx, |ai, cx| ai.escape(window, cx)) {
            cx.stop_propagation();
        }
    }

    /// `AUDEN_DIALOG=empty|statement|match|entry|undo|reconciled|report` on the demo book: an
    /// account with no statement, one with open and matched rows, the three panels of a row, one
    /// fully matched, and the report.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        let demo = std::env::var("AUDEN_DEMO").is_ok_and(|v| v == "1");
        if demo && step.starts_with("ai-") {
            return self.script_search(step, cx);
        }
        let known = [
            "empty",
            "statement",
            "match",
            "entry",
            "undo",
            "reconciled",
            "report",
        ];
        if !demo || !known.contains(&step) {
            return;
        }
        let Ok(book) = self.open() else {
            return;
        };
        if let Err(error) = sample(&book, step) {
            eprintln!("the bank sample was not made: {error}");
        }
        self.reload(cx);
        if step == "report" {
            self.show_tab(Tab::Report, cx);
        }
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let row = |matched: bool| data.rows.iter().find(|r| r.matched == matched);
        let panel = match step {
            "match" => row(false).map(|r| Panel::Match(r.id)),
            "entry" => data.rows.last().map(|r| Panel::Entry(r.id)),
            "undo" => row(true).map(|r| Panel::Undo(r.id)),
            _ => None,
        };
        if let Some(panel) = panel {
            self.panel = Some(panel);
            if let Panel::Entry(id) = panel {
                let text = self
                    .row(id)
                    .map_or_else(String::new, |r| r.description.clone());
                self.description.update(cx, |f, cx| f.set(&text, cx));
            }
        }
    }

    /// The states of the search for matches, on a sample made for them.
    fn script_search(&mut self, step: &str, cx: &mut Context<Self>) {
        let sample_of = if step == "ai-none" { "statement" } else { "ai" };
        let Ok(book) = self.open() else {
            return;
        };
        if let Err(error) = sample(&book, sample_of) {
            eprintln!("the bank sample was not made: {error}");
        }
        self.reload(cx);
        let Some(account) = self.card().map(|card| card.account) else {
            return;
        };
        self.ai.update(cx, |ai, cx| ai.script(step, account, cx));
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            return div().child(kit::no_business(Icon::Book, "דף הבנק נפתח אחרי בחירת עסק"));
        }
        if self.accounts.is_empty() {
            return match &self.data {
                Some(Err(e)) => kit::banner(Tone::Bad, t("אי אפשר להציג את הבנק"), Some(t(e))),
                _ => kit::empty_state(
                    Icon::Book,
                    t(&format!(
                        "אין עדיין חשבון בנק. פותחים אותו בפקודה {}, ואז קולטים כאן את דף הבנק",
                        ltr("auden bank add")
                    )),
                    None,
                ),
            };
        }
        let view = cx.entity();
        let labels = self.accounts.iter().map(|c| t(&account_label(c)));
        let account = kit::combo(
            "bank-account",
            kit::choices(labels),
            self.selected,
            move |i, _, cx| view.update(cx, |this, cx| this.select_account(i, cx)),
        );
        let filters = kit::filter_bar()
            .child(kit::labelled("חשבון בנק", div().w(px(360.)).child(account)))
            .child(kit::labelled(
                "מתאריך",
                div().w(px(140.)).child(self.from.clone()),
            ))
            .child(kit::labelled(
                "עד תאריך",
                div().w(px(140.)).child(self.to.clone()),
            ));
        let has_rows = matches!(&self.data, Some(Ok(data)) if data.any_rows);
        let import = has_rows
            .then(|| self.import_button(Variant::Standard, cx))
            .flatten();
        // Level with the fields, which carry a label above them.
        let search = self.card().map(|card| {
            let (account, ai) = (card.account, self.ai.clone());
            let button = self
                .ai
                .read(cx)
                .start_button()
                .on_click(move |_, window, cx| {
                    ai.update(cx, |ai, cx| ai.start(account, window, cx))
                });
            div().self_end().child(button)
        });
        let filters = filters
            .children(search)
            .children(import.map(|button| div().self_end().child(button)));
        let date_error = self.period().err();
        let filters = kit::card()
            .child(filters)
            .children(date_error.map(|e| kit::small(t(&e)).text_color(th::danger())));
        let view = cx.entity();
        let tab = Tab::ALL.iter().position(|&x| x == self.tab).unwrap_or(0);
        let tabs = kit::tabs(
            "bank-tabs",
            Tab::ALL.map(|x| t(x.name())).to_vec(),
            tab,
            move |i, _, cx| view.update(cx, |this, cx| this.show_tab(Tab::ALL[i], cx)),
        );
        let failed = self
            .failed
            .as_ref()
            .map(|(title, e)| kit::banner(Tone::Bad, t(title), Some(t(e))));
        let done = self.done.as_ref().map(|text| kit::saved(t(text), None));
        let page = kit::groups().child(filters);
        let page = match &self.data {
            None => page,
            Some(Err(e)) => page.child(kit::banner(
                Tone::Bad,
                t("אי אפשר להציג את הדף"),
                Some(t(e)),
            )),
            Some(Ok(data)) => {
                let balances = self.balances(data);
                let panel = self
                    .panel
                    .and_then(|panel| self.panel_card(data, panel, cx));
                let content = match self.tab {
                    Tab::Statement => kit::groups()
                        .children(self.proposals(data, cx))
                        .child(self.statement(data, false, cx)),
                    Tab::Matched => self.statement(data, true, cx),
                    Tab::Report => self.report(data, cx),
                };
                let search = self.ai.update(cx, |ai, cx| ai.body(cx));
                page.child(balances)
                    .children(search)
                    .child(tabs)
                    .children(done)
                    .children(failed)
                    .children(panel)
                    .child(content)
            }
        };
        page.child(kit::note(t(KEYS)))
    }

    /// The balances as of the end date, and how much is still open.
    fn balances(&self, data: &Loaded) -> Div {
        let state = &data.state;
        let open_rows = state.unmatched_statement.len();
        let open_lines = state.unmatched_book.len();
        let open = format!(
            "שורות פתוחות: {} בדף, {} בספרים",
            ltr(open_rows.to_string()),
            ltr(open_lines.to_string())
        );
        if self.single_entry {
            let why = "בעסק חד צידי אין יתרת ספרים לחשבון בנק, ולכן מוצגים רק הדף וההתאמות";
            return kit::card()
                .child(kit::status(t(&open), Tone::Neutral))
                .child(kit::note(t(why)));
        }
        let figure = |label: &str, amount: Result<i64, _>| {
            let amount = amount.map_or_else(|_: ()| "-".to_owned(), |a| ltr(ils(a)));
            kit::col()
                .child(kit::small(t(label)))
                .child(kit::value(t(&amount)))
        };
        let verdict = if !data.any_rows && state.reconciled() {
            kit::status(t("אין עדיין תנועות"), Tone::Neutral)
        } else if state.reconciled() {
            kit::status(t("מותאם"), Tone::Ok)
        } else {
            kit::status(t(&open), Tone::Warn)
        };
        let figures = kit::row()
            .items_center()
            .flex_wrap()
            .gap(px(th::S_24))
            .child(figure("יתרה בספרים", Ok(state.book_balance)))
            .child(figure("יתרה בדף", Ok(state.statement_balance)))
            .child(figure("הפרש", state.difference().map_err(drop)))
            .child(figure("לא מוסבר", state.unexplained().map_err(drop)))
            .child(div().flex_1())
            .child(verdict);
        let note = format!(
            "היתרות נכון ל-{}. תאריך ההתחלה משפיע רק על הרשימה",
            ltr(day(state.to))
        );
        let shared = self.card().is_some_and(|c| c.shared_ledger).then(|| {
            kit::small(t(
                "כרטיס הנהלת החשבונות משותף ליותר מחשבון בנק אחד, ולכן יתרת הספרים משותפת",
            ))
        });
        kit::card()
            .child(figures)
            .child(kit::note(t(&note)))
            .children(shared)
    }

    /// The rows of the period, or only the matched ones.
    fn statement(&self, data: &Loaded, matched_only: bool, cx: &mut Context<Self>) -> Div {
        if !data.any_rows {
            let import = self.import_button(Variant::Primary, cx);
            let why = "עוד לא נקלט דף בנק לחשבון הזה";
            return kit::empty_state(Icon::Book, t(why), import);
        }
        let rows: Vec<&StatementRow> = data
            .rows
            .iter()
            .filter(|r| r.matched || !matched_only)
            .collect();
        if rows.is_empty() {
            let why = if matched_only {
                "אין התאמות בתקופה שנבחרה"
            } else {
                "אין שורות בתקופה שנבחרה"
            };
            return kit::empty_state(Icon::Book, t(why), None);
        }
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let amount = |value: i64| {
            if value == 0 {
                div().into_any_element()
            } else {
                kit::money(value).into_any_element()
            }
        };
        let nav = self.nav.rows(&ids, cx);
        let rows = nav
            .into_iter()
            .zip(rows)
            .map(|(nav, row)| {
                let status = RowStatus::of(row, &data.proposed);
                let menu = self.row_menu(row.id, row.matched, nav.is_current(), cx);
                let cells = vec![
                    kit::date(row.value_date).into_any_element(),
                    div().child(t(&row.description)).into_any_element(),
                    div().child(t(&row.reference)).into_any_element(),
                    amount(row.debit),
                    amount(row.credit),
                    kit::status(t(status.word()), status.tone()).into_any_element(),
                    menu.into_any_element(),
                ];
                (nav, cells)
            })
            .collect();
        let headers = ["תאריך", "תיאור", "אסמכתא", "חובה", "זכות", "מצב", ""].map(t);
        let view = cx.entity();
        let table = kit::table_nav(
            headers.to_vec(),
            &[1.1, 2.4, 1.0, 1.0, 1.0, 1.2, 0.5],
            &[0, 3, 4],
            rows,
            move |id, window, cx| view.update(cx, |this, cx| this.act(id, window, cx)),
        );
        // The id keeps these rows apart from the rows of the proposals.
        div().child(div().id("bank-rows").child(table))
    }

    /// The proposals, each a row that Enter approves.
    fn proposals(&self, data: &Loaded, cx: &mut Context<Self>) -> Option<Div> {
        let pairs: Vec<(&StatementRow, &BookLine)> = data
            .proposals
            .iter()
            .filter_map(|p| {
                let row = data.rows.iter().find(|r| r.id == p.statement_row)?;
                let line = data.open_book.iter().find(|l| l.id == p.book_line)?;
                Some((row, line))
            })
            .collect();
        if pairs.is_empty() {
            return None;
        }
        let ids: Vec<i64> = pairs.iter().map(|(row, _)| row.id).collect();
        let rows = self
            .proposal_nav
            .rows(&ids, cx)
            .into_iter()
            .zip(pairs)
            .enumerate()
            .map(|(i, (nav, (row, line)))| {
                let id = row.id;
                let approve = kit::button(("bank-approve", i), t("אישור"), Variant::Standard)
                    .tab_stop(nav.is_current())
                    .on_click(cx.listener(move |this, _, window, cx| this.approve(id, window, cx)));
                let book = format!("{} · {}", line.reference, line.description);
                let cells = vec![
                    kit::date(row.value_date).into_any_element(),
                    div().child(t(&row.description)).into_any_element(),
                    kit::money(signed(row)).into_any_element(),
                    kit::date(line.date).into_any_element(),
                    div().child(t(&book)).into_any_element(),
                    approve.into_any_element(),
                ];
                (nav, cells)
            })
            .collect();
        let headers = ["תאריך בדף", "בדף", "סכום", "תאריך בספרים", "בספרים", ""].map(t);
        let view = cx.entity();
        let table = kit::table_nav(
            headers.to_vec(),
            &[1.1, 1.8, 1.0, 1.1, 2.4, 0.8],
            &[0, 2, 3],
            rows,
            move |id, window, cx| view.update(cx, |this, cx| this.approve(id, window, cx)),
        );
        Some(kit::group(t("הצעות התאמה")).child(div().id("bank-proposals").child(table)))
    }

    fn row_menu(&self, id: i64, matched: bool, stop: bool, cx: &mut Context<Self>) -> Div {
        let (items, panels) = if matched {
            let items = vec![MenuItem::new(t("ביטול ההתאמה")).danger()];
            (items, vec![Panel::Undo(id)])
        } else {
            let mut items = vec![MenuItem::new(t("התאמה לתנועה בספרים"))];
            let mut panels = vec![Panel::Match(id)];
            if !self.single_entry {
                items.push(MenuItem::new(t("רישום פקודה מהשורה")));
                panels.push(Panel::Entry(id));
            }
            (items, panels)
        };
        let view = cx.entity();
        kit::more_in_row(
            format!("bank-more-{id}").into(),
            stop,
            items,
            move |i, window, cx| view.update(cx, |this, cx| this.open_panel(panels[i], window, cx)),
        )
    }

    fn panel_card(&self, data: &Loaded, panel: Panel, cx: &mut Context<Self>) -> Option<Div> {
        let (Panel::Match(id) | Panel::Entry(id) | Panel::Undo(id)) = panel;
        let row = data.rows.iter().find(|r| r.id == id)?;
        let what = format!(
            "{} · {} · {}",
            ltr(day(row.value_date)),
            row.description,
            ltr(ils(signed(row)))
        );
        let close = kit::button("bank-close", t("סגירה"), Variant::Subtle)
            .track_focus(&self.close_focus)
            .on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx)));
        let (title, body) = match panel {
            Panel::Match(_) => ("התאמה לתנועה בספרים", self.candidates(row, cx)),
            Panel::Entry(_) => ("רישום פקודה מהשורה", self.entry_form(row, cx)),
            Panel::Undo(_) => ("ביטול ההתאמה", self.undo_form(data, row, cx)?),
        };
        let head = kit::row()
            .items_center()
            .justify_between()
            .gap(px(th::S_16))
            .child(kit::small(t(&what)).flex_1().min_w(px(0.)))
            .child(close);
        Some(kit::group(t(title)).child(kit::card().child(head).child(body)))
    }

    /// The open book lines of the amount of `row`, the nearest date first, each with the days
    /// between the two.
    fn candidate_lines(&self, row: i64) -> Vec<(BookLine, u32)> {
        let Some(Ok(data)) = &self.data else {
            return Vec::new();
        };
        let Some(row) = data.rows.iter().find(|r| r.id == row) else {
            return Vec::new();
        };
        let mut found: Vec<(BookLine, u32)> = data
            .open_book
            .iter()
            .filter(|line| line.amount == signed(row))
            .map(|line| {
                let gap = (line.date - row.value_date).num_days().unsigned_abs();
                (line.clone(), u32::try_from(gap).unwrap_or(u32::MAX))
            })
            .collect();
        found.sort_by_key(|(_, days)| *days);
        found
    }

    fn candidates(&self, row: &StatementRow, cx: &mut Context<Self>) -> Div {
        let id = row.id;
        let found = self.candidate_lines(id);
        if found.is_empty() {
            let entry = (!self.single_entry).then(|| {
                let button =
                    kit::button("bank-to-entry", t("רישום פקודה מהשורה"), Variant::Standard)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_panel(Panel::Entry(id), window, cx)
                        }));
                kit::row().justify_end().child(button)
            });
            return kit::col()
                .gap(px(th::S_12))
                .child(kit::para(t("אין בספרים תנועה פתוחה בסכום הזה")))
                .children(entry);
        }
        let places: Vec<i64> = (0..).take(found.len()).collect();
        let rows = self
            .candidate_nav
            .rows(&places, cx)
            .into_iter()
            .zip(found)
            .enumerate()
            .map(|(i, (nav, (line, days)))| {
                let at = nav.id();
                let button = kit::button(("bank-candidate", i), t("התאמה"), Variant::Standard)
                    .tab_stop(nav.is_current())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.match_candidate(id, at, window, cx)
                    }));
                let apart = ltr(days.to_string());
                let gap = if days <= DEFAULT_WINDOW_DAYS {
                    div().child(t(&apart)).into_any_element()
                } else {
                    let far = format!("חריג: {apart}");
                    kit::status(t(&far), Tone::Warn).into_any_element()
                };
                let cells = vec![
                    kit::date(line.date).into_any_element(),
                    div().child(t(&line.reference)).into_any_element(),
                    div().child(t(&line.description)).into_any_element(),
                    gap,
                    button.into_any_element(),
                ];
                (nav, cells)
            })
            .collect();
        let headers = ["תאריך", "אסמכתא", "תיאור", "פער בימים", ""].map(t);
        let view = cx.entity();
        let table = kit::table_nav(
            headers.to_vec(),
            &[1.1, 1.2, 2.6, 1.1, 0.9],
            &[0, 3],
            rows,
            move |at, window, cx| {
                view.update(cx, |this, cx| this.match_candidate(id, at, window, cx))
            },
        );
        div().child(div().id("bank-candidates").child(table))
    }

    fn entry_form(&self, row: &StatementRow, cx: &mut Context<Self>) -> Div {
        let id = row.id;
        let side = if signed(row) < 0 {
            "החשבון הנגדי בחובה, כרטיס הבנק בזכות"
        } else {
            "כרטיס הבנק בחובה, החשבון הנגדי בזכות"
        };
        let post = if self.contra_code.is_some() {
            kit::button("bank-post", t("רישום והתאמה"), Variant::Primary)
                .on_click(cx.listener(move |this, _, window, cx| this.post(id, window, cx)))
        } else {
            kit::disabled_button("bank-post", t("רישום והתאמה"))
        };
        let fields = kit::filter_bar()
            .child(kit::labelled(
                "חשבון נגדי",
                div().w(px(260.)).child(self.contra.clone()),
            ))
            .child(kit::labelled(
                "תיאור",
                div().w(px(320.)).child(self.description.clone()),
            ));
        kit::col()
            .gap(px(th::S_12))
            .child(fields)
            .child(kit::small(t(side)))
            .child(kit::row().justify_end().child(post))
    }

    fn undo_form(&self, data: &Loaded, row: &StatementRow, cx: &mut Context<Self>) -> Option<Div> {
        let found = data.matches.iter().find(|m| m.statement_row == row.id)?;
        let who = format!("התאמה {} של {}", ltr(found.id.to_string()), found.user);
        let row = row.id;
        let undo = kit::button("bank-unmatch", t("ביטול ההתאמה"), Variant::DangerQuiet)
            .on_click(cx.listener(move |this, _, window, cx| this.unmatch(row, window, cx)));
        Some(
            kit::col()
                .gap(px(th::S_12))
                .child(kit::para(t(&who)))
                .child(kit::labelled(
                    "סיבת הביטול (חובה בתקופה סגורה)",
                    div().w(px(420.)).child(self.reason.clone()),
                ))
                .child(kit::row().justify_end().child(undo)),
        )
    }

    fn report(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        if self.single_entry {
            let why = "דוח ההתאמה משווה ליתרת ספרים, שאין בעסק חד צידי";
            return kit::empty_state(Icon::Book, t(why), None);
        }
        let table = &data.report;
        let rows = table
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(|cell| {
                        let text = report_text(cell);
                        if row.summary {
                            kit::strong(text).into_any_element()
                        } else {
                            div().child(text).into_any_element()
                        }
                    })
                    .collect()
            })
            .collect();
        let headers = table.headers.iter().map(|h| t(h)).collect();
        // The first column also holds the names of the balances.
        let widths = [2.3, 0.6, 1.0, 0.9, 1.5, 1.1];
        let title = format!("נכון לתאריך {}", ltr(day(data.state.to)));
        let csv = kit::button("bank-export", t("ייצוא CSV"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.export(cx)));
        let state = self
            .exported
            .as_ref()
            .map(|state| kit::progress(state, &CSV));
        kit::group(t(&title))
            .child(kit::table(headers, &widths, &figure_columns(table), rows))
            .child(kit::filter_bar().child(csv))
            .children(state)
    }
}

#[cfg(test)]
impl Banking {
    /// The statement row, the proposal and the offered line in focus.
    pub fn row_focus(&self, window: &Window) -> [Option<i64>; 3] {
        [&self.nav, &self.proposal_nav, &self.candidate_nav].map(|nav| nav.focused(window))
    }

    pub fn search(&self) -> Entity<BankAi> {
        self.ai.clone()
    }

    /// Whether a panel is open and the box of it, if any, that has the focus.
    pub fn panel_focus(&self, window: &Window, cx: &gpui::App) -> (bool, Option<&'static str>) {
        let boxes = [
            ("contra", self.contra.focus_handle(cx)),
            ("description", self.description.focus_handle(cx)),
            ("reason", self.reason.focus_handle(cx)),
            ("close", self.close_focus.clone()),
        ];
        let found = boxes.iter().find(|(_, f)| f.is_focused(window));
        (self.panel.is_some(), found.map(|(name, _)| *name))
    }
}

/// A bank account on a demo company, and what `step` shows of it. Only a company keeps the
/// ledger that the balances are read from.
pub(crate) fn sample(book: &BookDb, step: &str) -> Result<(), Box<dyn std::error::Error>> {
    let (ledger, receivable) = (1020, 1100);
    for (code, name) in [(ledger, "בנק"), (receivable, "לקוחות")] {
        book.add_account(&Account {
            code,
            name: name.to_owned(),
            side: Side::Debit,
            kind: AccountType::Asset,
            sort_code: None,
            vat_code: None,
            report_section: "1".to_owned(),
        })?;
    }
    let account = BankAccount {
        bank: 12,
        branch: 600,
        number: 123_456,
    };
    book.open_bank_account(account, ledger, "עו\"ש ראשי")?;
    if step == "empty" {
        return Ok(());
    }
    let today = chrono::Local::now().date_naive();
    let last = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap_or_default();
    let post = |number, amount: i64, description: &str| {
        let line = |account, side| JournalLine {
            account,
            side,
            amount,
            project: None,
        };
        book.post_entry(&JournalEntry {
            date: today,
            reference: "העברה".to_owned(),
            number,
            description: description.to_owned(),
            status: EntryStatus::Open,
            lines: vec![line(ledger, Side::Debit), line(receivable, Side::Credit)],
        })
    };
    post(1, 1_170_000, "תקבול בהעברה בנקאית")?;
    post(2, 234_000, "תקבול מלקוח")?;
    let row = |date, amount, reference: &str, description: &str| {
        book.add_statement_row(
            account,
            &StatementEntry {
                value_date: date,
                amount,
                reference: reference.to_owned(),
                description: description.to_owned(),
            },
        )
    };
    // A row for every line the book already has, matched to it.
    let lines = book.bank_reconciliation(account, last)?.unmatched_book;
    for (i, line) in lines.iter().enumerate() {
        let keep_open = step != "reconciled" && i == 0;
        if keep_open {
            continue;
        }
        let id = row(line.date, line.amount, &line.reference, &line.description)?;
        book.match_bank_line(account, line.id, id, 0, &journal::user())?;
    }
    if step == "ai" {
        // A name that appears in a row and in the book: certain without asking anyone.
        book.add_customer(&auden_core::customer::Customer {
            name: "נגריית אלון".to_owned(),
            kind: auden_core::customer::CardKind::Customer,
            tax_id: None,
            address: String::new(),
            city: String::new(),
            contact: String::new(),
            phone: String::new(),
            email: String::new(),
            payment_days: 30,
            withholding: Default::default(),
            active: true,
            vat_dealer: None,
        })?;
        post(3, 351_000, "תקבול נגריית אלון")?;
        row(today, 351_000, "77120", "העברה מאת נגריית אלון 054-1234567")?;
        // Two lines of one amount: the model is asked which.
        post(4, 99_000, "תקבול בשיק")?;
        post(5, 99_000, "תקבול בהעברה")?;
        row(today, 99_000, "40018", "הפקדת שיק")?;
    }
    if step != "reconciled" {
        // One row with a single candidate, one the book does not know about.
        row(today, 1_170_000, "88213", "העברה נכנסת")?;
        row(today, -1_890, "", "עמלת ניהול חשבון")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(matched: bool) -> StatementRow {
        StatementRow {
            id: 7,
            value_date: NaiveDate::from_ymd_opt(2026, 12, 30).unwrap(),
            debit: 500,
            credit: 0,
            reference: String::new(),
            description: String::new(),
            matched,
        }
    }

    #[test]
    fn a_row_says_its_state_and_its_side() {
        let proposed = HashSet::from([7]);
        assert_eq!(RowStatus::of(&row(true), &proposed), RowStatus::Matched);
        assert_eq!(RowStatus::of(&row(false), &proposed), RowStatus::Proposed);
        assert_eq!(RowStatus::of(&row(false), &HashSet::new()), RowStatus::Open);
        assert_eq!(signed(&row(false)), -500);
    }

    #[test]
    fn the_demo_sample_reads_back_open_and_reconciled() {
        for (step, done) in [("statement", false), ("reconciled", true)] {
            let dir = tempfile::tempdir().unwrap();
            let today = chrono::Local::now().date_naive();
            let source = crate::demo::create(dir.path(), today).unwrap();
            let book = open_book(&source.db, crate::demo::COMPANY).unwrap();
            sample(&book, step).unwrap();
            let card = book.list_bank_accounts().unwrap().remove(0);
            let first = NaiveDate::from_ymd_opt(1, 1, 1).unwrap();
            let data = read(&book, &card, first, today).unwrap();
            assert_eq!(data.state.reconciled(), done, "{step}");
            assert_eq!(data.proposed.is_empty(), done, "{step}");
        }
    }
}
