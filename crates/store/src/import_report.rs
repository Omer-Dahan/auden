//! What an import did or would do, as numbers and as the report text that is saved with a run.
//! The command line prints the text and the screen lays out the numbers.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use auden_core::account::Side;
use auden_core::import::{ImportBatch, Issue, Section, Severity};
use auden_core::money::format_agorot;
use auden_core::report::Period;
use chrono::{Datelike, NaiveDate};

use crate::{BookDb, Plan, RowAction, StoreError};

/// The sections of a batch in the order they are applied, with their names.
const SECTIONS: [(Section, &str); 11] = [
    (Section::SortCode, "קודי מיון"),
    (Section::Account, "חשבונות"),
    (Section::Project, "פרויקטים"),
    (Section::Customer, "כרטיסים"),
    (Section::CustomerAccount, "חשבונות כרטיסים"),
    (Section::Item, "פריטים"),
    (Section::BankAccount, "חשבונות בנק"),
    (Section::Opening, "יתרות פתיחה"),
    (Section::Entry, "פקודות יומן"),
    (Section::Document, "מסמכים"),
    (Section::Receipt, "קבלות"),
];

pub fn section_name(section: Section) -> &'static str {
    SECTIONS
        .iter()
        .find(|(known, _)| *known == section)
        .map_or("מקור", |(_, name)| name)
}

