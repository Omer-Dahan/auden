//! Sales reports (דוחות מכירות) by month, customer and item, on screen and as a CSV file.

use std::path::{Path, PathBuf};

use auden_core::report::Period;
use auden_store::{ReportPeriod, ReportTable, SalesBy};
use chrono::{Datelike, NaiveDate};
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Window, div,
    prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::{day, find, parse_day};
use crate::field::Field;
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::reports::{cell_text, export_dir, figure_columns, open_book, period_text, write_csv};

const VIEWS: [SalesBy; 3] = [SalesBy::Month, SalesBy::Customer, SalesBy::Item];

fn name(by: SalesBy) -> &'static str {
    match by {
        SalesBy::Month => "לפי חודש",
        SalesBy::Customer => "לפי לקוח",
        SalesBy::Item => "לפי פריט",
    }
}

/// Names the view in the export file and in `AUDEN_DIALOG`.
fn slug(by: SalesBy) -> &'static str {
    match by {
        SalesBy::Month => "month",
        SalesBy::Customer => "customer",
        SalesBy::Item => "item",
    }
}

fn widths(by: SalesBy) -> &'static [f32] {
    match by {
        SalesBy::Month => &[1., 1., 1.2, 1., 1.2],
        SalesBy::Customer => &[2., 1.2, 1.],
        SalesBy::Item => &[0.8, 2.4, 0.8, 1.2],
    }
}

/// The period typed, or what is wrong with it.
fn period(from: &str, to: &str) -> Result<Period, String> {
    let typed = |text: &str| parse_day(text)?.ok_or_else(|| "יש למלא את התאריך".to_owned());
    Period::new(typed(from)?, typed(to)?).map_err(|e| e.to_string())
}

/// What was asked for: the view and the dates as typed.
#[derive(Clone, PartialEq, Eq)]
struct Query {
    by: SalesBy,
    from: String,
    to: String,
}

pub struct SalesReports {
    db: PathBuf,
    book: Option<String>,
    by: SalesBy,
    from: Entity<Field>,
    to: Entity<Field>,
    /// The query the table below was read for.
    shown: Option<Query>,
    table: Result<ReportTable, String>,
    /// What the last export did.
    exported: Option<Result<PathBuf, String>>,
    /// What the filters and the table are drawn in: the focus lands on its first control.
    area: FocusHandle,
    landing: bool,
}

fn date_field(date: NaiveDate, cx: &mut Context<SalesReports>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(true, cx));
    field.update(cx, |f, cx| f.set(&day(date), cx));
    cx.observe(&field, |this, _, cx| this.refresh(cx)).detach();
    field
}

