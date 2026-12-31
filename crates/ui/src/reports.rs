//! Reports (דוחות): trial balance, profit and loss, the periodic VAT report and the aging of
//! customer balances, on screen and as the CSV file the CLI writes.

use std::io::Write;
use std::path::{Path, PathBuf};

use auden_core::report::Period;
use auden_core::vat::vat_period;
use auden_store::{BookDb, BusinessDb, Cell, ReportPeriod, ReportTable, StoreError};
use chrono::{Datelike, NaiveDate};
use gpui::{
    Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Window, div, prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::{day, ils, parse_day};
use crate::field::Field;
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::kit::{Progress, Wording};
use crate::theme as th;

pub(crate) const MONTHS: [&str; 13] = [
    "כל השנה",
    "ינואר",
    "פברואר",
    "מרץ",
    "אפריל",
    "מאי",
    "יוני",
    "יולי",
    "אוגוסט",
    "ספטמבר",
    "אוקטובר",
    "נובמבר",
    "דצמבר",
];
/// How many years back the VAT report offers: the period books are kept for.
const YEARS: i32 = 8;
/// The CSV's aging headings are too long for seven columns on screen.
const AGING_HEADERS: [&str; 7] = [
    "לקוח",
    "טרם לפירעון",
    "1-30 ימים",
    "31-60 ימים",
    "61-90 ימים",
    "מעל 90 ימים",
    "סה\"כ",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    TrialBalance,
    ProfitAndLoss,
    Vat,
    Aging,
}

impl Kind {
    const ALL: [Self; 4] = [
        Self::TrialBalance,
        Self::ProfitAndLoss,
        Self::Vat,
        Self::Aging,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::TrialBalance => "מאזן בוחן",
            Self::ProfitAndLoss => "רווח והפסד",
            Self::Vat => "דוח מע\"מ תקופתי",
            Self::Aging => "גיול יתרות לקוחות",
        }
    }

    /// Names the report in the export file and in `AUDEN_DIALOG`.
    fn slug(self) -> &'static str {
        match self {
            Self::TrialBalance => "trial-balance",
            Self::ProfitAndLoss => "pnl",
            Self::Vat => "vat",
            Self::Aging => "aging",
        }
    }

    fn widths(self) -> &'static [f32] {
        match self {
            Self::TrialBalance => &[0.7, 1.8, 1.2, 1.2, 1.2, 0.8],
            Self::ProfitAndLoss => &[1.4, 0.7, 1.8, 1.2],
            Self::Vat => &[1.6, 1., 1.],
            Self::Aging => &[1.5, 1.1, 1., 1., 1., 1., 1.1],
        }
    }
}

/// What was asked for, as typed.
#[derive(Clone, PartialEq, Eq)]
struct Query {
    kind: Kind,
    from: String,
    to: String,
    as_of: String,
    year: i32,
    /// 0 is the whole year, otherwise the month's number.
    month: u32,
}

impl Query {
    /// The period asked for, or what is wrong with the typed dates.
    fn period(&self) -> Result<ReportPeriod, String> {
        let typed = |text: &str| parse_day(text)?.ok_or_else(|| "יש למלא את התאריך".to_owned());
        match self.kind {
            Kind::TrialBalance | Kind::ProfitAndLoss => {
                Period::new(typed(&self.from)?, typed(&self.to)?)
                    .map(ReportPeriod::Range)
                    .map_err(|e| e.to_string())
            }
            Kind::Vat => vat_period(self.year, (self.month > 0).then_some(self.month))
                .map(ReportPeriod::Range)
                .map_err(|e| e.to_string()),
            Kind::Aging => typed(&self.as_of).map(ReportPeriod::AsOf),
        }
    }
}

/// The first and last dates of the book's journal, `None` when it is empty.
fn movements(db: &Path, book: &str) -> Option<(NaiveDate, NaiveDate)> {
    // The store compares ISO text, so the open ends stay within four digit years.
    let from = NaiveDate::from_ymd_opt(0, 1, 1)?;
    let to = NaiveDate::from_ymd_opt(9999, 12, 31)?;
    let entries = open_book(db, book).ok()?.list_entries(from, to).ok()?;
    let dates = || entries.iter().map(|e| e.date);
    Some((dates().min()?, dates().max()?))
}