fn section_len(batch: &ImportBatch, section: Section) -> usize {
    match section {
        Section::Source => 0,
        Section::SortCode => batch.sort_codes.len(),
        Section::Account => batch.accounts.len(),
        Section::Project => batch.projects.len(),
        Section::Customer => batch.customers.len(),
        Section::CustomerAccount => batch.customer_accounts.len(),
        Section::Item => batch.items.len(),
        Section::BankAccount => batch.bank_accounts.len(),
        Section::Opening => batch.openings.len(),
        Section::Entry => batch.entries.len(),
        Section::Document => batch.documents.len(),
        Section::Receipt => batch.receipts.len(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionCount {
    pub section: Section,
    pub read: usize,
    pub added: usize,
    /// Imported before with the same content.
    pub skipped: usize,
}

impl SectionCount {
    pub fn rejected(&self) -> usize {
        self.read - self.added - self.skipped
    }
}

/// The counts of every section the batch has rows in.
pub fn section_counts(batch: &ImportBatch, plan: &Plan) -> Vec<SectionCount> {
    SECTIONS
        .iter()
        .filter_map(|&(section, _)| {
            let read = section_len(batch, section);
            let of = |action| {
                plan.rows
                    .iter()
                    .filter(|row| row.section == section && row.action == action)
                    .count()
            };
            (read > 0).then(|| SectionCount {
                section,
                read,
                added: of(RowAction::Create),
                skipped: of(RowAction::Skip),
            })
        })
        .collect()
}

/// Money of a batch or of the book over the same years, in agorot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportTotals {
    pub opening_debit: i128,
    pub opening_credit: i128,
    /// The debit side of the journal movements.
    pub movements: i128,
    pub documents: i128,
    pub receipts: i128,
}

impl ImportTotals {
    pub fn of(batch: &ImportBatch) -> Self {
        let openings = |side| -> i128 {
            batch
                .openings
                .iter()
                .filter(|row| row.value.side == side)
                .map(|row| i128::from(row.value.amount))
                .sum()
        };
        Self {
            opening_debit: openings(Side::Debit),
            opening_credit: openings(Side::Credit),
            movements: batch
                .entries
                .iter()
                .flat_map(|row| &row.value.lines)
                .filter(|line| line.side == Side::Debit)
                .map(|line| i128::from(line.amount))
                .sum(),
            documents: batch
                .documents
                .iter()
                .map(|row| i128::from(row.value.total))
                .sum(),
            receipts: batch
                .receipts
                .iter()
                .flat_map(|row| &row.value.payments)
                .map(|payment| i128::from(payment.amount))
                .sum(),
        }
    }
}

/// The closing balance of one account of the source next to the one in the book, debit positive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BalanceRow {
    pub code: u32,
    pub source: i128,
    pub book: Option<i64>,
}

impl BalanceRow {
    pub fn matches(&self) -> bool {
        self.book.map(i128::from) == Some(self.source)
    }
}

/// From the first to the last year of the movements. `year` is used when there are none.
fn years_of(batch: &ImportBatch, year: i32) -> Result<Period, StoreError> {
    let mut years = BTreeSet::from([year]);
    years.extend(batch.entries.iter().map(|row| row.value.date.year()));
    years.extend(batch.openings.iter().map(|row| row.value.year));
    let first = years.first().copied().unwrap_or(year);
    let last = years.last().copied().unwrap_or(year);
    let from = NaiveDate::from_ymd_opt(first, 1, 1).unwrap_or(NaiveDate::MIN);
    let to = NaiveDate::from_ymd_opt(last, 12, 31).unwrap_or(NaiveDate::MAX);
    Ok(Period::new(from, to)?)
}

impl BookDb {
    /// What the book holds now over the years of the batch, to set beside [`ImportTotals::of`].
    pub fn import_book_totals(
        &self,
        batch: &ImportBatch,
        year: i32,
    ) -> Result<ImportTotals, StoreError> {
        let dates = batch
            .documents
            .iter()
            .map(|row| row.value.date)
            .chain(batch.receipts.iter().map(|row| row.value.date));
        let period = years_of(batch, year)?;
        let (mut from, mut to) = (period.from(), period.to());
        for date in dates {
            from = from.min(date);
            to = to.max(date);
        }
        let trial = self.opened_trial_balance(period)?;
        let mut totals = ImportTotals {
            opening_debit: i128::from(trial.opening.debit),
            opening_credit: i128::from(trial.opening.credit),
            movements: i128::from(trial.totals.debit),
            ..ImportTotals::default()
        };
        let kinds: BTreeSet<&str> = batch
            .documents
            .iter()
            .map(|r| r.value.kind.code())
            .collect();
        for kind in kinds.into_iter().filter_map(|code| code.parse().ok()) {
            for document in self.list_documents(kind, from, to)? {
                if document.number.is_some() && document.cancelled_on.is_none() {
                    totals.documents += i128::from(document.totals.total);
                }
            }
        }
        if !batch.receipts.is_empty() {
            for receipt in self.list_receipts(from, to)? {
                if receipt.cancelled_on.is_none() {
                    totals.receipts += i128::from(receipt.total);
                }
            }
        }
        Ok(totals)
    }

    /// Every account the batch speaks of, against the trial balance of the book.
    pub fn import_balances(
        &self,
        batch: &ImportBatch,
        year: i32,
    ) -> Result<Vec<BalanceRow>, StoreError> {
        let mut source = BTreeMap::<u32, i128>::new();
        for row in &batch.accounts {
            source.insert(row.value.code, 0);
        }
        let signed = |side, amount: i64| match side {
            Side::Debit => i128::from(amount),
            Side::Credit => -i128::from(amount),
        };
        for row in &batch.openings {
            *source.entry(row.value.account).or_default() +=
                signed(row.value.side, row.value.amount);
        }
        for row in &batch.entries {
            for line in &row.value.lines {
                *source.entry(line.account).or_default() += signed(line.side, line.amount);
            }
        }
        let found: BTreeMap<u32, i64> = self
            .opened_trial_balance(years_of(batch, year)?)?
            .rows
            .into_iter()
            .map(|(_, row)| (row.code, row.balance))
            .collect();
        Ok(source
            .into_iter()
            .map(|(code, source)| BalanceRow {
                code,
                source,
                book: found.get(&code).copied(),
            })
            .collect())
    }
}

/// An amount of agorot, or `?` when it does not fit the book's money.
pub fn import_money(agorot: i128) -> String {
    i64::try_from(agorot).map_or_else(|_| "?".to_owned(), format_agorot)
}

pub fn counts_text(batch: &ImportBatch, plan: &Plan) -> String {
    let mut text = "ישות | נקראו | נוספו | דולגו | נדחו\n".to_owned();
    for count in section_counts(batch, plan) {
        let _ = writeln!(
            text,
            "{} | {} | {} | {} | {}",
            section_name(count.section),
            count.read,
            count.added,
            count.skipped,
            count.rejected()
        );
    }
    text
}

pub fn totals_text(batch: &ImportBatch) -> String {
    let totals = ImportTotals::of(batch);
    format!(
        "סה\"כ יתרות פתיחה: חובה {}, זכות {}\nסה\"כ תנועות יומן: {}\n\
         סה\"כ מסמכים: {}\nסה\"כ קבלות: {}\n",
        import_money(totals.opening_debit),
        import_money(totals.opening_credit),
        import_money(totals.movements),
        import_money(totals.documents),
        import_money(totals.receipts),
    )
}

pub fn validation_text(issues: &[Issue]) -> String {
    let count = |severity| issues.iter().filter(|i| i.severity == severity).count();
    format!(
        "בדיקות: חוסמות {}, שונות מהמקור {}, כפולות {}, אזהרות {}\n",
        count(Severity::Blocking),
        count(Severity::Difference),
        count(Severity::Duplicate),
        count(Severity::Warning),
    )
}

fn balances_text(rows: &[BalanceRow]) -> String {
    let mut text = "מאזן בוחן מול המקור:\nחשבון | מקור | ספר | התאמה\n".to_owned();
    for row in rows {
        let _ = writeln!(
            text,
            "{} | {} | {} | {}",
            row.code,
            import_money(row.source),
            row.book
                .map_or_else(|| "חסר".to_owned(), |b| import_money(b.into())),
            if row.matches() { "כן" } else { "לא" }
        );
    }
    let wrong = rows.iter().filter(|row| !row.matches()).count();
    let _ = match wrong {
        0 => writeln!(text, "כל {} החשבונות תואמים למקור", rows.len()),
        _ => writeln!(text, "{wrong} חשבונות אינם תואמים למקור"),
    };
    text
}

fn rejected_text(plan: &Plan, issues: &[Issue]) -> String {
    let mut text = String::new();
    for row in &plan.rows {
        if matches!(row.action, RowAction::Create | RowAction::Skip) {
            continue;
        }
        let reasons: Vec<&str> = issues
            .iter()
            .filter(|i| i.section == row.section && i.key == row.key)
            .filter(|i| i.severity != Severity::Warning)
            .map(|i| i.message.as_str())
            .collect();
        let _ = writeln!(
            text,
            "{} {}: {}",
            section_name(row.section),
            row.key,
            reasons.join("; ")
        );
    }
    if text.is_empty() {
        return "לא נדחו שורות\n".to_owned();
    }
    format!("שורות שנדחו:\n{text}")
}

/// The report saved with a run. `balances` is `None` for a source that holds none to compare.
pub fn report_text(
    batch: &ImportBatch,
    plan: &Plan,
    issues: &[Issue],
    balances: Option<&[BalanceRow]>,
) -> String {
    let mut report = String::new();
    let _ = writeln!(report, "מקור: {}", batch.source.system);
    let _ = writeln!(report, "טביעת אצבע: {}", batch.source.fingerprint);
    report += &counts_text(batch, plan);
    report += &validation_text(issues);
    if let Some(rows) = balances {
        report += &balances_text(rows);
    }
    report += &rejected_text(plan, issues);
    report
}
