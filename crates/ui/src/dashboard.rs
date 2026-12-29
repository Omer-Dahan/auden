//! The first page inside a business: how it stands in one sentence, its details, and the figures
//! of the current period, read from the registry and the book on every visit.

use std::error::Error;
use std::path::Path;

use auden_core::aging::{Bucket, aging};
use auden_core::business::{Business, BusinessNumber, VatStatus};
use auden_core::report::Period;
use auden_core::sales;
use auden_core::vat::vat_period;
use auden_store::{BookDb, BusinessDb};
use chrono::{Datelike, NaiveDate};
use gpui::{Div, SharedString, div, prelude::*, px};

use crate::documents::{day, ils};
use crate::kit::{self, Icon, Tone, ltr, t};
use crate::reports::MONTHS;
use crate::theme as th;

/// A figure, or why it could not be computed.
type Figure<T> = Result<T, String>;

#[derive(Debug)]
pub struct Data {
    business: Business,
    /// The year the current fiscal year started in.
    year: i32,
    today: NaiveDate,
    /// How many documents wait for money, and how much in agorot.
    open: Figure<(usize, i64)>,
    overdue: Figure<i64>,
    /// Sales of the current month before VAT.
    income: Figure<i64>,
    /// VAT of the current month: positive is to be paid. `None` for an exempt dealer.
    vat: Figure<Option<i64>>,
}

pub fn load(db: &Path, book: Option<&str>, today: NaiveDate) -> Figure<Data> {
    read(db, book, today).map_err(|error| error.to_string())
}

fn read(db: &Path, book: Option<&str>, today: NaiveDate) -> Result<Data, Box<dyn Error>> {
    let number: BusinessNumber = book.ok_or("לא נבחר ספר לפתיחה")?.parse()?;
    let registry = BusinessDb::open(db)?;
    let business = registry.find_business(&number)?;
    let book = registry.open_book(&number)?;
    let start = book.profile()?.fiscal_start_month;
    let month = vat_period(today.year(), Some(today.month()))?;
    let open = book
        .open_entries(None, Some(today))
        .map(|open| {
            let balance = open.iter().map(|entry| entry.item.balance).sum();
            (open.len(), balance)
        })
        .map_err(|error| error.to_string());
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
        year: today.year() - i32::from(today.month() < start),
        overdue: overdue(&book, today),
        business,
        today,
        open,
        income,
        vat,
    })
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

/// The business's situation in one sentence, and the tone it is said in.
fn sentence(data: &Data) -> (Tone, String) {
    let (count, balance) = match data.open {
        Ok(open) => open,
        Err(_) => {
            return (Tone::Bad, "לא ניתן לחשב את המסמכים הפתוחים".to_owned());
        }
    };
    let documents = match count {
        0 => return (Tone::Ok, "אין מסמכים שמחכים לתשלום".to_owned()),
        1 => "מסמך פתוח אחד".to_owned(),
        n => format!("{n} מסמכים פתוחים"),
    };
    let text = format!("{documents} בסך {}", amount(balance));
    match data.overdue {
        Ok(late) if late > 0 => (Tone::Warn, format!("{text}, מתוכם {} בפיגור", amount(late))),
        _ => (Tone::Accent, text),
    }
}

/// One line of the summary: what it is, the period it was computed for, and the number. A figure
/// that could not be computed says why in place of the period.
fn figure(title: &str, period: String, value: Figure<Option<String>>) -> Div {
    let row = kit::setting(t(title));
    let (row, value) = match value {
        Ok(Some(value)) => (row.sub(t(&period)), kit::value(value)),
        Ok(None) => (row.sub(t(&period)), kit::para(t("אין דוח"))),
        Err(why) => (
            row.err(Some(t(&format!("{period}: {why}")))),
            kit::para(t("לא חושב")),
        ),
    };
    row.end(value)
}

