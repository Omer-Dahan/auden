//! The first page inside a business: the cards and quick actions the book's home layout asks
//! for, over the latest documents, read from the registry and the book on every visit.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::path::Path;

use auden_core::aging::{Bucket, OpenEntry, aging, due_documents};
use auden_core::business::{BusinessNumber, VatStatus};
use auden_core::cheque::{ChequeDirection, ChequeStatus};
use auden_core::document::DocumentKind;
use auden_core::report::Period;
use auden_core::sales;
use auden_core::vat::vat_period;
use auden_store::{BookDb, BusinessDb, Document, HomeItem, HomeLayout};
use chrono::{Datelike, Days, NaiveDate};
use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Stateful, Window, div, prelude::*, px,
};

use crate::documents::{self, day, ils};
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::theme as th;

/// A figure, or why it could not be computed.
type Figure<T> = Result<T, String>;

/// How many documents the recent card lists.
const RECENT: usize = 5;
/// How many customers the largest debts card names.
const DEBTORS: usize = 3;
/// How far ahead the cheques card looks, in days.
const CHEQUE_DAYS: u64 = 30;

#[derive(Debug)]
pub struct Data {
    today: NaiveDate,
    pub layout: HomeLayout,
    /// What waits for an allocation number.
    waiting: Figure<Waiting>,
    /// The customers owing most, largest first: name and agorot.
    debtors: Figure<Vec<(String, i64)>>,
    /// Active received cheques falling due soon: how many and their sum.
    cheques: Figure<(usize, i64)>,
    /// Supplier invoices of the current month: how many and their sum before VAT.
    expenses: Figure<(usize, i64)>,
    /// What waits for money.
    open: Figure<Open>,
    overdue: Figure<Overdue>,
    /// Sales of the current month before VAT.
    income: Figure<i64>,
    /// VAT of the current month: positive is to be paid. `None` for an exempt dealer.
    vat: Figure<Option<i64>>,
    /// The newest documents, newest first.
    recent: Figure<Vec<Recent>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Waiting {
    /// Documents whose customer waits for a number.
    documents: usize,
    /// Supplier invoices without the number their input VAT depends on.
    inputs: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Open {
    documents: usize,
    customers: usize,
    /// In agorot.
    balance: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Overdue {
    amount: i64,
    /// Days since the due date of the oldest late document.
    days: i64,
}

#[derive(Debug)]
struct Recent {
    kind: DocumentKind,
    number: u32,
    date: NaiveDate,
    customer: String,
    total: i64,
    state: State,
}

/// Where a document stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Open,
    Late,
    Paid,
    /// Asks for no money: a quote, a delivery note.
    Issued,
    Cancelled,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            State::Open => "פתוח",
            State::Late => "באיחור",
            State::Paid => "שולם",
            State::Issued => "הופק",
            State::Cancelled => "מבוטל",
        }
    }

    fn tone(self) -> Tone {
        match self {
            State::Open => Tone::Accent,
            State::Late => Tone::Bad,
            State::Paid => Tone::Ok,
            State::Issued | State::Cancelled => Tone::Neutral,
        }
    }
}

pub fn load(db: &Path, book: Option<&str>, today: NaiveDate) -> Figure<Data> {
    read(db, book, today).map_err(|error| error.to_string())
}

