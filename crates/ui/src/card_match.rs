//! Card matching (התאמת כרטיסים): the open debit and credit lines of one account as of a date,
//! marking a balanced group, undoing a match, and the matching report.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use auden_core::account::{Account, AccountType, Side};
use auden_core::card_match::{CardLine, LineId, MatchGroup, card_state, check_group};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine, parse_date};
use auden_store::{BookDb, Cell, JournalFilter, ReportTable};
use chrono::NaiveDate;
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, KeyDownEvent, Window, div, prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::{day, ils, parse_day};
use crate::field::{AccountPicker, Field, Picked};
use crate::journal;
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::reports::{cell_text, figure_columns, open_book};
use crate::theme as th;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Match,
    Matched,
    Report,
}

impl Tab {
    const ALL: [Self; 3] = [Self::Match, Self::Matched, Self::Report];

    fn name(self) -> &'static str {
        match self {
            Self::Match => "התאמה",
            Self::Matched => "התאמות שנרשמו",
            Self::Report => "דוח התאמות",
        }
    }
}

/// What the selection adds up to, and whether it may be matched.
#[derive(Debug, PartialEq, Eq)]
struct Summary {
    debit: i64,
    credit: i64,
    message: String,
    verdict: Verdict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Waiting,
    Differs,
    Balanced,
}

fn summary(chosen: &[CardLine]) -> Summary {
    let sum = |side: Side| {
        chosen
            .iter()
            .filter(|l| l.side == side)
            .fold(0_i64, |sum, l| sum.saturating_add(l.amount))
    };
    let (debit, credit) = (sum(Side::Debit), sum(Side::Credit));
    let difference = |side: &str, amount| format!("הפרש: חסר {side} {}", ltr(ils(amount)));
    let (message, tone) = if chosen.is_empty() {
        ("בוחרים שורות משני הצדדים".to_owned(), Verdict::Waiting)
    } else if debit > credit {
        (difference("בזכות", debit - credit), Verdict::Differs)
    } else if credit > debit {
        (difference("בחובה", credit - debit), Verdict::Differs)
    } else {
        match check_group(chosen, &BTreeSet::new()) {
            Ok(()) => ("אין הפרש, אפשר להתאים".to_owned(), Verdict::Balanced),
            Err(e) => (e.to_string(), Verdict::Differs),
        }
    };
    Summary {
        debit,
        credit,
        message,
        verdict: tone,
    }
}

/// What an entry says about its lines.
struct Named {
    reference: String,
    description: String,
}

/// The card as read from the book.
struct Card {
    to: NaiveDate,
    lines: Vec<CardLine>,
    groups: Vec<MatchGroup>,
    /// Open lines up to the date that no group holds.
    open: Vec<CardLine>,
    /// Lines up to the date whose match also holds a later line.
    held_later: usize,
    entries: HashMap<i64, Named>,
    report: ReportTable,
}

fn read_card(book: &BookDb, account: u32, to: NaiveDate) -> Result<Card, String> {
    let text = |e: auden_store::StoreError| e.to_string();
    let lines = book.card_lines(account).map_err(text)?;
    let groups = book.card_matches(account).map_err(text)?;
    let state = card_state(account, &lines, &groups, to).map_err(|e| e.to_string())?;
    let grouped: BTreeSet<LineId> = groups.iter().flat_map(|g| &g.lines).copied().collect();
    let mut open = state.unmatched;
    let unmatched = open.len();
    open.retain(|l| !grouped.contains(&l.id));
    let entries = book
        .find_entries(&JournalFilter::default())
        .map_err(text)?
        .into_iter()
        .map(|f| {
            let reference = format!(
                "{} ({})",
                f.entry.reference,
                ltr(f.entry.number.to_string())
            );
            let named = Named {
                reference,
                description: f.entry.description,
            };
            (f.id, named)
        })
        .collect();
    Ok(Card {
        to,
        held_later: unmatched - open.len(),
        open,
        entries,
        report: book.card_match_table(account, to).map_err(text)?,
        lines,
        groups,
    })
}