pub(crate) fn open_book(db: &Path, book: &str) -> Result<BookDb, StoreError> {
    BusinessDb::open(db)?.open_book(&book.parse()?)
}

fn read(book: &BookDb, kind: Kind, period: ReportPeriod) -> Result<ReportTable, StoreError> {
    match (kind, period) {
        (Kind::TrialBalance, ReportPeriod::Range(p)) => book.trial_balance_table(p),
        (Kind::ProfitAndLoss, ReportPeriod::Range(p)) => book.profit_and_loss_table(p),
        (Kind::Vat, ReportPeriod::Range(p)) => book.vat_table(p),
        (_, ReportPeriod::AsOf(date)) => book.aging_table(date),
        (Kind::Aging, ReportPeriod::Range(p)) => book.aging_table(p.to()),
    }
}

/// The period in words, as shown above the table.
pub(crate) fn period_text(period: ReportPeriod) -> String {
    match period {
        ReportPeriod::Range(p) => {
            format!("לתקופה מ-{} עד {}", ltr(day(p.from())), ltr(day(p.to())))
        }
        ReportPeriod::AsOf(date) => format!("נכון לתאריך {}", ltr(day(date))),
    }
}

fn file_name(book: &str, kind: Kind, period: ReportPeriod) -> String {
    let dates = match period {
        ReportPeriod::Range(p) => format!("{}_{}", p.from(), p.to()),
        ReportPeriod::AsOf(date) => date.to_string(),
    };
    format!("{book}-{}-{dates}.csv", kind.slug())
}

/// `AUDEN_EXPORT_DIR`, or a folder beside the registry.
pub(crate) fn export_dir(db: &Path) -> PathBuf {
    std::env::var_os("AUDEN_EXPORT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| db.with_file_name("exports"))
}

pub(crate) const CSV: Wording = Wording {
    busy: "מייצאים קובץ CSV…",
    done: "קובץ ה-CSV נשמר",
    failed: "קובץ ה-CSV לא נשמר",
};

pub(crate) fn write_csv(dir: &Path, name: &str, table: &ReportTable) -> std::io::Result<PathBuf> {
    write_text(dir, name, &table.csv())
}

pub(crate) fn write_text(dir: &Path, name: &str, text: &str) -> std::io::Result<PathBuf> {
    auden_store::create_data_dirs(dir)?;
    let path = dir.join(name);
    // The temp file is created with mode 0600 and replaces an earlier export atomically.
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(text.as_bytes())?;
    auden_store::share_with_group(file.path())?;
    file.persist(&path)?;
    Ok(path)
}

pub struct Reports {
    db: PathBuf,
    book: Option<String>,
    kind: Kind,
    from: Entity<Field>,
    to: Entity<Field>,
    as_of: Entity<Field>,
    year: i32,
    month: u32,
    this_year: i32,
    /// The query the table below was read for.
    shown: Option<Query>,
    table: Result<ReportTable, String>,
    /// What the last export did.
    exported: Option<Progress>,
    /// What the filters and the table are drawn in: the focus lands on its first control.
    area: FocusHandle,
    landing: bool,
}

fn date_field(date: NaiveDate, cx: &mut Context<Reports>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(true, cx));
    field.update(cx, |f, cx| f.set(&day(date), cx));
    cx.observe(&field, |this, _, cx| this.refresh(cx)).detach();
    field
}