impl SalesReports {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let today = chrono::Local::now().date_naive();
        let new_year = today.with_ordinal(1).unwrap_or(today);
        let mut this = SalesReports {
            db,
            book,
            by: SalesBy::Month,
            from: date_field(new_year, cx),
            to: date_field(today, cx),
            shown: None,
            table: Err(String::new()),
            exported: None,
            area: cx.focus_handle(),
            landing: true,
        };
        this.refresh(cx);
        this
    }

    /// Reads the report again when what was asked for has changed.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let text = |field: &Entity<Field>| field.read(cx).text().to_owned();
        let query = Query {
            by: self.by,
            from: text(&self.from),
            to: text(&self.to),
        };
        if self.shown.as_ref() != Some(&query) {
            self.exported = None;
            self.table = match &self.book {
                Some(book) => period(&query.from, &query.to).and_then(|period| {
                    open_book(&self.db, book)
                        .and_then(|book| book.sales_table(query.by, period))
                        .map_err(|e| e.to_string())
                }),
                None => Err(String::new()),
            };
            self.shown = Some(query);
        }
        cx.notify();
    }

    /// The book may have changed since the last visit.
    pub fn take_land(&mut self) -> Option<FocusHandle> {
        std::mem::take(&mut self.landing).then(|| self.area.clone())
    }

    /// Enter goes from one date to the next, Ctrl+Enter writes the CSV file.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let taken = match doc_new::form_key(event, cx) {
            Some(FormKey::Save) => {
                if self.table.as_ref().is_ok_and(|table| !table.empty) {
                    self.export(cx);
                }
                true
            }
            Some(FormKey::Next) => {
                let boxes = [&self.from, &self.to].map(|field| field.focus_handle(cx));
                doc_new::walk_boxes(&boxes, window, cx)
            }
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.landing = true;
        self.shown = None;
        self.refresh(cx);
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.visit(cx);
    }

    fn select(&mut self, by: SalesBy, cx: &mut Context<Self>) {
        self.by = by;
        self.refresh(cx);
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let (Some(book), Ok(table)) = (&self.book, &self.table) else {
            return;
        };
        let ReportPeriod::Range(p) = table.period else {
            return;
        };
        let file = format!("{book}-sales-{}-{}_{}.csv", slug(self.by), p.from(), p.to());
        self.exported =
            Some(write_csv(&export_dir(&self.db), &file, table).map_err(|e| e.to_string()));
        cx.notify();
    }

    /// `AUDEN_DIALOG=<view>[-export]`, for example `item-export`: picks the view and writes
    /// its CSV file.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        let (wanted, export) = match step.strip_suffix("-export") {
            Some(wanted) => (wanted, true),
            None => (step, false),
        };
        let Some(by) = VIEWS.into_iter().find(|&by| slug(by) == wanted) else {
            return;
        };
        self.select(by, cx);
        if export {
            self.export(cx);
        }
    }

    pub fn actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.table.as_ref().ok().filter(|table| !table.empty)?;
        let button = kit::button("sales-export", t("ייצוא CSV"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.export(cx)));
        Some(button.into_any_element())
    }

    pub fn body(&self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            let why = "דוחות המכירות יופיעו אחרי בחירת עסק";
            return div().child(kit::no_business(Icon::Tag, why));
        }
        let view = cx.entity();
        let tabs = kit::tabs(
            "sales-view",
            VIEWS.map(|by| t(name(by))).to_vec(),
            VIEWS.iter().position(|&by| by == self.by).unwrap_or(0),
            move |i, _, cx| view.update(cx, |this, cx| this.select(VIEWS[i], cx)),
        );
        let dated = |label: &str, field: &Entity<Field>| {
            kit::labelled(label, div().w(px(140.)).child(field.clone()))
        };
        let dates = kit::filter_bar()
            .child(dated("מתאריך", &self.from))
            .child(dated("עד תאריך", &self.to));
        let exported = self.exported.as_ref().map(|result| match result {
            Ok(path) => kit::banner(
                Tone::Ok,
                t("קובץ ה-CSV נשמר"),
                Some(ltr(path.display().to_string()).into()),
            ),
            Err(e) => kit::banner(Tone::Bad, t("קובץ ה-CSV לא נשמר"), Some(t(e))),
        });
        let groups = kit::groups()
            .track_focus(&self.area)
            .child(tabs)
            .child(kit::card().child(dates))
            .children(exported);
        match &self.table {
            Err(e) => groups.child(kit::banner(
                Tone::Bad,
                t("אי אפשר להציג את הדוח"),
                Some(t(e)),
            )),
            Ok(table) => {
                let title = format!("מכירות {} {}", name(self.by), period_text(table.period));
                let content = if table.empty {
                    self.nothing(cx)
                } else {
                    grid(self.by, table)
                };
                let note = kit::note(t(
                    "חשבוניות, זיכויים וביטולים. הצעות מחיר, הזמנות וטיוטות אינן נספרות",
                ));
                groups.child(kit::group(t(&title)).child(content).child(note))
            }
        }
    }
}

