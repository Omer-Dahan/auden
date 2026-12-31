//! CSV export of reports, in the form Excel opens correctly: UTF-8 with a BOM, CRLF line ends
//! and Hebrew headers. Amounts are in shekels.

use std::collections::HashMap;

use auden_core::account::Side;
use auden_core::aging::{Bucket, aging};
use auden_core::money::format_agorot;
use auden_core::report::{Period, balance_side, trial_balance};
use auden_core::statements::{StatementRow, profit_and_loss};
use auden_core::text_file::guard_formula;
use auden_core::vat::vat_report;
use chrono::NaiveDate;

use crate::{BookDb, StoreError};

/// The time a report was computed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportPeriod {
    Range(Period),
    AsOf(NaiveDate),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    /// Hebrew or free text.
    Text(String),
    /// A number that is not money: an account, a card, a count, a quantity or a share.
    Code(String),
    /// Agorot.
    Money(i64),
    Empty,
}

impl Cell {
    pub(crate) fn text(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportRow {
    /// A total or a result, not a line of its own.
    pub summary: bool,
    pub cells: Vec<Cell>,
}

/// A report laid out in columns. The screen and the CSV file are both made from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportTable {
    pub headers: Vec<&'static str>,
    pub rows: Vec<ReportRow>,
    pub period: ReportPeriod,
    /// Nothing happened that the report would show.
    pub empty: bool,
}

impl ReportTable {
    pub(crate) fn new(headers: &[&'static str], period: ReportPeriod) -> Self {
        Self {
            headers: headers.to_vec(),
            rows: Vec::new(),
            period,
            empty: true,
        }
    }

    pub(crate) fn row(&mut self, cells: Vec<Cell>) {
        self.rows.push(ReportRow {
            summary: false,
            cells,
        });
    }

    pub(crate) fn summary(&mut self, cells: Vec<Cell>) {
        self.rows.push(ReportRow {
            summary: true,
            cells,
        });
    }

    /// Every row repeats the period, so it is not lost when the file is sorted or cut.
    pub fn csv(&self) -> String {
        let (names, dates) = match self.period {
            ReportPeriod::Range(period) => (
                vec!["מתאריך", "עד תאריך"],
                vec![period.from().to_string(), period.to().to_string()],
            ),
            ReportPeriod::AsOf(date) => (vec!["נכון לתאריך"], vec![date.to_string()]),
        };
        let mut headers = self.headers.clone();
        headers.extend(names);
        let mut csv = Csv::new(&headers);
        for row in &self.rows {
            let cells = row.cells.iter().map(|cell| match cell {
                Cell::Text(value) => guard_formula(value).into_owned(),
                Cell::Code(value) => value.clone(),
                Cell::Money(amount) => format_agorot(*amount),
                Cell::Empty => String::new(),
            });
            csv.row(cells.chain(dates.iter().cloned()));
        }
        csv.0
    }
}

impl BookDb {
    /// The ledger of one account, with its opening and closing balances as rows of their own.
    pub fn ledger_csv(&self, code: u32, period: Period) -> Result<String, StoreError> {
        let account = self
            .list_accounts()?
            .into_iter()
            .find(|account| account.code == code)
            .ok_or(StoreError::AccountNotFound(code))?;
        let report = self.ledger(code, period)?;

        let mut csv = Csv::new(&[
            "חשבון",
            "שם החשבון",
            "תאריך",
            "אסמכתא",
            "מספר",
            "תיאור",
            "חובה",
            "זכות",
            "יתרה",
            "צד היתרה",
            "מתאריך",
            "עד תאריך",
        ]);
        let mut row = |date: String,
                       reference: &str,
                       number: String,
                       description: &str,
                       debit: String,
                       credit: String,
                       balance: i64| {
            let (balance, side) = balance_fields(balance);
            csv.row([
                code.to_string(),
                guard_formula(&account.name).into_owned(),
                date,
                guard_formula(reference).into_owned(),
                number,
                guard_formula(description).into_owned(),
                debit,
                credit,
                balance,
                side,
                period.from().to_string(),
                period.to().to_string(),
            ]);
        };
        let empty = String::new;
        row(
            empty(),
            "",
            empty(),
            "יתרת פתיחה",
            empty(),
            empty(),
            report.opening,
        );
        for line in &report.lines {
            let amount = format_agorot(line.amount);
            let (debit, credit) = match line.side {
                Side::Debit => (amount, empty()),
                Side::Credit => (empty(), amount),
            };
            row(
                line.date.to_string(),
                &line.reference,
                line.number.to_string(),
                &line.description,
                debit,
                credit,
                line.balance,
            );
        }
        row(
            empty(),
            "",
            empty(),
            "יתרת סגירה",
            empty(),
            empty(),
            report.closing,
        );
        Ok(csv.0)
    }