impl Reports {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let today = chrono::Local::now().date_naive();
        let new_year = today.with_ordinal(1).unwrap_or(today);
        let mut this = Reports {
            db,
            book,
            kind: Kind::TrialBalance,
            from: date_field(new_year, cx),
            to: date_field(today, cx),
            as_of: date_field(today, cx),
            year: today.year(),
            month: today.month(),
            this_year: today.year(),
            shown: None,
            table: Err(String::new()),
            exported: None,
            area: cx.focus_handle(),
            landing: true,
        };
        this.refresh(cx);
        this
    }

    fn query(&self, cx: &gpui::App) -> Query {
        let text = |field: &Entity<Field>| field.read(cx).text().to_owned();
        Query {
            kind: self.kind,
            from: text(&self.from),
            to: text(&self.to),
            as_of: text(&self.as_of),
            year: self.year,
            month: self.month,
        }
    }

    /// Reads the report again when what was asked for has changed.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        if self.shown.as_ref() != Some(&query) {
            self.exported = None;
            self.table = match &self.book {
                Some(book) => query.period().and_then(|period| {
                    open_book(&self.db, book)
                        .and_then(|book| read(&book, query.kind, period))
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
                let boxes = [&self.from, &self.to, &self.as_of].map(|field| field.focus_handle(cx));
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

    fn export(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let (Some(book), Ok(table)) = (&self.book, &self.table) else {
            return;
        };
        let name = file_name(book, self.kind, table.period);
        let (dir, table) = (export_dir(&self.db), table.clone());
        let job = move || match write_csv(&dir, &name, &table) {
            Ok(path) => Ok(path.display().to_string()),
            Err(error) => Err(error.to_string()),
        };
        kit::in_background(self, job, |view| &mut view.exported, cx);
    }

    /// `AUDEN_DIALOG=<report>[-export]`, for example `vat-export`: picks the report and writes
    /// its CSV file.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        let (slug, export) = match step.strip_suffix("-export") {
            Some(slug) => (slug, true),
            None => (step, false),
        };
        let Some(kind) = Kind::ALL.into_iter().find(|k| k.slug() == slug) else {
            return;
        };
        self.kind = kind;
        self.refresh(cx);
        if export {
            self.export(cx);
        }
    }

    pub fn body(&self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            let why = "הדוחות יופיעו אחרי בחירת עסק";
            return div().child(kit::no_business(Icon::Pulse, why));
        }
        let groups = kit::groups()
            .track_focus(&self.area)
            .child(self.controls(cx));
        match &self.table {
            Err(e) => groups.child(kit::banner(
                Tone::Bad,
                t("אי אפשר להציג את הדוח"),
                Some(t(e)),
            )),
            Ok(table) => groups.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(th::S_12))
                    .child(self.statement(table, cx))
                    .children(self.exports(table, cx)),
            ),
        }
    }

    /// The report in its frame: title and period, the figures, and what they leave out.
    fn statement(&self, table: &ReportTable, cx: &mut Context<Self>) -> Div {
        let header = div()
            .px(px(th::S_16))
            .py(px(th::S_12))
            .flex()
            .flex_col()
            .gap(px(th::S_4))
            .border_b_1()
            .border_color(th::line())
            .child(kit::heading(t(self.kind.name())).text_size(px(th::FS_20)))
            .child(kit::fill(kit::small(t(&period_text(table.period)))));
        let content = if table.empty {
            unframed(self.nothing(table.period, cx))
        } else {
            unframed(grid(self.kind, table))
        };
        let note = match self.kind {
            Kind::TrialBalance => Some("תנועות התקופה בלבד, ללא יתרות פתיחה"),
            Kind::Aging => Some("הימים נספרים ממועד הפירעון"),
            _ => None,
        }
        .map(|text| {
            div()
                .px(px(th::S_16))
                .pb(px(th::S_8))
                .border_t_1()
                .border_color(th::line())
                .child(kit::note(t(text)))
        });
        kit::card()
            .p(px(0.))
            .gap(px(0.))
            .font_features(th::tabular())
            .child(header)
            .child(content)
            .children(note)
    }

    /// Taking the report out of the app, and how the last attempt went.
    fn exports(&self, table: &ReportTable, cx: &mut Context<Self>) -> Option<Div> {
        if table.empty {
            return None;
        }
        let csv = kit::button("report-export", t("ייצוא CSV"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.export(cx)));
        let state = self
            .exported
            .as_ref()
            .map(|state| kit::progress(state, &CSV));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(th::S_12))
                .child(kit::filter_bar().child(csv))
                .children(state),
        )
    }

    /// An empty report: a book with no movements, a period that misses them, or nothing to
    /// report even so.
    fn nothing(&self, period: ReportPeriod, cx: &mut Context<Self>) -> Div {
        let Some((first, last)) = self.book.as_deref().and_then(|b| movements(&self.db, b)) else {
            return kit::empty_state(
                Icon::Pulse,
                t("עדיין אין תנועות בספר"),
                Some(kit::first_document("report-first")),
            );
        };
        let today = chrono::Local::now().date_naive();
        let hides = match period {
            ReportPeriod::AsOf(date) => date != today,
            ReportPeriod::Range(p) => first < p.from() || last > p.to(),
        };
        if !hides {
            return kit::empty_state(Icon::Pulse, t("אין מה להציג בדוח הזה"), None);
        }
        let jump = kit::button(
            "report-clear",
            t("מעבר לתקופה עם נתונים"),
            Variant::Standard,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            match this.kind {
                Kind::Vat => {
                    this.year = last
                        .year()
                        .clamp(this.this_year - YEARS + 1, this.this_year);
                    this.month = 0;
                }
                Kind::Aging => this.as_of.update(cx, |f, cx| f.set(&day(today), cx)),
                Kind::TrialBalance | Kind::ProfitAndLoss => {
                    this.from.update(cx, |f, cx| f.set(&day(first), cx));
                    this.to.update(cx, |f, cx| f.set(&day(last), cx));
                }
            }
            this.refresh(cx);
        }));
        kit::no_results(t(&what_to_change(self.kind, first, last)), jump)
    }

    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        let selected = Kind::ALL.iter().position(|&k| k == self.kind).unwrap_or(0);
        let kind = kit::combo(
            "report-kind",
            kit::choices(Kind::ALL.map(|k| t(k.name()))),
            selected,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.kind = Kind::ALL[i];
                    this.refresh(cx);
                })
            },
        );
        let row = kit::filter_bar().child(kit::labelled("דוח", div().child(kind)));
        let dated = |label: &str, field: &Entity<Field>| {
            kit::labelled(label, div().w(px(140.)).child(field.clone()))
        };
        let row = match self.kind {
            Kind::TrialBalance | Kind::ProfitAndLoss => row
                .child(dated("מתאריך", &self.from))
                .child(dated("עד תאריך", &self.to)),
            Kind::Aging => row.child(dated("נכון לתאריך", &self.as_of)),
            Kind::Vat => {
                let view = cx.entity();
                let month = kit::combo(
                    "report-month",
                    kit::choices(MONTHS.map(t)),
                    self.month as usize,
                    move |i, _, cx| {
                        view.update(cx, |this, cx| {
                            this.month = i as u32;
                            this.refresh(cx);
                        })
                    },
                );
                let view = cx.entity();
                let newest = self.this_year;
                let year = kit::combo(
                    "report-year",
                    kit::choices((0..YEARS).map(|back| ltr((newest - back).to_string()).into())),
                    (newest - self.year) as usize,
                    move |i, _, cx| {
                        view.update(cx, |this, cx| {
                            this.year = newest - i as i32;
                            this.refresh(cx);
                        })
                    },
                );
                row.child(kit::labelled("חודש", div().child(month)))
                    .child(kit::labelled("שנה", div().child(year)))
            }
        };
        let show = kit::button("report-show", t("הצגת הדוח"), Variant::Primary).on_click(
            cx.listener(|this, _, _, cx| {
                // Reads again even for the same dates: the book may have changed meanwhile.
                this.shown = None;
                this.refresh(cx);
            }),
        );
        // The blank caption sets the button on the line of the fields.
        kit::card().child(row.child(kit::labelled("\u{a0}", div().child(show))))
    }
}