fn read(db: &Path, book: Option<&str>, today: NaiveDate) -> Result<Data, Box<dyn Error>> {
    let number: BusinessNumber = book.ok_or("לא נבחר ספר לפתיחה")?.parse()?;
    let registry = BusinessDb::open(db)?;
    let business = registry.find_business(&number)?;
    let book = registry.open_book(&number)?;
    let month = vat_period(today.year(), Some(today.month()))?;
    let waiting = waiting(&book).map_err(|error| error.to_string());
    let entries = book
        .open_entries(None, Some(today))
        .map_err(|error| error.to_string());
    let open = entries.as_ref().map_err(Clone::clone).map(|open| {
        let customers: HashSet<i64> = open.iter().map(|entry| entry.item.customer).collect();
        Open {
            documents: open.len(),
            customers: customers.len(),
            balance: open.iter().map(|entry| entry.item.balance).sum(),
        }
    });
    let debtors = entries
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|open| debtors(&book, open).map_err(|error| error.to_string()));
    let cheques = cheques_due(&book, today);
    let expenses = book
        .list_expense_invoices(month.from(), month.to())
        .map(|found| {
            let sum = found.iter().map(|invoice| invoice.totals.subtotal).sum();
            (found.len(), sum)
        })
        .map_err(|error| error.to_string());
    let late = entries.map(|open| {
        let mut late = due_documents(&open, today);
        late.retain(|&(_, days)| days > 0);
        late
    });
    let overdue = overdue(&book, today).and_then(|amount| {
        let late = late.as_ref().map_err(Clone::clone)?;
        let days = late.first().map_or(0, |&(_, days)| days);
        Ok(Overdue { amount, days })
    });
    let recent = late.and_then(|late| recent(&book, &late).map_err(|error| error.to_string()));
    let income = book
        .sales(month)
        .map_err(|error| error.to_string())
        .and_then(|sold| {
            sales::totals(&sold)
                .map(|totals| totals.net)
                .map_err(|error| error.to_string())
        });
    let vat = match business.vat_status {
        VatStatus::Exempt => Ok(None),
        VatStatus::Liable => vat_due(&book, month).map(Some),
    };
    Ok(Data {
        today,
        layout: book.home_layout()?,
        debtors,
        cheques,
        expenses,
        open,
        overdue,
        income,
        vat,
        recent,
        waiting,
    })
}

fn waiting(book: &BookDb) -> Result<Waiting, Box<dyn Error>> {
    let allocations: HashMap<i64, _> = book
        .allocations()?
        .into_iter()
        .map(|entry| (entry.allocation.document, entry))
        .collect();
    let documents = documents::find(book, None, None, None)?
        .iter()
        .filter(|d| documents::waits_for_number(d, allocations.get(&d.id)))
        .count();
    let day = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap_or_default();
    let ever = Period::new(day(0, 1, 1), day(9999, 12, 31))?;
    Ok(Waiting {
        documents,
        inputs: book.unallocated_inputs(ever)?.count,
    })
}

fn names(book: &BookDb) -> Result<HashMap<i64, String>, auden_store::StoreError> {
    let cards = book.list_customers()?;
    Ok(cards
        .into_iter()
        .map(|card| (card.id, card.customer.name))
        .collect())
}

fn debtors(book: &BookDb, open: &[OpenEntry]) -> Result<Vec<(String, i64)>, Box<dyn Error>> {
    let mut owed = BTreeMap::<i64, i64>::new();
    for entry in open {
        *owed.entry(entry.item.customer).or_default() += entry.item.balance;
    }
    let mut owed: Vec<(i64, i64)> = owed.into_iter().filter(|&(_, sum)| sum > 0).collect();
    owed.sort_by_key(|&(_, sum)| Reverse(sum));
    let names = names(book)?;
    Ok(owed
        .into_iter()
        .take(DEBTORS)
        .map(|(id, sum)| (names.get(&id).cloned().unwrap_or_default(), sum))
        .collect())
}

fn cheques_due(book: &BookDb, today: NaiveDate) -> Figure<(usize, i64)> {
    let until = today + Days::new(CHEQUE_DAYS);
    let report = book
        .cheque_report(today, until)
        .map_err(|error| error.to_string())?;
    let count = report
        .months
        .iter()
        .filter(|month| month.direction == ChequeDirection::Received)
        .flat_map(|month| &month.cheques)
        .filter(|cheque| cheque.status == ChequeStatus::Active)
        .count();
    Ok((count, report.received_total))
}