    pub fn trial_balance_csv(&self, period: Period) -> Result<String, StoreError> {
        Ok(self.trial_balance_table(period)?.csv())
    }

    pub fn profit_and_loss_csv(&self, period: Period) -> Result<String, StoreError> {
        Ok(self.profit_and_loss_table(period)?.csv())
    }

    pub fn vat_csv(&self, period: Period) -> Result<String, StoreError> {
        Ok(self.vat_table(period)?.csv())
    }

    pub fn aging_csv(&self, as_of: NaiveDate) -> Result<String, StoreError> {
        Ok(self.aging_table(as_of)?.csv())
    }

    /// Movements within the period, without opening balances.
    pub fn trial_balance_table(&self, period: Period) -> Result<ReportTable, StoreError> {
        let report = trial_balance(
            &self.list_accounts()?,
            &self.list_entries(NaiveDate::MIN, period.to())?,
            period,
        )?;
        let mut table = ReportTable::new(
            &["חשבון", "שם החשבון", "חובה", "זכות", "יתרה", "צד היתרה"],
            ReportPeriod::Range(period),
        );
        table.empty = report.totals.debit == 0 && report.totals.credit == 0;
        for line in &report.rows {
            let side = balance_side(line.balance).map_or("", Side::label);
            table.row(vec![
                Cell::Code(line.code.to_string()),
                Cell::Text(line.name.clone()),
                Cell::Money(line.totals.debit),
                Cell::Money(line.totals.credit),
                Cell::Money(line.balance.saturating_abs()),
                Cell::Text(side.to_owned()),
            ]);
        }
        table.summary(vec![
            Cell::text("סה\"כ"),
            Cell::Empty,
            Cell::Money(report.totals.debit),
            Cell::Money(report.totals.credit),
            Cell::Empty,
            Cell::Empty,
        ]);
        Ok(table)
    }

    /// Sections 4 to 7 with their sums, the net result, and accounts that belong to no section.
    pub fn profit_and_loss_table(&self, period: Period) -> Result<ReportTable, StoreError> {
        let entries = self.list_entries(period.from(), period.to())?;
        let report = profit_and_loss(&self.list_accounts()?, &entries, period)?;
        let mut table = ReportTable::new(
            &["סעיף", "חשבון", "שם החשבון", "סכום"],
            ReportPeriod::Range(period),
        );
        let account = |section: String, row: &StatementRow| {
            vec![
                Cell::Text(section),
                Cell::Code(row.code.to_string()),
                Cell::Text(row.name.clone()),
                Cell::Money(row.amount),
            ]
        };
        for (number, section) in &report.sections {
            for row in &section.rows {
                table.empty &= row.amount == 0;
                table.row(account(number.to_string(), row));
            }
            table.summary(vec![
                Cell::Text(format!("סה\"כ סעיף {number}")),
                Cell::Empty,
                Cell::Empty,
                Cell::Money(section.total),
            ]);
        }
        table.summary(vec![
            Cell::text("רווח (הפסד) נקי"),
            Cell::Empty,
            Cell::Empty,
            Cell::Money(report.net),
        ]);
        for row in report.unclassified.rows.iter().filter(|r| r.amount != 0) {
            table.empty = false;
            table.row(account("לא מסווג, לא נכלל בסיכום".to_owned(), row));
        }
        Ok(table)
    }

    pub fn vat_table(&self, period: Period) -> Result<ReportTable, StoreError> {
        let entries = self.list_entries(period.from(), period.to())?;
        let report = vat_report(
            &self.list_accounts()?,
            &self.list_sort_codes()?,
            self.vat_accounts()?,
            &entries,
            period,
        )?;
        let mut table = ReportTable::new(
            &["סעיף", "סכום לפני מע\"מ", "מע\"מ"],
            ReportPeriod::Range(period),
        );
        table.empty = report == Default::default();
        for (name, base, vat) in [
            (
                "עסקאות חייבות",
                report.taxable_sales,
                Some(report.output_vat),
            ),
            ("עסקאות פטורות", report.exempt_sales, None),
            ("תשומות", report.inputs, Some(report.input_vat)),
            (
                "תשומות ציוד",
                report.equipment_inputs,
                Some(report.equipment_input_vat),
            ),
        ] {
            table.row(vec![
                Cell::text(name),
                Cell::Money(base),
                vat.map_or(Cell::Empty, Cell::Money),
            ]);
        }
        let label = if report.net < 0 {
            "מע\"מ להחזר"
        } else {
            "מע\"מ לתשלום"
        };
        table.summary(vec![
            Cell::text(label),
            Cell::Empty,
            Cell::Money(report.net.saturating_abs()),
        ]);
        let missing = self.unallocated_inputs(period)?;
        if missing.count > 0 {
            table.row(vec![
                Cell::Text(format!(
                    "תשומות מעל הסף בלי מספר הקצאה: {} חשבוניות",
                    missing.count
                )),
                Cell::Empty,
                Cell::Money(missing.vat),
            ]);
            let net = report.net.saturating_add(missing.vat);
            let label = if net < 0 {
                "מע\"מ להחזר אם לא ינוכו"
            } else {
                "מע\"מ לתשלום אם לא ינוכו"
            };
            table.row(vec![
                Cell::text(label),
                Cell::Empty,
                Cell::Money(net.saturating_abs()),
            ]);
        }
        Ok(table)
    }