pub(crate) fn cell_text(cell: &Cell) -> String {
    match cell {
        Cell::Text(value) if value.is_empty() => String::new(),
        Cell::Text(value) => t(value).to_string(),
        Cell::Code(value) => ltr(value),
        Cell::Money(amount) => ltr(ils(*amount)),
        Cell::Empty => String::new(),
    }
}

/// The columns that hold amounts or other numbers in any row.
pub(crate) fn figure_columns(table: &ReportTable) -> Vec<usize> {
    let number = |cell: &Cell| matches!(cell, Cell::Money(_) | Cell::Code(_));
    (0..table.headers.len())
        .filter(|&i| {
            table
                .rows
                .iter()
                .any(|row| row.cells.get(i).is_some_and(number))
        })
        .collect()
}

/// Why a period shows nothing although the book has movements, and which field to change.
fn what_to_change(kind: Kind, first: NaiveDate, last: NaiveDate) -> String {
    let field = match kind {
        Kind::TrialBalance | Kind::ProfitAndLoss => "את „מתאריך” ו„עד תאריך”",
        Kind::Vat => "את החודש או את השנה",
        Kind::Aging => "את „נכון לתאריך”",
    };
    format!(
        "אין נתונים בתקופה שנבחרה. התנועות בספר הן מ-{} עד {}: יש לשנות {field}.",
        ltr(day(first)),
        ltr(day(last))
    )
}

