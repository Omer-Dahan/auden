//! The annual donor summary (ריכוז תרומות): the live donation receipts of one tax year by donor,
//! as a table for the screen and the CSV file, and as a letter for each donor.

use std::collections::BTreeMap;

use auden_core::journal::JournalError;
use auden_core::report::Period;
use chrono::NaiveDate;
use rusqlite::params;

use crate::receipt::tax_year;
use crate::{BookDb, Cell, ReportPeriod, ReportTable, StoreError};

/// What one donation receipt gave in the tax year of the summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryLine {
    pub receipt: u32,
    /// The day the receipt was issued for, which a post-dated cheque may follow by years.
    pub date: NaiveDate,
    /// The payment methods of the receipt that fall in the year.
    pub methods: String,
    pub report_number: Option<String>,
    /// Whether a section 46 approval covers the receipt.
    pub approved: bool,
    /// Agorot.
    pub amount: i64,
}

/// The donations of one donor card in a tax year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DonorSummary {
    pub customer: i64,
    /// The name and number as the latest of the receipts froze them.
    pub name: String,
    pub id_number: Option<String>,
    pub lines: Vec<SummaryLine>,
}

impl DonorSummary {
    pub fn total(&self) -> i64 {
        self.lines.iter().map(|line| line.amount).sum()
    }

    pub fn approved_total(&self) -> i64 {
        self.lines
            .iter()
            .filter(|line| line.approved)
            .map(|line| line.amount)
            .sum()
    }
}

impl SummaryLine {
    /// The report number, or why there is none.
    pub fn report_text(&self) -> &str {
        match &self.report_number {
            Some(number) => number,
            None if self.approved => "טרם דווח",
            None => "לא נדרש",
        }
    }

    pub fn approval_text(&self) -> &'static str {
        if self.approved { "כן" } else { "לא" }
    }
}

/// The calendar year as a period.
fn year_period(year: i32) -> Result<Period, StoreError> {
    let day = |month, day| NaiveDate::from_ymd_opt(year, month, day);
    let (Some(from), Some(to)) = (day(1, 1), day(12, 31)) else {
        return Err(JournalError::InvalidDate(year.to_string()).into());
    };
    Ok(Period::new(from, to)?)
}

impl BookDb {
    /// The donors of a tax year, by name, or only the donor of one card. A payment belongs to
    /// the year it was received, and a post-dated cheque to the year it falls due in. A
    /// cancelled receipt counts in no year.
    pub fn donor_summaries(
        &self,
        year: i32,
        donor: Option<i64>,
    ) -> Result<Vec<DonorSummary>, StoreError> {
        let end = year_period(year)?.to();
        // A later receipt cannot belong to the year, an earlier one can by a cheque.
        let mut statement = self.connection().prepare(
            "SELECT r.number, r.customer, d.donor_name, d.id_number, d.approved, \
             p.report_number FROM receipt_donation d \
             JOIN receipt r ON r.number = d.receipt_number \
             LEFT JOIN donation_report p ON p.receipt_number = r.number AND p.cancellation = 0 \
             WHERE r.date <= ?1 AND (?2 IS NULL OR r.customer = ?2) \
             AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
             ORDER BY r.date, r.number",
        )?;
        let rows = statement
            .query_map(params![end.to_string(), donor], |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, bool>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut donors = BTreeMap::new();
        for (number, customer, name, id_number, approved, report_number) in rows {
            let content = self.receipt(number)?.content;
            let paid: Vec<_> = content
                .payments
                .iter()
                .filter(|payment| tax_year(content.date, payment.method) == year)
                .collect();
            if paid.is_empty() {
                continue;
            }
            let mut methods: Vec<&str> = paid.iter().map(|p| p.method.label()).collect();
            methods.dedup();
            let donor = donors.entry(customer).or_insert_with(|| DonorSummary {
                customer,
                name: String::new(),
                id_number: None,
                lines: Vec::new(),
            });
            donor.name = name;
            donor.id_number = id_number;
            donor.lines.push(SummaryLine {
                receipt: number,
                date: content.date,
                methods: methods.join(", "),
                report_number,
                approved,
                amount: paid.iter().map(|payment| payment.amount).sum(),
            });
        }
        let mut donors: Vec<DonorSummary> = donors.into_values().collect();
        donors.sort_by(|a, b| a.name.cmp(&b.name).then(a.customer.cmp(&b.customer)));
        Ok(donors)
    }

    /// The summary laid out in columns: the receipts of each donor, the donor's total, and the
    /// total of them all.
    pub fn donor_table(&self, year: i32, donor: Option<i64>) -> Result<ReportTable, StoreError> {
        let donors = self.donor_summaries(year, donor)?;
        let mut table = ReportTable::new(
            &[
                "כרטיס",
                "תורם",
                "מספר זהות",
                "קבלה",
                "תאריך",
                "אמצעי תשלום",
                "מספר דיווח",
                "סעיף 46",
                "סכום",
            ],
            ReportPeriod::Range(year_period(year)?),
        );
        for donor in &donors {
            table.empty = false;
            let who = [
                Cell::Code(donor.customer.to_string()),
                Cell::text(&donor.name),
                Cell::Code(donor.id_number.clone().unwrap_or_default()),
            ];
            for line in &donor.lines {
                let mut cells = who.to_vec();
                cells.extend([
                    Cell::Code(line.receipt.to_string()),
                    Cell::Code(line.date.to_string()),
                    Cell::text(&line.methods),
                    Cell::text(line.report_text()),
                    Cell::text(line.approval_text()),
                    Cell::Money(line.amount),
                ]);
                table.row(cells);
            }
            let mut cells = who.to_vec();
            cells.push(Cell::text("סה\"כ לתורם"));
            cells.resize(8, Cell::Empty);
            cells.push(Cell::Money(donor.total()));
            table.summary(cells);
        }
        let mut cells = vec![Cell::Empty, Cell::text("סה\"כ")];
        cells.resize(8, Cell::Empty);
        cells.push(Cell::Money(donors.iter().map(DonorSummary::total).sum()));
        table.summary(cells);
        Ok(table)
    }
}