    /// Open debts by how overdue they are, then the customer credits and the net balance.
    pub fn aging_table(&self, as_of: NaiveDate) -> Result<ReportTable, StoreError> {
        let items = self.open_items(None, Some(as_of))?;
        let report = aging(&items, &self.credits(None, Some(as_of))?, as_of)?;
        let names: HashMap<i64, String> = self
            .list_customers()?
            .into_iter()
            .map(|card| (card.id, card.customer.name))
            .collect();
        let name = |id: i64| names.get(&id).cloned().unwrap_or_default();

        let mut headers = vec!["לקוח"];
        headers.extend(Bucket::ALL.iter().map(|bucket| bucket.label()));
        headers.push("סה\"כ");
        let mut table = ReportTable::new(&headers, ReportPeriod::AsOf(as_of));
        table.empty = report.rows.is_empty() && report.credits.is_empty();
        let amounts = |first: Cell, amounts: &[i64; 5], total: i64| {
            let mut cells = vec![first];
            cells.extend(amounts.iter().copied().map(Cell::Money));
            cells.push(Cell::Money(total));
            cells
        };
        for (customer, aged) in &report.rows {
            let cells = amounts(Cell::Text(name(*customer)), &aged.buckets, aged.total);
            table.row(cells);
        }
        for credit in &report.credits {
            let mut cells = vec![Cell::Text(format!(
                "{} - זיכוי לקוח",
                name(credit.customer)
            ))];
            cells.extend(Bucket::ALL.iter().map(|_| Cell::Empty));
            cells.push(Cell::Money(-credit.amount));
            table.row(cells);
        }
        table.summary(amounts(
            Cell::text("סה\"כ"),
            &report.totals.buckets,
            report.balance,
        ));
        Ok(table)
    }

    pub fn customers_csv(&self) -> Result<String, StoreError> {
        let mut csv = Csv::new(&[
            "מספר כרטיס",
            "שם",
            "סוג",
            "ת\"ז / ח.פ",
            "כתובת",
            "עיר",
            "איש קשר",
            "טלפון",
            "דוא\"ל",
            "ימי אשראי",
            "ניכוי במקור",
            "פעיל",
            "עוסק מורשה",
        ]);
        for card in self.list_customers()? {
            let customer = card.customer;
            csv.row([
                card.id.to_string(),
                guard_formula(&customer.name).into_owned(),
                customer.kind.label().to_owned(),
                customer
                    .tax_id
                    .map(|id| id.as_str().to_owned())
                    .unwrap_or_default(),
                guard_formula(&customer.address).into_owned(),
                guard_formula(&customer.city).into_owned(),
                guard_formula(&customer.contact).into_owned(),
                guard_formula(&customer.phone).into_owned(),
                guard_formula(&customer.email).into_owned(),
                customer.payment_days.to_string(),
                customer.withholding.to_string(),
                if customer.active { "כן" } else { "לא" }.to_owned(),
                customer
                    .vat_dealer
                    .map_or("", |dealer| if dealer { "כן" } else { "לא" })
                    .to_owned(),
            ]);
        }
        Ok(csv.0)
    }
}

/// The amount without a sign, and its direction.
fn balance_fields(balance: i64) -> (String, String) {
    let amount = format_agorot(balance).trim_start_matches('-').to_owned();
    let side = balance_side(balance).map_or("", Side::label);
    (amount, side.to_owned())
}

struct Csv(String);

impl Csv {
    fn new(headers: &[&str]) -> Self {
        let mut csv = Self("\u{feff}".to_owned());
        csv.row(headers.iter().copied());
        csv
    }

    fn row<S: AsRef<str>>(&mut self, fields: impl IntoIterator<Item = S>) {
        for (index, field) in fields.into_iter().enumerate() {
            if index > 0 {
                self.0.push(',');
            }
            let field = field.as_ref();
            if field.contains([',', '"', '\r', '\n']) {
                self.0.push('"');
                self.0.push_str(&field.replace('"', "\"\""));
                self.0.push('"');
            } else {
                self.0.push_str(field);
            }
        }
        self.0.push_str("\r\n");
    }
}