/// The newest documents with their customers; `late` are the open ones past their due date.
fn recent(book: &BookDb, late: &[(OpenEntry, i64)]) -> Result<Vec<Recent>, Box<dyn Error>> {
    let names = names(book)?;
    let open = book.open_entries(None, None)?;
    let found = documents::find(book, None, None, None)?;
    Ok(found
        .into_iter()
        .take(RECENT)
        .map(|document| {
            let number = document.number.unwrap_or_default();
            let kind = document.content.kind;
            let same = |entry: &OpenEntry| entry.kind == kind && entry.number == number;
            Recent {
                kind,
                number,
                date: document.content.date,
                customer: names
                    .get(&document.content.customer)
                    .cloned()
                    .unwrap_or_default(),
                total: document.totals.total,
                state: state(
                    &document,
                    open.iter().any(same),
                    late.iter().any(|(entry, _)| same(entry)),
                ),
            }
        })
        .collect())
}

fn state(document: &Document, open: bool, late: bool) -> State {
    let asks_money = matches!(
        document.content.kind,
        DocumentKind::TaxInvoice
            | DocumentKind::InvoiceReceipt
            | DocumentKind::Proforma
            | DocumentKind::PadInvoice
    );
    match () {
        () if document.is_cancelled() => State::Cancelled,
        () if late => State::Late,
        () if open => State::Open,
        () if asks_money => State::Paid,
        () => State::Issued,
    }
}

fn vat_due(book: &BookDb, month: Period) -> Figure<i64> {
    let text = |error: auden_store::StoreError| error.to_string();
    let entries = book.list_entries(month.from(), month.to()).map_err(text)?;
    let accounts = book.list_accounts().map_err(text)?;
    let sort_codes = book.list_sort_codes().map_err(text)?;
    let vat_accounts = book.vat_accounts().map_err(text)?;
    auden_core::vat::vat_report(&accounts, &sort_codes, vat_accounts, &entries, month)
        .map(|report| report.net)
        .map_err(|error| error.to_string())
}

/// The aging report's debts that are past their due date.
fn overdue(book: &BookDb, today: NaiveDate) -> Figure<i64> {
    let text = |error: auden_store::StoreError| error.to_string();
    let items = book.open_items(None, Some(today)).map_err(text)?;
    let credits = book.credits(None, Some(today)).map_err(text)?;
    let report = aging(&items, &credits, today).map_err(|error| error.to_string())?;
    Ok(report.totals.total - report.totals.get(Bucket::NotDue))
}

fn amount(agorot: i64) -> String {
    ltr(ils(agorot))
}

/// The VAT report of a month is due on the 15th of the next one.
fn vat_due_date(today: NaiveDate) -> Option<NaiveDate> {
    let (year, month) = match today.month() {
        12 => (today.year() + 1, 1),
        month => (today.year(), month + 1),
    };
    NaiveDate::from_ymd_opt(year, month, 15)
}

/// The name a card goes by in the settings.
pub fn card_name(id: &str) -> &'static str {
    match id {
        "open_collect" => "פתוח לגבייה",
        "overdue" => "חוב בפיגור",
        "income_month" => "הכנסות החודש",
        "vat_due" => "מע\"מ לתשלום",
        "open_count" => "מסמכים פתוחים",
        "top_debtors" => "החייבים הגדולים",
        "cheques_due" => "צ'קים לפרעון",
        "expenses_month" => "הוצאות החודש",
        _ => "",
    }
}

pub fn action_name(id: &str) -> &'static str {
    match id {
        "new_invoice" => "חשבונית חדשה",
        "new_receipt" => "קבלה חדשה",
        "new_quote" => "הצעת מחיר חדשה",
        "new_expense" => "חשבונית הוצאה",
        "new_deposit" => "הפקדה חדשה",
        "reports" => "דוחות",
        "customers" => "לקוחות",
        _ => "",
    }
}

/// Whether the screen an action leads to is built.
pub fn action_built(id: &str) -> bool {
    !matches!(id, "new_quote" | "new_deposit")
}

fn enabled(items: &[HomeItem]) -> impl Iterator<Item = &'static str> {
    items.iter().filter(|item| item.enabled).map(|item| item.id)
}