/// The accounts whose cards are matched: income and expense start every year from zero.
fn matchable(account: &Account) -> bool {
    matches!(
        account.kind,
        AccountType::Asset | AccountType::Liability | AccountType::Equity
    )
}

pub struct CardMatching {
    db: PathBuf,
    book: Option<String>,
    picker: Entity<AccountPicker>,
    to: Entity<Field>,
    /// Why a match is undone.
    reason: Entity<Field>,
    account: Option<u32>,
    tab: Tab,
    selected: BTreeSet<LineId>,
    /// The date the card below was read for, as typed.
    shown: String,
    card: Option<Result<Card, String>>,
    failed: Option<(&'static str, String)>,
    done: Option<String>,
    /// A focus handle for the checkbox of every open line.
    checks: BTreeMap<LineId, FocusHandle>,
}

const KEYS: &str = "חצים בין השורות, רווח לסימון, F11 או Ctrl+Enter התאמה, Esc ניקוי";

impl CardMatching {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let picker = cx.new(|cx| AccountPicker::new("בחירת חשבון", cx));
        cx.subscribe(&picker, |this, _, &Picked(code), cx| {
            this.account = code;
            this.forget();
            this.reload(cx);
        })
        .detach();
        let to = cx.new(|cx| Field::new(true, cx));
        let today = day(chrono::Local::now().date_naive());
        to.update(cx, |f, cx| f.set(&today, cx));
        cx.observe(&to, |this, to, cx| {
            if this.shown != to.read(cx).text() {
                this.done = None;
                this.failed = None;
                this.reload(cx);
            }
        })
        .detach();
        let reason = cx.new(|cx| Field::new(false, cx));
        cx.observe(&reason, |_, _, cx| cx.notify()).detach();
        let mut this = CardMatching {
            db,
            book,
            picker,
            to,
            reason,
            account: None,
            tab: Tab::Match,
            selected: BTreeSet::new(),
            shown: String::new(),
            card: None,
            failed: None,
            done: None,
            checks: BTreeMap::new(),
        };
        this.reload(cx);
        this
    }

    fn open(&self) -> Result<BookDb, String> {
        let book = self.book.as_deref().ok_or_else(String::new)?;
        open_book(&self.db, book).map_err(|e| e.to_string())
    }

    /// Drops what belongs to the card that was on screen.
    fn forget(&mut self) {
        self.selected.clear();
        self.failed = None;
        self.done = None;
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.shown = self.to.read(cx).text().to_owned();
        let accounts = self
            .open()
            .and_then(|book| book.list_accounts().map_err(|e| e.to_string()))
            .unwrap_or_default();
        let accounts: Vec<(u32, String)> = accounts
            .into_iter()
            .filter(matchable)
            .map(|a| (a.code, a.name))
            .collect();
        let account = self.account;
        self.picker
            .update(cx, |picker, cx| picker.show(accounts, account, cx));
        // A date that cannot be read leaves no card; the field says why.
        let to = parse_day(&self.shown).ok().flatten();
        self.card = match (account, to) {
            (Some(account), Some(to)) => {
                Some(self.open().and_then(|book| read_card(&book, account, to)))
            }
            _ => None,
        };
        if let Some(Ok(card)) = &self.card {
            self.selected
                .retain(|id| card.open.iter().any(|l| l.id == *id));
        } else {
            self.selected.clear();
        }
        self.checks = match &self.card {
            Some(Ok(card)) => card
                .open
                .iter()
                .map(|l| (l.id, cx.focus_handle().tab_index(0).tab_stop(true)))
                .collect(),
            _ => BTreeMap::new(),
        };
        cx.notify();
    }

