//! The annual donor summary (ריכוז תרומות): each donor's receipts of a tax year, the CSV file
//! of them all, and a letter per donor.

use std::path::PathBuf;

use auden_core::print::{Mark, NOT_A_RECEIPT};
use auden_store::{DonorSummary, PrintSource};
use chrono::Datelike;
use gpui::{AnyElement, Context, Div, Entity, div, prelude::*, px};

use crate::documents::{day, ils};
use crate::field::Field;
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::print_action;
use crate::reports::{export_dir, open_book, write_csv};

const HEADERS: [&str; 6] = [
    "קבלה",
    "תאריך",
    "אמצעי תשלום",
    "מספר דיווח",
    "סעיף 46",
    "סכום",
];
const WIDTHS: [f32; 6] = [1., 1.1, 1.4, 1.3, 0.7, 1.2];
/// The columns of numbers: the receipt, its date and its amount.
const FIGURES: [usize; 3] = [0, 1, 5];

/// What was asked for: the year as typed.
fn parse_year(text: &str) -> Result<i32, String> {
    match text.trim().parse() {
        Ok(year @ 1900..=2200) => Ok(year),
        _ => Err("יש להקליד שנת מס בארבע ספרות".to_owned()),
    }
}

pub struct DonorSummaries {
    db: PathBuf,
    book: Option<String>,
    year: Entity<Field>,
    /// Part of a donor's name, empty for all of them.
    donor: Entity<Field>,
    /// The year the donors below were read for.
    shown: Option<String>,
    donors: Result<(i32, Vec<DonorSummary>), String>,
    /// What the last export did.
    exported: Option<Result<PathBuf, String>>,
    printed: Option<print_action::Outcome>,
}