/// The quick actions of `layout` in order, as buttons without a handler. The first one that leads
/// somewhere is the page's suggested action.
pub fn action_buttons(
    layout: &HomeLayout,
    element: impl Fn(&'static str) -> ElementId,
) -> Vec<(&'static str, Stateful<Div>)> {
    let first = enabled(&layout.actions).find(|id| action_built(id));
    enabled(&layout.actions)
        .map(|id| {
            let label = t(action_name(id));
            let button = if !action_built(id) {
                kit::disabled_button(element(id), label)
            } else if first == Some(id) {
                kit::button(element(id), label, Variant::Primary)
            } else {
                kit::button(element(id), label, Variant::Standard)
            };
            (id, button)
        })
        .collect()
}

/// The row the quick actions sit in: one line for the usual handful, wrapping rather than
/// squeeze the page title.
pub fn action_row() -> Div {
    kit::row()
        .flex_wrap()
        .justify_end()
        .max_w(px(720.))
        .gap(px(th::S_8))
}

/// What one card says.
struct Kpi {
    icon: Icon,
    label: &'static str,
    figure: String,
    sub: String,
    /// Further lines under the sub-line.
    more: Vec<String>,
    /// The figure and its sub-line are a problem to deal with.
    alarm: bool,
}

impl Kpi {
    /// A card whose figure may have failed; then the card says why.
    fn new<T>(
        icon: Icon,
        id: &'static str,
        value: &Figure<T>,
        show: impl FnOnce(&T) -> (String, String),
    ) -> Self {
        let (figure, sub) = match value {
            Ok(value) => show(value),
            Err(why) => ("לא חושב".to_owned(), why.clone()),
        };
        Kpi {
            icon,
            label: card_name(id),
            figure,
            sub,
            more: Vec::new(),
            alarm: false,
        }
    }
}

/// The card of the metric `id`.
fn kpi(data: &Data, id: &'static str) -> Option<Kpi> {
    Some(match id {
        "open_collect" => Kpi::new(Icon::Wallet, id, &data.open, |open| {
            let sub = match open.documents {
                0 => "חשבונית שטרם שולמה תופיע כאן".to_owned(),
                documents => format!("מסמכים: {documents} · לקוחות: {}", open.customers),
            };
            (amount(open.balance), sub)
        }),
        "overdue" => {
            let mut card = Kpi::new(Icon::Clock, id, &data.overdue, |late| {
                let sub = match late.days {
                    _ if late.amount <= 0 => "אין חוב בפיגור".to_owned(),
                    1 => "הוותיק ביותר: יום אחד".to_owned(),
                    days => format!("הוותיק ביותר: {days} ימים"),
                };
                (amount(late.amount), sub)
            });
            card.alarm = data.overdue.as_ref().is_ok_and(|late| late.amount > 0);
            card
        }
        "income_month" => Kpi::new(Icon::Chart, id, &data.income, |income| {
            let sub = match *income {
                0 => "חשבונית שתופק החודש תופיע כאן",
                _ => "לפני מע\"מ",
            };
            (amount(*income), sub.to_owned())
        }),
        "vat_due" => {
            let mut card = Kpi::new(Icon::Tag, id, &data.vat, |net| match net {
                None => ("אין דוח".to_owned(), "עוסק פטור לא מדווח".to_owned()),
                Some(net) => {
                    let due = vat_due_date(data.today).map(day).unwrap_or_default();
                    let sub = format!("להגשה עד {}", ltr(due));
                    (amount(net.saturating_abs()), sub)
                }
            });
            if matches!(data.vat, Ok(Some(net)) if net < 0) {
                card.label = "מע\"מ להחזר";
            }
            card
        }
        "open_count" => Kpi::new(Icon::Document, id, &data.open, |open| {
            let sub = match open.documents {
                0 => "חשבונית שטרם שולמה תופיע כאן".to_owned(),
                _ => format!("לקוחות: {}", open.customers),
            };
            (open.documents.to_string(), sub)
        }),
        "top_debtors" => {
            let mut card = Kpi::new(Icon::People, id, &data.debtors, |owed| match owed.first() {
                Some((name, sum)) => (amount(*sum), name.clone()),
                None => (amount(0), "אין חובות פתוחים".to_owned()),
            });
            if let Ok(owed) = &data.debtors {
                card.more = owed
                    .iter()
                    .skip(1)
                    .map(|(name, sum)| format!("{name}: {}", amount(*sum)))
                    .collect();
            }
            card
        }
        "cheques_due" => Kpi::new(Icon::Calendar, id, &data.cheques, |&(count, sum)| {
            let sub = match count {
                0 => "צ'ק שיירשם בקבלה יופיע כאן".to_owned(),
                _ => format!("צ'קים ב-{CHEQUE_DAYS} הימים הקרובים: {count}"),
            };
            (amount(sum), sub)
        }),
        "expenses_month" => Kpi::new(Icon::Page, id, &data.expenses, |&(count, sum)| {
            let sub = match count {
                0 => "חשבונית ספק מהחודש תופיע כאן".to_owned(),
                _ => format!("חשבוניות ספקים: {count} · לפני מע\"מ"),
            };
            (amount(sum), sub)
        }),
        _ => return None,
    })
}

fn kpi_card(kpi: Kpi) -> Div {
    let (ink, quiet) = if kpi.alarm {
        (th::danger(), th::danger())
    } else {
        (th::ink(), th::muted())
    };
    let head = kit::row()
        .items_center()
        .gap(px(th::S_8))
        .child(kit::icon(kpi.icon, 16., th::muted()))
        .child(kit::strong(t(kpi.label)));
    let line = |text: &str| kit::fill(kit::small(t(text))).text_color(quiet);
    cell(kit::card())
        .gap(px(th::S_4))
        .child(head)
        .child(
            kit::fill(div())
                .text_size(px(th::FS_28))
                .line_height(px(36.))
                .font_weight(FontWeight::BOLD)
                .font_features(th::tabular())
                .text_color(ink)
                .child(ltr(kpi.figure)),
        )
        .child(line(&kpi.sub))
        .children(kpi.more.iter().map(|text| line(text)))
}

/// A line of the waiting card: what waits, and the way to its list.
fn waiting_row(
    id: &'static str,
    text: String,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    kit::row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(th::S_12))
        .child(kit::status(t(&text), Tone::Warn))
        .child(kit::link(id, t("לרשימה")).on_click(open))
}

