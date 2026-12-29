//! The first page inside a business: the four figures of the current period and the latest
//! documents, read from the registry and the book on every visit.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::Path;

use auden_core::aging::{Bucket, OpenEntry, aging, due_documents};
use auden_core::business::{BusinessNumber, VatStatus};
use auden_core::document::DocumentKind;
use auden_core::report::Period;
use auden_core::sales;
use auden_core::vat::vat_period;
use auden_store::{BookDb, BusinessDb, Document};
use chrono::{Datelike, NaiveDate};
use gpui::{AnyElement, App, ClickEvent, Div, FontWeight, Hsla, Window, div, prelude::*, px};

use crate::documents::{self, day, ils};
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::theme as th;

/// A figure, or why it could not be computed.
type Figure<T> = Result<T, String>;

/// How many documents the recent card lists.
const RECENT: usize = 5;

#[derive(Debug)]
pub struct Data {
    today: NaiveDate,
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

    fn color(self) -> Hsla {
        match self {
            State::Open => th::signal(),
            State::Late => th::danger(),
            State::Paid => th::ok(),
            State::Issued | State::Cancelled => th::muted(),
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
        open,
        overdue,
        income,
        vat,
        recent,
    })
}

/// The newest documents with their customers; `late` are the open ones past their due date.
fn recent(book: &BookDb, late: &[(OpenEntry, i64)]) -> Result<Vec<Recent>, Box<dyn Error>> {
    let names: HashMap<i64, String> = book
        .list_customers()?
        .into_iter()
        .map(|card| (card.id, card.customer.name))
        .collect();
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
    auden_core::vat::vat_report(&accounts, &sort_codes, &entries, month)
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

/// What one card says.
struct Kpi {
    icon: Icon,
    label: &'static str,
    figure: String,
    sub: String,
    /// The figure and its sub-line are a problem to deal with.
    alarm: bool,
}

impl Kpi {
    /// A card whose figure may have failed; then the card says why.
    fn new<T>(
        icon: Icon,
        label: &'static str,
        value: &Figure<T>,
        show: impl FnOnce(&T) -> (String, String),
    ) -> Self {
        let (figure, sub) = match value {
            Ok(value) => show(value),
            Err(why) => ("לא חושב".to_owned(), why.clone()),
        };
        Kpi {
            icon,
            label,
            figure,
            sub,
            alarm: false,
        }
    }
}

fn kpis(data: &Data) -> [Kpi; 4] {
    let open = Kpi::new(Icon::Wallet, "פתוח לגבייה", &data.open, |open| {
        let sub = format!("מסמכים: {} · לקוחות: {}", open.documents, open.customers);
        (amount(open.balance), sub)
    });
    let mut overdue = Kpi::new(Icon::Clock, "חוב בפיגור", &data.overdue, |late| {
        let sub = match late.days {
            _ if late.amount <= 0 => "אין חוב בפיגור".to_owned(),
            1 => "הוותיק ביותר: יום אחד".to_owned(),
            days => format!("הוותיק ביותר: {days} ימים"),
        };
        (amount(late.amount), sub)
    });
    overdue.alarm = data.overdue.as_ref().is_ok_and(|late| late.amount > 0);
    let income = Kpi::new(
        Icon::Chart,
        "הכנסות החודש",
        &data.income,
        |income| (amount(*income), "לפני מע\"מ".to_owned()),
    );
    let vat_label = match data.vat {
        Ok(Some(net)) if net < 0 => "מע\"מ להחזר",
        _ => "מע\"מ לתשלום",
    };
    let vat = Kpi::new(Icon::Tag, vat_label, &data.vat, |net| match net {
        None => ("אין דוח".to_owned(), "עוסק פטור לא מדווח".to_owned()),
        Some(net) => {
            let due = vat_due_date(data.today).map(day).unwrap_or_default();
            let sub = format!("להגשה עד {}", ltr(due));
            (amount(net.saturating_abs()), sub)
        }
    });
    [open, overdue, income, vat]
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
        .child(kit::icon(kpi.icon, 18., th::muted()))
        .child(kit::para(t(kpi.label)));
    // No minimum of zero: a very long figure moves its card to a second line instead of being cut.
    kit::card()
        .flex_grow(1.)
        .flex_basis(px(180.))
        .gap(px(th::S_4))
        .shadow(th::lift())
        .child(head)
        .child(
            kit::fill(div())
                .text_size(px(th::FS_28))
                .line_height(px(36.))
                .font_weight(FontWeight::BOLD)
                .text_color(ink)
                .child(ltr(kpi.figure)),
        )
        .child(kit::fill(kit::small(t(&kpi.sub))).text_color(quiet))
}

fn state_mark(state: State) -> Div {
    kit::row()
        .items_center()
        .gap(px(th::S_8))
        .child(
            div()
                .size(px(8.))
                .flex_none()
                .rounded_full()
                .bg(state.color()),
        )
        .child(div().text_color(state.color()).child(t(state.label())))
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
                div().child(ltr(day(document.date))).into_any_element(),
                div().child(t(&document.customer)).into_any_element(),
                div().child(amount(document.total)).into_any_element(),
                state_mark(document.state).into_any_element(),
            ]
        })
        .collect()
}

fn recent_section(
    recent: &Figure<Vec<Recent>>,
    all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let link = kit::button("home-all-documents", t("לכל המסמכים"), Variant::Subtle).on_click(all);
    let head = kit::row()
        .items_center()
        .justify_between()
        .child(kit::strong(t("מסמכים אחרונים")))
        .child(link);
    let list = match recent {
        Err(why) => kit::banner(Tone::Bad, t("לא הצלחנו לקרוא את המסמכים"), Some(t(why))),
        Ok(recent) if recent.is_empty() => kit::card().child(kit::empty_state(
            Icon::Document,
            t("עדיין לא הופקו מסמכים"),
            t("המסמך הראשון יופיע כאן אחרי ההפקה"),
        )),
        Ok(recent) => {
            let headers = ["סוג", "מספר", "תאריך", "לקוח", "סכום", "סטטוס"].map(t);
            kit::hover_table(
                headers.to_vec(),
                &[1.3, 0.7, 1.1, 2., 1.2, 0.9],
                recent_rows(recent),
            )
        }
    };
    div()
        .flex()
        .flex_col()
        .gap(px(th::S_4))
        .child(head)
        .child(list)
}

/// The four figures over the latest documents; `all` goes to the documents page.
pub fn body(
    data: &Figure<Data>,
    all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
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
    let cards = kit::row()
        .flex_wrap()
        .items_stretch()
        .gap(px(th::S_12))
        .children(kpis(data).map(kpi_card));
    kit::groups()
        .child(cards)
        .child(recent_section(&data.recent, all))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_book_that_is_not_registered_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let source = crate::demo::create(dir.path(), today()).unwrap();
        assert!(load(&source.db, Some("123456782"), today()).is_err());
    }
}