/// A kit card set inside the report's frame, without a frame of its own.
fn unframed(card: Div) -> Div {
    card.border_0().shadow(Vec::new())
}

fn grid(kind: Kind, table: &ReportTable) -> Div {
    let headers = if kind == Kind::Aging {
        AGING_HEADERS.iter().map(|h| t(h)).collect()
    } else {
        table.headers.iter().map(|h| t(h)).collect()
    };
    // The last total is the bottom line: net profit, VAT to pay, the balance.
    let bottom = table.rows.iter().rposition(|row| row.summary);
    // The VAT table puts the input VAT without an allocation number right under its bottom line,
    // and only when there is some.
    let warned = bottom.filter(|_| kind == Kind::Vat).map(|n| n + 1);
    let rows = table
        .rows
        .iter()
        .enumerate()
        .map(|(n, row)| {
            row.cells
                .iter()
                .enumerate()
                .map(|(column, cell)| {
                    let text = cell_text(cell);
                    if Some(n) == warned && column == 0 {
                        kit::status(text.into(), Tone::Warn).into_any_element()
                    } else if row.summary {
                        kit::strong(text)
                            .font_features(th::tabular())
                            .when(Some(n) == bottom, |d| d.text_size(px(th::FS_16)))
                            .into_any_element()
                    } else {
                        div().child(text).into_any_element()
                    }
                })
                .collect()
        })
        .collect();
    kit::table(headers, kind.widths(), &figure_columns(table), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(book: &BookDb, kind: Kind, today: NaiveDate) -> ReportTable {
        let query = Query {
            kind,
            from: "01/01/2026".to_owned(),
            to: day(today),
            as_of: day(today),
            year: 2026,
            month: 0,
        };
        read(book, kind, query.period().unwrap()).unwrap()
    }

    #[test]
    fn sample_data_fills_every_report_and_exports_what_the_cli_writes() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let book = open_book(&source.db, &source.book.unwrap()).unwrap();
        for kind in Kind::ALL {
            let report = table(&book, kind, today);
            assert!(!report.empty, "{}", kind.slug());
            assert_eq!(report.headers.len(), kind.widths().len());
            for row in &report.rows {
                assert_eq!(row.cells.len(), report.headers.len());
            }
            let path = write_csv(&dir.path().join("exports"), kind.slug(), &report).unwrap();
            let written = std::fs::read_to_string(path).unwrap();
            let cli = match report.period {
                ReportPeriod::Range(p) if kind == Kind::TrialBalance => book.trial_balance_csv(p),
                ReportPeriod::Range(p) if kind == Kind::ProfitAndLoss => {
                    book.profit_and_loss_csv(p)
                }
                ReportPeriod::Range(p) => book.vat_csv(p),
                ReportPeriod::AsOf(date) => book.aging_csv(date),
            };
            assert!(written.starts_with('\u{feff}'));
            assert_eq!(written, cli.unwrap());
        }
        let vat = table(&book, Kind::Vat, today).csv();
        assert!(vat.contains("עסקאות חייבות,9270.00,1668.60,2026-01-01,2026-12-31"));
    }

    #[test]
    fn a_period_without_movements_is_empty_and_bad_dates_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let book = open_book(&source.db, &source.book.unwrap()).unwrap();
        let past = vat_period(2020, None).unwrap();
        assert!(book.vat_table(past).unwrap().empty);
        assert!(book.trial_balance_table(past).unwrap().empty);
        assert!(book.profit_and_loss_table(past).unwrap().empty);
        assert!(book.aging_table(past.to()).unwrap().empty);

        let query = Query {
            kind: Kind::TrialBalance,
            from: "31/12/2026".to_owned(),
            to: "01/01/2026".to_owned(),
            as_of: String::new(),
            year: 2026,
            month: 1,
        };
        assert!(query.period().is_err());
    }
}