/// What waits for an allocation number; nothing when nothing does. It is no part of the chosen
/// cards: a customer who waits is shown whatever the layout says.
fn waiting_card(
    waiting: &Figure<Waiting>,
    documents: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    inputs: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Option<Div> {
    let waiting = match waiting {
        Ok(waiting) => *waiting,
        Err(why) => {
            let title = t("לא הצלחנו לבדוק את מספרי ההקצאה");
            return Some(kit::banner(Tone::Bad, title, Some(t(why))));
        }
    };
    if waiting.documents == 0 && waiting.inputs == 0 {
        return None;
    }
    let head = kit::row()
        .items_center()
        .gap(px(th::S_8))
        .child(kit::icon(Icon::Clock, 16., th::muted()))
        .child(kit::strong(t("מספרי הקצאה חסרים")));
    let documents = (waiting.documents > 0).then(|| {
        let text = format!("מסמכים שממתינים למספר הקצאה: {}", waiting.documents);
        waiting_row("home-waiting-documents", text, documents)
    });
    let inputs = (waiting.inputs > 0).then(|| {
        let text = format!("חשבוניות ספקים בלי מספר הקצאה: {}", waiting.inputs);
        waiting_row("home-waiting-inputs", text, inputs)
    });
    Some(kit::card().child(head).children(documents).children(inputs))
}

/// The cards of `layout` in order; an empty state when it shows neither a card nor an action, and
/// nothing when it shows actions only.
pub fn cards(data: &Data, layout: &HomeLayout, enable: Option<Stateful<Div>>) -> Option<Div> {
    let shown: Vec<Kpi> = enabled(&layout.cards)
        .filter_map(|id| kpi(data, id))
        .collect();
    if shown.is_empty() {
        return enabled(&layout.actions)
            .next()
            .is_none()
            .then(|| kit::empty_state(Icon::Home, t("כל הכרטיסים והפעולות כבויים"), enable));
    }
    let columns = columns(shown.len());
    let mut shown = shown.into_iter().peekable();
    let mut rows = Vec::new();
    while shown.peek().is_some() {
        let mut row: Vec<Div> = shown.by_ref().take(columns).map(kpi_card).collect();
        // Empty places keep a short last row in the columns of the ones above it.
        row.resize_with(columns, || cell(div()));
        let line = kit::row().flex_wrap().items_stretch().gap(px(th::S_12));
        rows.push(line.children(row));
    }
    Some(div().flex().flex_col().gap(px(th::S_12)).children(rows))
}

/// How many of `count` cards share a row, so that no card is left alone across the page.
fn columns(count: usize) -> usize {
    match count {
        0..=4 => count,
        5 | 6 => 3,
        _ => 4,
    }
}

/// One column of the card rows. No minimum of zero: a very long figure moves its card to a second
/// line instead of being cut.
fn cell(card: Div) -> Div {
    card.flex_grow(1.).flex_basis(px(180.))
}

fn recent_rows(recent: &[Recent]) -> Vec<Vec<AnyElement>> {
    recent
        .iter()
        .map(|document| {
            vec![
                div().child(t(document.kind.label())).into_any_element(),
                div()
                    .child(ltr(document.number.to_string()))
                    .into_any_element(),
                kit::date(document.date).into_any_element(),
                div().child(t(&document.customer)).into_any_element(),
                kit::money(document.total).into_any_element(),
                kit::status(t(document.state.label()), document.state.tone()).into_any_element(),
            ]
        })
        .collect()
}

fn recent_section(
    recent: &Figure<Vec<Recent>>,
    all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    first: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let link = kit::link("home-all-documents", t("לכל המסמכים")).on_click(all);
    let head = kit::row()
        .items_center()
        .justify_between()
        .child(kit::strong(t("מסמכים אחרונים")))
        .child(link);
    let list = match recent {
        Err(why) => kit::banner(Tone::Bad, t("לא הצלחנו לקרוא את המסמכים"), Some(t(why))),
        Ok(recent) if recent.is_empty() => kit::empty_state(
            Icon::Document,
            t("עדיין לא הופקו מסמכים"),
            Some(
                kit::button("home-first", t("הפקת המסמך הראשון"), Variant::Standard)
                    .on_click(first),
            ),
        ),
        Ok(recent) => {
            let headers = ["סוג", "מספר", "תאריך", "לקוח", "סכום", "סטטוס"].map(t);
            kit::table(
                headers.to_vec(),
                &[1.3, 0.7, 1.1, 2., 1.2, 0.9],
                &[2, 4],
                recent_rows(recent),
            )
        }
    };
    div()
        .flex()
        .flex_col()
        .gap(px(th::S_12))
        .child(head)
        .child(list)
}

/// What waits for a number and the chosen cards over the latest documents; `all` goes to the
/// documents page, `waiting` and `missing` to the lists of what waits.
pub fn body(
    data: &Figure<Data>,
    waiting: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    missing: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    first: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let data = match data {
        Ok(data) => data,
        Err(error) => {
            return kit::groups().child(kit::hero(
                Icon::Error,
                Tone::Bad,
                t("לא הצלחנו לפתוח את הספר"),
                t(error),
            ));
        }
    };
    kit::groups()
        .children(waiting_card(&data.waiting, waiting, missing))
        .children(cards(
            data,
            &data.layout,
            Some(
                kit::button("home-enable", t("להגדרות מסך הבית"), Variant::Primary)
                    .on_click(settings),
            ),
        ))
        .child(recent_section(&data.recent, all, first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use auden_store::{HomePreset, HomeSection};

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 28).unwrap()
    }

    fn demo(dir: &Path) -> Data {
        let source = crate::demo::create(dir, today()).unwrap();
        load(&source.db, source.book.as_deref(), today()).unwrap()
    }

    #[test]
    fn the_figures_come_from_the_book() {
        let dir = tempfile::tempdir().unwrap();
        let data = demo(dir.path());
        let open = data.open.as_ref().unwrap();
        assert_eq!((open.documents, open.customers), (3, 1));
        // The tax invoice of 10/12: 9,270 before VAT. The older proforma is past its 30 days.
        assert_eq!(data.income, Ok(927_000));
        assert_eq!(data.vat, Ok(Some(166_860)));
        // 40 days old on 30 days of credit.
        let overdue = Overdue {
            amount: 991_200,
            days: 10,
        };
        assert_eq!(data.overdue, Ok(overdue));
        let states: Vec<State> = data.recent.unwrap().iter().map(|d| d.state).collect();
        assert_eq!(states, [State::Open, State::Open, State::Late]);
        assert_eq!(vat_due_date(today()), NaiveDate::from_ymd_opt(2027, 1, 15));
    }

    #[test]
    fn every_metric_and_action_of_the_catalog_is_drawn() {
        let dir = tempfile::tempdir().unwrap();
        let data = demo(dir.path());
        for &id in HomeSection::Card.catalog() {
            let card = kpi(&data, id).unwrap();
            assert!(!card.label.is_empty(), "{id}");
            assert_ne!(card.figure, "לא חושב", "{id}: {}", card.sub);
        }
        for &id in HomeSection::Action.catalog() {
            assert!(!action_name(id).is_empty(), "{id}");
        }
        let debtors = data.debtors.unwrap();
        assert_eq!(debtors.len(), 1);
        assert_eq!(debtors[0].1, data.open.unwrap().balance);
    }

    #[test]
    fn the_saved_layout_is_the_one_shown() {
        let dir = tempfile::tempdir().unwrap();
        let source = crate::demo::create(dir.path(), today()).unwrap();
        let number = source.book.as_deref().unwrap();
        let mut layout = HomeLayout::preset(HomePreset::Accountant);
        layout
            .change(HomeSection::Card, "cheques_due", true, Some(1))
            .unwrap();
        let book = BusinessDb::open(&source.db)
            .unwrap()
            .open_book(&number.parse().unwrap())
            .unwrap();
        book.save_home_layout(&layout).unwrap();
        let data = load(&source.db, Some(number), today()).unwrap();
        let shown: Vec<&str> = enabled(&data.layout.cards).collect();
        assert_eq!(
            shown,
            ["cheques_due", "open_collect", "vat_due", "income_month"]
        );
    }

    #[test]
    fn what_waits_for_a_number_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            demo(dir.path()).waiting.unwrap(),
            Waiting {
                documents: 0,
                inputs: 0
            }
        );
        let other = tempfile::tempdir().unwrap();
        let source = crate::demo::create(other.path(), today()).unwrap();
        crate::demo::waiting(&source.db, source.book.as_deref().unwrap(), today()).unwrap();
        let data = load(&source.db, source.book.as_deref(), today()).unwrap();
        assert_eq!(
            data.waiting.unwrap(),
            Waiting {
                documents: 1,
                inputs: 1
            }
        );
    }

    #[test]
    fn no_card_is_left_alone_on_a_row() {
        for count in 1..=HomeSection::Card.catalog().len() {
            assert_ne!(count % columns(count), 1, "{count}");
        }
    }

    #[test]
    fn a_book_that_is_not_registered_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let source = crate::demo::create(dir.path(), today()).unwrap();
        assert!(load(&source.db, Some("123456782"), today()).is_err());
    }
}