impl DonorSummaries {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let year = cx.new(|cx| Field::new(true, cx));
        let this_year = chrono::Local::now().date_naive().year();
        year.update(cx, |f, cx| f.set(&this_year.to_string(), cx));
        cx.observe(&year, |this, _, cx| this.refresh(cx)).detach();
        let donor = cx.new(|cx| Field::new(false, cx));
        cx.observe(&donor, |_, _, cx| cx.notify()).detach();
        let mut this = DonorSummaries {
            db,
            book,
            year,
            donor,
            shown: None,
            donors: Err(String::new()),
            exported: None,
            printed: None,
        };
        this.refresh(cx);
        this
    }

    /// Reads the summary again when the year has changed.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let typed = self.year.read(cx).text().to_owned();
        if self.shown.as_ref() != Some(&typed) {
            self.exported = None;
            self.printed = None;
            self.donors = match &self.book {
                Some(book) => parse_year(&typed).and_then(|year| {
                    open_book(&self.db, book)
                        .and_then(|book| book.donor_summaries(year, None))
                        .map(|donors| (year, donors))
                        .map_err(|e| e.to_string())
                }),
                None => Err(String::new()),
            };
            self.shown = Some(typed);
        }
        cx.notify();
    }

    /// The book may have changed since the last visit.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.refresh(cx);
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.donor.update(cx, |f, cx| f.set("", cx));
        self.visit(cx);
    }

    /// The donors whose name holds what was typed.
    fn listed<'a>(&self, donors: &'a [DonorSummary], cx: &Context<Self>) -> Vec<&'a DonorSummary> {
        let wanted = self.donor.read(cx).text().trim();
        donors.iter().filter(|d| d.name.contains(wanted)).collect()
    }

    /// Writes the CSV file of the year, of one donor when the filter leaves only one.
    fn export(&mut self, cx: &mut Context<Self>) {
        let (Some(book), Ok((year, donors))) = (&self.book, &self.donors) else {
            return;
        };
        let listed = self.listed(donors, cx);
        let only = match listed.as_slice() {
            [one] if donors.len() > 1 => Some(one.customer),
            _ => None,
        };
        let file = match only {
            Some(customer) => format!("{book}-donations-{year}-{customer}.csv"),
            None => format!("{book}-donations-{year}.csv"),
        };
        let written = open_book(&self.db, book)
            .and_then(|book| book.donor_table(*year, only))
            .map_err(|e| e.to_string())
            .and_then(|table| {
                write_csv(&export_dir(&self.db), &file, &table).map_err(|e| e.to_string())
            });
        self.exported = Some(written);
        cx.notify();
    }

    /// `AUDEN_DIALOG=sample[-export]`, on the demo only: issues a few donations of this year
    /// first, and with the suffix writes the CSV file.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        let Some(book) = &self.book else { return };
        if !step.starts_with("sample") {
            return;
        }
        if let Err(error) = crate::demo::donations(&self.db, book) {
            self.donors = Err(error.to_string());
            return;
        }
        self.visit(cx);
        if step.ends_with("-export") {
            self.export(cx);
        }
    }

    pub fn actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, donors) = self.donors.as_ref().ok()?;
        if self.listed(donors, cx).is_empty() {
            return None;
        }
        let button = kit::button("donations-export", t("ייצוא CSV"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.export(cx)));
        Some(button.into_any_element())
    }

    pub fn body(&self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            let why = "ריכוז התרומות יופיע אחרי בחירת עסק";
            return div().child(kit::no_business(Icon::Wallet, why));
        }
        let typed = |label: &str, width: f32, field: &Entity<Field>| {
            kit::labelled(label, div().w(px(width)).child(field.clone()))
        };
        let filters = kit::filter_bar()
            .child(typed("שנת מס", 100., &self.year))
            .child(typed("תורם", 220., &self.donor));
        let exported = self.exported.as_ref().map(|result| match result {
            Ok(path) => kit::banner(
                Tone::Ok,
                t("קובץ ה-CSV נשמר"),
                Some(ltr(path.display().to_string()).into()),
            ),
            Err(e) => kit::banner(Tone::Bad, t("קובץ ה-CSV לא נשמר"), Some(t(e))),
        });
        let groups = kit::groups()
            .child(kit::card().child(filters))
            .children(exported)
            .children(self.printed.as_ref().map(print_action::banner));
        match &self.donors {
            Err(e) => groups.child(kit::banner(
                Tone::Bad,
                t("אי אפשר להציג את הריכוז"),
                Some(t(e)),
            )),
            Ok((year, donors)) if donors.is_empty() => groups.child(kit::empty_state(
                Icon::Wallet,
                t(&format!("אין תרומות בשנת המס {year}")),
                None,
            )),
            Ok((year, donors)) => {
                let listed = self.listed(donors, cx);
                if listed.is_empty() {
                    let clear = kit::clear_filter("donations-clear").on_click(
                        cx.listener(|this, _, _, cx| this.donor.update(cx, |f, cx| f.set("", cx))),
                    );
                    return groups.child(kit::no_results(t("אין תורם בשם הזה"), clear));
                }
                let total: i64 = listed.iter().map(|d| d.total()).sum();
                let approved: i64 = listed.iter().map(|d| d.approved_total()).sum();
                let sum = format!(
                    "תורמים: {}, סה\"כ תרומות {}, מזה לפי סעיף 46 {}",
                    listed.len(),
                    ltr(ils(total)),
                    ltr(ils(approved)),
                );
                let mut groups = groups.child(kit::card().child(kit::strong(t(&sum))));
                for donor in listed {
                    groups = groups.child(self.donor_group(*year, donor, cx));
                }
                let note = format!(
                    "שנת המס נקבעת לפי יום התשלום, ושיק דחוי שייך לשנת הפירעון. \
                     קבלות מבוטלות אינן נספרות. המכתב לתורם הוא {NOT_A_RECEIPT}"
                );
                groups.child(kit::note(t(&note)))
            }
        }
    }

    fn donor_group(&self, year: i32, donor: &DonorSummary, cx: &mut Context<Self>) -> Div {
        let rows = donor
            .lines
            .iter()
            .map(|line| {
                [
                    ltr(line.receipt.to_string()),
                    ltr(day(line.date)),
                    t(&line.methods).to_string(),
                    t(line.report_text()).to_string(),
                    t(line.approval_text()).to_string(),
                    ltr(ils(line.amount)),
                ]
                .into_iter()
                .map(|text| div().child(text).into_any_element())
                .collect()
            })
            .collect();
        let headers = HEADERS.iter().map(|h| t(h)).collect();
        let title = match &donor.id_number {
            Some(id) => format!("{} · {}", donor.name, ltr(id)),
            None => donor.name.clone(),
        };
        let total = format!("סה\"כ לתורם {}", ltr(ils(donor.total())));
        let target = (
            self.db.clone(),
            self.book.clone().unwrap_or_default(),
            PrintSource::DonorSummary {
                customer: donor.customer,
                year,
            },
            Mark::Letter,
        );
        let letter = print_action::button(
            ("donor-letter", donor.customer.unsigned_abs()),
            ("שמירת מכתב", Variant::Standard),
            target,
            |this: &mut Self, outcome| this.printed = Some(outcome),
            cx,
        );
        let footer = kit::row()
            .items_center()
            .justify_between()
            .child(kit::strong(t(&total)))
            .child(letter);
        kit::group(t(&title))
            .child(kit::table(headers, &WIDTHS, &FIGURES, rows))
            .child(footer.pt(px(crate::theme::S_8)))
    }
}