    /// The book may have changed since the last visit.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.forget();
        self.reload(cx);
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.account = None;
        self.tab = Tab::Match;
        self.reason.update(cx, |f, cx| f.set("", cx));
        self.visit(cx);
    }

    pub fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        kit::close_menu();
        self.tab = tab;
        self.failed = None;
        self.done = None;
        cx.notify();
    }

    fn chosen(&self) -> Vec<CardLine> {
        match &self.card {
            Some(Ok(card)) => card
                .open
                .iter()
                .filter(|l| self.selected.contains(&l.id))
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    fn toggle(&mut self, id: LineId, cx: &mut Context<Self>) {
        if !self.selected.remove(&id) {
            self.selected.insert(id);
        }
        self.failed = None;
        self.done = None;
        cx.notify();
    }

    fn mark(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        if summary(&self.chosen()).verdict != Verdict::Balanced {
            return;
        }
        let lines: Vec<LineId> = self.selected.iter().copied().collect();
        let made = self.open().and_then(|book| {
            book.match_card_lines(&lines, &journal::user())
                .map_err(|e| e.to_string())
        });
        self.forget();
        match made {
            Ok(id) => self.done = Some(format!("נרשמה התאמה מספר {}", ltr(id.to_string()))),
            Err(e) => self.failed = Some(("ההתאמה לא נרשמה", e)),
        }
        self.reload(cx);
    }

    fn unmark(&mut self, id: i64, cx: &mut Context<Self>) {
        kit::close_menu();
        let reason = self.reason.read(cx).text().to_owned();
        let undone = self.open().and_then(|book| {
            book.unmatch_card_lines(id, &journal::user(), &reason)
                .map_err(|e| e.to_string())
        });
        self.forget();
        match undone {
            Ok(()) => {
                self.done = Some(format!("התאמה מספר {} בוטלה", ltr(id.to_string())));
                self.reason.update(cx, |f, cx| f.set("", cx));
            }
            Err(e) => self.failed = Some(("ההתאמה לא בוטלה", e)),
        }
        self.reload(cx);
    }

    /// `AUDEN_DIALOG=empty|difference|balanced|matched|report` on the demo book: a card with no
    /// lines, or the customers' card with two receipts typed into it.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        let demo = std::env::var("AUDEN_DEMO").is_ok_and(|v| v == "1");
        if !demo || step.is_empty() {
            return;
        }
        let Ok(book) = self.open() else {
            return;
        };
        let Ok(settings) = book.settings() else {
            return;
        };
        let (Some(receivable), Ok(payments)) =
            (settings.receivable_account, book.payment_accounts())
        else {
            return;
        };
        let (Some(bank), Some(card)) = (payments.bank, payments.card) else {
            return;
        };
        if step == "empty" {
            self.account = Some(card);
            return self.reload(cx);
        }
        let Some(invoice) = book
            .card_lines(receivable)
            .ok()
            .and_then(|lines| lines.into_iter().find(|l| l.side == Side::Debit))
        else {
            return;
        };
        for (number, amount) in [(1, invoice.amount), (2, invoice.amount / 2)] {
            let line = |account, side| JournalLine {
                account,
                side,
                amount,
                project: None,
            };
            let entry = JournalEntry {
                date: chrono::Local::now().date_naive(),
                reference: "העברה".to_owned(),
                number,
                description: "תקבול בהעברה בנקאית".to_owned(),
                status: EntryStatus::Open,
                lines: vec![line(bank, Side::Debit), line(receivable, Side::Credit)],
            };
            if book.post_entry(&entry).is_err() {
                return;
            }
        }
        self.account = Some(receivable);
        self.reload(cx);
        let Some(Ok(read)) = &self.card else {
            return;
        };
        let wanted = match step {
            "difference" => invoice.amount / 2,
            _ => invoice.amount,
        };
        let credit = read
            .open
            .iter()
            .find(|l| l.side == Side::Credit && l.amount == wanted);
        self.selected = credit
            .map(|l| l.id)
            .into_iter()
            .chain([invoice.id])
            .collect();
        if matches!(step, "matched" | "report") {
            self.mark(cx);
            let tab = if step == "report" {
                Tab::Report
            } else {
                Tab::Matched
            };
            self.show_tab(tab, cx);
        }
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            let why = "התאמת כרטיסים נעשית אחרי בחירת עסק";
            return div().child(kit::no_business(Icon::Book, why));
        }
        let date_error = match parse_day(&self.shown) {
            Ok(Some(_)) => None,
            Ok(None) => Some("יש למלא את התאריך".to_owned()),
            Err(e) => Some(e),
        };
        let filters = kit::filter_bar()
            .child(kit::labelled(
                "חשבון",
                div().w(px(240.)).child(self.picker.clone()),
            ))
            .child(kit::labelled(
                "נכון לתאריך",
                div().w(px(140.)).child(self.to.clone()),
            ));
        let filters = kit::card()
            .child(filters)
            .children(date_error.map(|e| kit::small(t(&e)).text_color(th::danger())));
        let view = cx.entity();
        let selected = Tab::ALL.iter().position(|&x| x == self.tab).unwrap_or(0);
        let tabs = kit::tabs(
            "card-match-tabs",
            Tab::ALL.map(|x| t(x.name())).to_vec(),
            selected,
            move |i, _, cx| view.update(cx, |this, cx| this.show_tab(Tab::ALL[i], cx)),
        );
        let failed = self
            .failed
            .as_ref()
            .map(|(title, e)| kit::banner(Tone::Bad, t(title), Some(t(e))));
        let done = self
            .done
            .as_ref()
            .map(|text| kit::banner(Tone::Ok, t(text), None));
        let content = match &self.card {
            None => kit::empty_state(Icon::Book, t("בוחרים חשבון כדי לראות את הכרטיס"), None),
            Some(Err(e)) => kit::banner(Tone::Bad, t("אי אפשר להציג את הכרטיס"), Some(t(e))),
            Some(Ok(card)) => match self.tab {
                Tab::Match => self.sides(card, cx),
                Tab::Matched => self.matched(card, cx),
                Tab::Report => report(card),
            },
        };
        let page = kit::groups()
            .child(filters)
            .child(tabs)
            .children(done)
            .children(failed)
            .child(content);
        page.child(kit::note(t(KEYS)))
    }

    /// Up and Down walk the checkboxes of a side, Left and Right cross between the sides.
    fn arrow(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Ok(card)) = &self.card else {
            return false;
        };
        let column = |side| -> Vec<&FocusHandle> {
            let lines = card.open.iter().filter(|l| l.side == side);
            lines.filter_map(|l| self.checks.get(&l.id)).collect()
        };
        let sides = [column(Side::Debit), column(Side::Credit)];
        let found = sides.iter().enumerate().find_map(|(i, lines)| {
            let row = lines.iter().position(|f| f.is_focused(window))?;
            Some((i, row))
        });
        let Some((side, row)) = found else {
            return false;
        };
        // The page is right to left: debit is on the right.
        let (side, row) = match key {
            "up" => (side, row.saturating_sub(1)),
            "down" => (side, row + 1),
            "right" => (0, row),
            "left" => (1, row),
            _ => return false,
        };
        let lines = &sides[side];
        if let Some(next) = lines.get(row.min(lines.len().saturating_sub(1))) {
            doc_new::focus_on(next, window, cx);
        }
        true
    }

    /// F11 or Ctrl+Enter matches the selection.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab != Tab::Match {
            return;
        }
        let key = &event.keystroke;
        let save = matches!(doc_new::form_key(event, cx), Some(FormKey::Save));
        let taken = if save || (key.key == "f11" && !key.modifiers.modified()) {
            self.mark(cx);
            true
        } else {
            !key.modifiers.modified() && self.arrow(&key.key, window, cx)
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub fn escape(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if doc_new::is_escape(event) && !self.selected.is_empty() {
            self.forget();
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn sides(&self, card: &Card, cx: &mut Context<Self>) -> Div {
        let later = (card.held_later > 0).then(|| {
            kit::note(t(&format!(
                "שורות שאינן מוצגות כי הן כבר מותאמות לתנועה מאוחרת מהתאריך: {}",
                ltr(card.held_later.to_string())
            )))
        });
        if card.open.is_empty() {
            let why = if card.lines.is_empty() {
                "אין בכרטיס תנועות"
            } else {
                "אין בכרטיס שורות פתוחות עד התאריך"
            };
            return kit::groups()
                .child(kit::empty_state(Icon::Book, t(why), None))
                .children(later);
        }
        let columns = kit::row()
            .items_start()
            .gap(px(th::S_16))
            .child(self.side(card, Side::Debit, cx))
            .child(self.side(card, Side::Credit, cx));
        kit::groups().child(columns).children(later)
    }

    fn side(&self, card: &Card, side: Side, cx: &mut Context<Self>) -> Div {
        let lines: Vec<&CardLine> = card.open.iter().filter(|l| l.side == side).collect();
        let mut picked = Vec::new();
        let rows: Vec<Vec<AnyElement>> = lines
            .iter()
            .enumerate()
            .map(|(row, line)| {
                let marked = self.selected.contains(&line.id);
                if marked {
                    picked.push((row, kit::RowState::Selected));
                }
                vec![
                    self.check(line.id, marked, cx),
                    kit::date(line.date).into_any_element(),
                    named(card, line.id).into_any_element(),
                    kit::money(line.amount).into_any_element(),
                ]
            })
            .collect();
        let content = if rows.is_empty() {
            kit::card().child(kit::empty(t("אין שורות פתוחות בצד הזה")))
        } else {
            let headers = ["", "תאריך", "אסמכתא", "סכום"].map(t).to_vec();
            // The last heading is not empty, so the first column is not taken for actions.
            kit::table_in(headers, &[0.3, 1.1, 1.4, 1.1], &[1, 3], rows, &picked)
        };
        kit::group(t(side.label()))
            .flex_1()
            .min_w(px(0.))
            .child(content)
    }

    fn check(&self, id: LineId, marked: bool, cx: &mut Context<Self>) -> AnyElement {
        let key = (id.entry as u64) << 16 | id.line as u64;
        kit::tabbable(div().id(("card-line", key)))
            .when_some(self.checks.get(&id), |d, focus| d.track_focus(focus))
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(th::S_4))
            .border_1()
            .border_color(th::line_strong())
            .bg(if marked { th::signal() } else { th::surface() })
            .cursor_pointer()
            .hover(|s| s.border_color(th::signal()))
            .children(marked.then(|| kit::icon(Icon::Check, 14., th::on_signal())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
            .into_any_element()
    }

    /// The sums of the selection and the button that matches it, pinned under the card.
    pub fn footer(&self, cx: &mut Context<Self>) -> Option<Div> {
        let Some(Ok(card)) = &self.card else {
            return None;
        };
        if self.tab != Tab::Match || card.open.is_empty() {
            return None;
        }
        let found = summary(&self.chosen());
        let total = |label: &str, amount| {
            kit::para(t(&format!("{label} {}", ltr(ils(amount))))).text_color(th::ink())
        };
        let tone = match found.verdict {
            Verdict::Waiting => Tone::Neutral,
            Verdict::Differs => Tone::Warn,
            Verdict::Balanced => Tone::Ok,
        };
        let button = if found.verdict == Verdict::Balanced {
            kit::button("card-match", t("התאם (F11)"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.mark(cx)))
        } else {
            kit::disabled_button("card-match", t("התאם (F11)"))
        };
        let clear = (!self.selected.is_empty()).then(|| {
            kit::button("card-match-clear", t("ניקוי הבחירה"), Variant::Subtle).on_click(
                cx.listener(|this, _, _, cx| {
                    this.forget();
                    cx.notify();
                }),
            )
        });
        let line = kit::row()
            .w_full()
            .max_w(px(th::PAGE_W))
            .mx_auto()
            .items_center()
            .gap(px(th::S_24))
            .child(total("חובה", found.debit))
            .child(total("זכות", found.credit))
            .child(kit::status(t(&found.message), tone))
            .child(div().flex_1())
            .children(clear)
            .child(button);
        let bar = div()
            .flex_none()
            .px(px(th::S_24))
            .py(px(th::S_12))
            .bg(th::surface())
            .border_t_1()
            .border_color(th::line())
            .child(line);
        Some(bar)
    }

    /// The matches of the card, newest first, each with its undo.
    fn matched(&self, card: &Card, cx: &mut Context<Self>) -> Div {
        if card.groups.is_empty() {
            return kit::empty_state(Icon::Book, t("אין בכרטיס התאמות רשומות"), None);
        }
        let reason = kit::card().child(kit::labelled(
            "סיבת הביטול (חובה כשיש בהתאמה שורה מתקופה סגורה)",
            div().w_full().child(self.reason.clone()),
        ));
        let groups = card.groups.iter().rev().map(|group| {
            let id = group.id;
            let rows = card
                .lines
                .iter()
                .filter(|l| group.lines.contains(&l.id))
                .map(|l| {
                    vec![
                        kit::date(l.date).into_any_element(),
                        named(card, l.id).into_any_element(),
                        div().child(t(l.side.label())).into_any_element(),
                        kit::money(l.amount).into_any_element(),
                    ]
                })
                .collect();
            let headers = ["תאריך", "אסמכתא", "צד", "סכום"].map(t).to_vec();
            let undo = kit::button(
                ("card-unmatch", id as u64),
                t("ביטול ההתאמה"),
                Variant::DangerQuiet,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.unmark(id, cx)));
            kit::group(t(&format!("התאמה {}", ltr(id.to_string()))))
                .child(kit::table(headers, &[1., 2., 0.7, 1.], &[0, 3], rows))
                .child(kit::row().justify_end().child(undo))
        });
        kit::groups().child(reason).children(groups)
    }
}

/// The reference of the line's entry over its description.
fn named(card: &Card, id: LineId) -> Div {
    let entry = card.entries.get(&id.entry);
    let reference = entry.map_or_else(String::new, |e| e.reference.clone());
    let description = entry
        .map(|e| e.description.as_str())
        .filter(|d| !d.is_empty());
    kit::col()
        .min_w(px(0.))
        .child(div().truncate().child(t(&reference)))
        .children(description.map(|d| kit::small(t(d)).truncate()))
}

/// The report's cells, with dates written as on the other screens.
fn report_text(cell: &Cell) -> String {
    match cell {
        Cell::Code(code) => match parse_date(code) {
            Ok(date) => ltr(day(date)),
            Err(_) => cell_text(cell),
        },
        _ => cell_text(cell),
    }
}

fn report(card: &Card) -> Div {
    let title = format!("נכון לתאריך {}", ltr(day(card.to)));
    let table = &card.report;
    if table.empty {
        let none = kit::empty_state(Icon::Book, t("אין מה להציג בדוח הזה"), None);
        return kit::group(t(&title)).child(none);
    }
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
    let widths = [1.3, 0.7, 1., 1.3, 1., 1.];
    kit::group(t(&title)).child(kit::table(headers, &widths, &figure_columns(table), rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(entry: i64, side: Side, amount: i64) -> CardLine {
        CardLine {
            id: LineId { entry, line: 1 },
            account: 1100,
            date: NaiveDate::from_ymd_opt(2026, 12, 30).unwrap(),
            status: EntryStatus::Open,
            side,
            amount,
            currency: None,
        }
    }

    #[test]
    fn only_a_balanced_two_sided_selection_may_be_matched() {
        assert_eq!(summary(&[]).verdict, Verdict::Waiting);
        let debit = line(1, Side::Debit, 10_000);
        let one = summary(std::slice::from_ref(&debit));
        assert_eq!(one.verdict, Verdict::Differs);
        assert!(one.message.contains("בזכות"));
        let short = summary(&[debit.clone(), line(2, Side::Credit, 9_999)]);
        assert_eq!(short.verdict, Verdict::Differs);
        let even = summary(&[debit, line(2, Side::Credit, 10_000)]);
        assert_eq!(
            (even.verdict, even.debit, even.credit),
            (Verdict::Balanced, 10_000, 10_000)
        );
    }
}