fn summary_rows(data: &Data) -> Vec<Div> {
    let month = format!(
        "{} {}",
        MONTHS[data.today.month() as usize],
        data.today.year()
    );
    let as_of = format!("נכון ל-{}", ltr(day(data.today)));
    let vat_title = match data.vat {
        Ok(Some(net)) if net > 0 => "מע\"מ לתשלום",
        Ok(Some(net)) if net < 0 => "מע\"מ להחזר",
        _ => "מע\"מ",
    };
    let vat_period = match data.vat {
        Ok(None) => format!("{month}: עוסק פטור לא מדווח"),
        _ => month.clone(),
    };
    let open_period = match data.open {
        Ok((count, _)) => format!("{as_of}, מסמכים: {count}"),
        Err(_) => as_of.clone(),
    };
    let money = |value: &Figure<i64>| value.clone().map(|v| Some(amount(v)));
    vec![
        figure(
            "יתרה פתוחה",
            open_period,
            data.open.clone().map(|(_, balance)| Some(amount(balance))),
        ),
        figure("חוב בפיגור", as_of, money(&data.overdue)),
        figure(
            "הכנסות החודש",
            format!("{month}, לפני מע\"מ"),
            money(&data.income),
        ),
        figure(
            vat_title,
            vat_period,
            data.vat
                .clone()
                .map(|net| net.map(|net| amount(net.saturating_abs()))),
        ),
    ]
}

fn detail_rows(data: &Data) -> Vec<Div> {
    let business = &data.business;
    let vat = match business.vat_status {
        VatStatus::Liable => "חייב במע\"מ",
        VatStatus::Exempt => "פטור ממע\"מ",
    };
    [
        ("שם", business.name.clone()),
        ("מספר", ltr(business.number.as_str())),
        ("סוג", business.kind.label().to_owned()),
        ("כתובת", business.address.clone()),
        ("טלפון", ltr(&business.phone)),
        ("דוא\"ל", ltr(&business.email)),
        ("מצב מע\"מ", vat.to_owned()),
        ("שנת מס", data.year.to_string()),
    ]
    .into_iter()
    .map(|(label, value)| {
        // An LTR wrapper around nothing is still nothing to read.
        let blank = value.chars().all(|c| matches!(c, '\u{202A}' | '\u{202C}'));
        let value: SharedString = t(if blank { "לא הוזן" } else { &value });
        let value = kit::para(value)
            .truncate()
            .when(!blank, |d| d.text_color(th::ink()));
        kit::setting(t(label)).end(value)
    })
    .collect()
}

/// The hero over the summary and the details, side by side.
pub fn body(data: &Figure<Data>) -> Div {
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
    let (tone, title) = sentence(data);
    let column = |title: &str, rows| {
        div()
            .flex_1()
            .min_w(px(0.))
            .child(kit::group(t(title)).child(kit::stack(rows)))
    };
    kit::groups()
        .child(kit::hero(
            Icon::Page,
            tone,
            t(&title),
            t(&format!(
                "נכון לתאריך {} · {}",
                ltr(day(data.today)),
                data.business.name
            )),
        ))
        .child(
            kit::row()
                .items_start()
                .gap(px(th::S_20))
                .child(column("סיכום", summary_rows(data)))
                .child(column("פרטי העסק", detail_rows(data))),
        )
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
        assert_eq!(data.year, 2026);
        assert_eq!(data.open.as_ref().unwrap().0, 3);
        // The tax invoice of 10/12: 9,270 before VAT. The older proforma is past its 30 days.
        assert_eq!(data.income, Ok(927_000));
        assert_eq!(data.vat, Ok(Some(166_860)));
        assert_eq!(data.overdue, Ok(991_200));
        let (tone, text) = sentence(&data);
        assert!(tone == Tone::Warn);
        assert!(text.starts_with("3 מסמכים פתוחים בסך "));
    }

    #[test]
    fn a_book_that_is_not_registered_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let source = crate::demo::create(dir.path(), today()).unwrap();
        assert!(load(&source.db, Some("123456782"), today()).is_err());
    }
}