impl SalesReports {
    /// No sales to show: none in the whole book, or none between the typed dates.
    fn nothing(&self, cx: &mut Context<Self>) -> Div {
        let Some((first, last)) = self.book.as_deref().and_then(|b| sold(&self.db, b)) else {
            return kit::empty_state(
                Icon::Tag,
                t("עדיין אין מכירות בספר"),
                Some(kit::first_document("sales-first")),
            );
        };
        let clear =
            kit::clear_filter("sales-clear").on_click(cx.listener(move |this, _, _, cx| {
                this.from.update(cx, |f, cx| f.set(&day(first), cx));
                this.to.update(cx, |f, cx| f.set(&day(last), cx));
                this.refresh(cx);
            }));
        kit::no_results(t("אין מכירות בתקופה שנבחרה"), clear)
    }
}

/// The span of the book's documents, `None` when none of them is a sale.
fn sold(db: &Path, book: &str) -> Option<(NaiveDate, NaiveDate)> {
    let book = open_book(db, book).ok()?;
    let documents = find(&book, None, None, None).ok()?;
    let dates = || documents.iter().map(|d| d.content.date);
    let (first, last) = (dates().min()?, dates().max()?);
    let all = Period::new(first, last).ok()?;
    let table = book.sales_table(SalesBy::Month, all).ok()?;
    (!table.empty).then_some((first, last))
}

fn grid(by: SalesBy, table: &ReportTable) -> Div {
    let headers = table.headers.iter().map(|h| t(h)).collect();
    let rows = table
        .rows
        .iter()
        .map(|row| {
            row.cells
                .iter()
                .map(|cell| {
                    let text = cell_text(cell);
                    if row.summary {
                        kit::strong(text).into_any_element()
                    } else {
                        div().child(text).into_any_element()
                    }
                })
                .collect()
        })
        .collect();
    kit::table(headers, widths(by), &figure_columns(table), rows)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use auden_core::money::format_agorot;
    use auden_store::Cell;

    use super::*;

    /// What `auden report sales` prints for the period.
    fn cli(db: &Path, book: &str, by: SalesBy, period: Period) -> String {
        let output = Command::new(env!("CARGO"))
            .args(["run", "-q", "-p", "auden-cli", "--manifest-path"])
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
            .args(["--", "--db"])
            .arg(db)
            .args(["--book", book, "report", "sales", "--by", slug(by)])
            .args(["--from", &period.from().to_string()])
            .args(["--to", &period.to().to_string()])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    }

    /// The total row as the CLI writes it.
    fn total_line(table: &ReportTable) -> String {
        let total = table.rows.last().unwrap();
        assert!(total.summary);
        let cells: Vec<String> = total
            .cells
            .iter()
            .filter_map(|cell| match cell {
                Cell::Text(value) => Some(value.clone()),
                Cell::Code(value) => Some(value.clone()),
                Cell::Money(amount) => Some(format!("{} ₪", format_agorot(*amount))),
                Cell::Empty => None,
            })
            .collect();
        cells.join(" | ")
    }

    #[test]
    fn totals_on_demo_data_equal_the_cli_report() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let number = source.book.unwrap();
        let book = open_book(&source.db, &number).unwrap();
        let year = period("01/01/2026", "28/12/2026").unwrap();
        for by in VIEWS {
            let table = book.sales_table(by, year).unwrap();
            assert!(!table.empty, "{}", slug(by));
            assert_eq!(table.headers.len(), widths(by).len());
            let printed = cli(&source.db, &number, by, year);
            // The CLI leaves the columns without a total as blanks.
            let printed_total = printed
                .lines()
                .last()
                .unwrap()
                .split('|')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" | ");
            assert_eq!(total_line(&table), printed_total, "{printed}");
        }
        let month = book.sales_table(SalesBy::Month, year).unwrap();
        assert!(month.csv().contains("2026-12,1,9270.00,1668.60,10938.60"));
    }

    #[test]
    fn a_period_without_sales_is_empty_and_bad_dates_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let book = open_book(&source.db, &source.book.unwrap()).unwrap();
        let past = period("01/01/2020", "31/12/2020").unwrap();
        for by in VIEWS {
            assert!(book.sales_table(by, past).unwrap().empty);
        }
        assert!(period("31/12/2026", "01/01/2026").is_err());
        assert!(period("", "01/01/2026").is_err());
    }
}
