//! The periodic VAT report (דוח מע"מ), computed from posted journal lines.
//!
//! A line is classified by the sort code (קוד מיון) of its account. The sort code records the
//! VAT class, and amounts posted to it are net of VAT. Accounts that are not part of the
//! report (bank, customers, the VAT accounts themselves) need a sort code of class
//! [`VatClass::Outside`].
//!
//! The VAT itself is what each entry recorded on the book's VAT accounts, never an amount
//! derived from the sort code's rate. An entry with no sales or input line (a payment to the
//! tax authority, a settlement) reports no VAT.

use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::{Months, NaiveDate};

use crate::account::{Account, Side};
use crate::journal::{EntryStatus, JournalEntry};
use crate::report::Period;

/// Rates are in basis points, so this is 100%.
const FULL_RATE: u32 = 10_000;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum VatError {
    #[error("קוד מיון חייב להיות מספר חיובי")]
    ZeroCode,
    #[error("שם קוד המיון הוא שדה חובה")]
    EmptyName,
    #[error("סיווג מע\"מ לא מוכר: {0} (אפשרי: חייבות, פטורות, תשומות, תשומות-ציוד, לא-בדוח)")]
    UnknownClass(String),
    #[error("שיעור מע\"מ לא תקין: בין 0 ל-100, ובסיווג פטורות או לא-בדוח 0 בלבד")]
    InvalidRate,
    #[error("תקופה לא תקינה: שנה {year}, חודש {}", month.map_or_else(|| "-".to_owned(), |m| m.to_string()))]
    InvalidPeriod { year: i32, month: Option<u32> },
    #[error(
        "שורה {line} בפקודה {reference}/{number}, חשבון {account} {name}: חסר סיווג מע\"מ ({reason})"
    )]
    Unclassified {
        reference: String,
        number: u32,
        /// Position of the line in its entry, starting at 1.
        line: usize,
        account: u32,
        name: String,
        reason: String,
    },
    #[error("סכום הדוח גדול מדי")]
    Overflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VatClass {
    TaxableSales,
    ExemptSales,
    Input,
    /// תשומות ציוד (קבוע): reported apart from the other inputs.
    EquipmentInput,
    Outside,
}

impl VatClass {
    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::TaxableSales => "taxable_sales",
            Self::ExemptSales => "exempt_sales",
            Self::Input => "input",
            Self::EquipmentInput => "input_equipment",
            Self::Outside => "outside",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TaxableSales => "חייבות",
            Self::ExemptSales => "פטורות",
            Self::Input => "תשומות",
            Self::EquipmentInput => "תשומות-ציוד",
            Self::Outside => "לא-בדוח",
        }
    }
}

impl FromStr for VatClass {
    type Err = VatError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "taxable_sales" | "חייבות" => Ok(Self::TaxableSales),
            "exempt_sales" | "פטורות" => Ok(Self::ExemptSales),
            "input" | "תשומות" => Ok(Self::Input),
            "input_equipment" | "תשומות-ציוד" => Ok(Self::EquipmentInput),
            "outside" | "לא-בדוח" => Ok(Self::Outside),
            _ => Err(VatError::UnknownClass(value.to_owned())),
        }
    }
}

impl VatClass {
    /// Whether a sort code of this class carries a VAT rate.
    pub fn is_taxed(self) -> bool {
        matches!(
            self,
            Self::TaxableSales | Self::Input | Self::EquipmentInput
        )
    }

    fn is_input(self) -> bool {
        matches!(self, Self::Input | Self::EquipmentInput)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortCode {
    pub code: u32,
    pub name: String,
    pub class: VatClass,
    /// In basis points.
    pub vat_rate: u32,
}

impl SortCode {
    pub fn validate(&self) -> Result<(), VatError> {
        if self.code == 0 {
            return Err(VatError::ZeroCode);
        }
        if self.name.trim().is_empty() {
            return Err(VatError::EmptyName);
        }
        let taxed = self.class.is_taxed();
        if self.vat_rate > FULL_RATE || (!taxed && self.vat_rate != 0) {
            return Err(VatError::InvalidRate);
        }
        Ok(())
    }
}

/// The whole of `year`, or one month of it.
pub fn vat_period(year: i32, month: Option<u32>) -> Result<Period, VatError> {
    let invalid = || VatError::InvalidPeriod { year, month };
    let from = NaiveDate::from_ymd_opt(year, month.unwrap_or(1), 1).ok_or_else(invalid)?;
    let length = Months::new(if month.is_some() { 1 } else { 12 });
    let to = from
        .checked_add_months(length)
        .and_then(|next| next.pred_opt())
        .ok_or_else(invalid)?;
    Period::new(from, to).map_err(|_| invalid())
}

/// All amounts are in agorot. Credit notes and reversals make them smaller, possibly negative.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VatReport {
    /// עסקאות חייבות, net of VAT.
    pub taxable_sales: i64,
    pub output_vat: i64,
    /// עסקאות פטורות
    pub exempt_sales: i64,
    /// תשומות, net of VAT.
    pub inputs: i64,
    pub input_vat: i64,
    /// תשומות ציוד, net of VAT.
    pub equipment_inputs: i64,
    pub equipment_input_vat: i64,
    /// Output VAT less all input VAT: positive is to be paid, negative is refunded.
    pub net: i64,
}

/// The accounts the book records VAT on. Both may be the same one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VatAccounts {
    pub output: Option<u32>,
    pub input: Option<u32>,
}

/// Sums the open entries of the period. Every one of their lines must be classified.
pub fn vat_report(
    accounts: &[Account],
    sort_codes: &[SortCode],
    vat_accounts: VatAccounts,
    entries: &[JournalEntry],
    period: Period,
) -> Result<VatReport, VatError> {
    let accounts: BTreeMap<u32, &Account> = accounts.iter().map(|a| (a.code, a)).collect();
    let sort_codes: BTreeMap<u32, &SortCode> = sort_codes.iter().map(|s| (s.code, s)).collect();

    // Debit less credit per sort code.
    let mut balances = BTreeMap::<u32, i64>::new();
    let posted = entries.iter().filter(|entry| {
        entry.status == EntryStatus::Open && (period.from()..=period.to()).contains(&entry.date)
    });
    let mut report = VatReport::default();
    for entry in posted {
        let mut recorded = EntryVat::default();
        for (position, line) in (1..).zip(&entry.lines) {
            let account = accounts.get(&line.account);
            let unclassified = |reason: String| VatError::Unclassified {
                reference: entry.reference.clone(),
                number: entry.number,
                line: position,
                account: line.account,
                name: account.map_or_else(String::new, |a| a.name.clone()),
                reason,
            };
            let code = account
                .ok_or_else(|| unclassified("החשבון אינו בתרשים".to_owned()))?
                .sort_code
                .ok_or_else(|| unclassified("אין קוד מיון לחשבון".to_owned()))?;
            let sort_code = sort_codes
                .get(&code)
                .ok_or_else(|| unclassified(format!("קוד מיון {code} לא הוגדר")))?;
            let change = match line.side {
                Side::Debit => line.amount,
                Side::Credit => -line.amount,
            };
            let balance = balances.entry(code).or_default();
            *balance = add(*balance, change)?;
            recorded.take(vat_accounts, line.account, sort_code, change)?;
        }
        recorded.add_to(&mut report, vat_accounts)?;
    }

    for (code, balance) in balances {
        let sort_code = sort_codes[&code];
        let base = match sort_code.class {
            VatClass::TaxableSales => &mut report.taxable_sales,
            VatClass::ExemptSales => &mut report.exempt_sales,
            VatClass::Input => &mut report.inputs,
            VatClass::EquipmentInput => &mut report.equipment_inputs,
            VatClass::Outside => continue,
        };
        // Sales grow on the credit side, inputs on the debit side.
        let amount = if sort_code.class.is_input() {
            balance
        } else {
            balance.checked_neg().ok_or(VatError::Overflow)?
        };
        *base = add(*base, amount)?;
    }
    report.net = report
        .output_vat
        .checked_sub(report.input_vat)
        .and_then(|net| net.checked_sub(report.equipment_input_vat))
        .ok_or(VatError::Overflow)?;
    Ok(report)
}

/// What one entry holds of VAT and of the lines the VAT can belong to. Amounts are debit less
/// credit.
#[derive(Default)]
struct EntryVat {
    has_sales: bool,
    /// Net base and its expected VAT (base times rate), for the inputs and equipment columns.
    inputs: Option<(i128, i128)>,
    equipment: Option<(i128, i128)>,
    /// VAT account lines by side, as `(debits, credits)`.
    on_output: (i64, i64),
    on_input: (i64, i64),
}

impl EntryVat {
    fn take(
        &mut self,
        vat_accounts: VatAccounts,
        account: u32,
        sort_code: &SortCode,
        change: i64,
    ) -> Result<(), VatError> {
        let column = match sort_code.class {
            VatClass::TaxableSales | VatClass::ExemptSales => {
                self.has_sales = true;
                None
            }
            VatClass::Input => Some(&mut self.inputs),
            VatClass::EquipmentInput => Some(&mut self.equipment),
            VatClass::Outside => None,
        };
        if let Some(column) = column {
            let (base, expected) = column.get_or_insert_default();
            *base += i128::from(change);
            *expected += i128::from(change) * i128::from(sort_code.vat_rate);
        }
        for (vat_account, sides) in [
            (vat_accounts.output, &mut self.on_output),
            (vat_accounts.input, &mut self.on_input),
        ] {
            if vat_account == Some(account) {
                let side = if change > 0 {
                    &mut sides.0
                } else {
                    &mut sides.1
                };
                *side = add(*side, change)?;
            }
        }
        Ok(())
    }

    fn add_to(&self, report: &mut VatReport, vat_accounts: VatAccounts) -> Result<(), VatError> {
        let has_inputs = self.inputs.is_some() || self.equipment.is_some();
        // On a shared account an entry with both sales and inputs is told apart by side.
        let by_side = vat_accounts.output == vat_accounts.input && self.has_sales && has_inputs;
        if self.has_sales {
            let debits = if by_side { 0 } else { self.on_output.0 };
            let output = add(debits, self.on_output.1)?;
            report.output_vat = report
                .output_vat
                .checked_sub(output)
                .ok_or(VatError::Overflow)?;
        }
        if has_inputs {
            let credits = if by_side { 0 } else { self.on_input.1 };
            let input = add(self.on_input.0, credits)?;
            let equipment = self.equipment_share(input)?;
            report.equipment_input_vat = add(report.equipment_input_vat, equipment)?;
            report.input_vat = add(report.input_vat, input - equipment)?;
        }
        Ok(())
    }

    /// The part of the input VAT of an entry that belongs to equipment: in proportion to the
    /// VAT each column's sort code expects, or to its base when neither expects any.
    fn equipment_share(&self, vat: i64) -> Result<i64, VatError> {
        let Some(equipment) = self.equipment else {
            return Ok(0);
        };
        let Some(inputs) = self.inputs else {
            return Ok(vat);
        };
        let (part, whole) = if inputs.1 + equipment.1 != 0 {
            (equipment.1, inputs.1 + equipment.1)
        } else {
            (equipment.0, inputs.0 + equipment.0)
        };
        if whole == 0 {
            return Ok(0);
        }
        let exact = i128::from(vat)
            .checked_mul(part)
            .ok_or(VatError::Overflow)?;
        let half = if (exact < 0) == (whole < 0) {
            whole / 2
        } else {
            -whole / 2
        };
        i64::try_from((exact + half) / whole).map_err(|_| VatError::Overflow)
    }
}

/// What a month is compared against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Against {
    PreviousMonth,
    SameMonthLastYear,
}

impl Against {
    /// The year and month that `month` of `year` is compared against.
    pub fn of(self, year: i32, month: u32) -> Result<(i32, u32), VatError> {
        vat_period(year, Some(month))?;
        let invalid = VatError::InvalidPeriod {
            year,
            month: Some(month),
        };
        let previous_year = year.checked_sub(1).ok_or(invalid);
        match self {
            Self::PreviousMonth if month > 1 => Ok((year, month - 1)),
            Self::PreviousMonth => Ok((previous_year?, 12)),
            Self::SameMonthLastYear => Ok((previous_year?, month)),
        }
    }
}

/// One column of the comparative report. Amounts are in agorot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VatColumn {
    pub label: &'static str,
    pub current: i64,
    pub compared: i64,
    /// `current` less `compared`.
    pub difference: i64,
}

/// The columns of the comparative report: the bases, the VAT to be paid (negative is a refund)
/// and the total of all sales, taxable and exempt.
pub fn compare_vat(current: &VatReport, compared: &VatReport) -> Result<[VatColumn; 6], VatError> {
    let column = |label, current: i64, compared: i64| {
        Ok(VatColumn {
            label,
            current,
            compared,
            difference: current.checked_sub(compared).ok_or(VatError::Overflow)?,
        })
    };
    Ok([
        column(
            "עסקאות חייבות",
            current.taxable_sales,
            compared.taxable_sales,
        )?,
        column("עסקאות פטורות", current.exempt_sales, compared.exempt_sales)?,
        column("תשומות", current.inputs, compared.inputs)?,
        column(
            "תשומות ציוד",
            current.equipment_inputs,
            compared.equipment_inputs,
        )?,
        column("מע\"מ לתשלום", current.net, compared.net)?,
        column(
            "סה\"כ עסקאות",
            add(current.taxable_sales, current.exempt_sales)?,
            add(compared.taxable_sales, compared.exempt_sales)?,
        )?,
    ])
}

/// The months of a year up to a chosen one, and their sum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VatSummary {
    /// January first.
    pub months: Vec<(u32, VatReport)>,
    pub total: VatReport,
}

/// The cumulative VAT balance from the start of `year` to the end of `month`. `entries` may hold
/// other dates; they are ignored. Each month is rounded on its own, as it was reported.
pub fn vat_summary(
    accounts: &[Account],
    sort_codes: &[SortCode],
    vat_accounts: VatAccounts,
    entries: &[JournalEntry],
    year: i32,
    month: u32,
) -> Result<VatSummary, VatError> {
    vat_period(year, Some(month))?;
    let mut summary = VatSummary {
        months: Vec::new(),
        total: VatReport::default(),
    };
    for current in 1..=month {
        let period = vat_period(year, Some(current))?;
        let report = vat_report(accounts, sort_codes, vat_accounts, entries, period)?;
        summary.total = summary.total.checked_add(&report)?;
        summary.months.push((current, report));
    }
    Ok(summary)
}

impl VatReport {
    fn checked_add(&self, other: &Self) -> Result<Self, VatError> {
        Ok(Self {
            taxable_sales: add(self.taxable_sales, other.taxable_sales)?,
            output_vat: add(self.output_vat, other.output_vat)?,
            exempt_sales: add(self.exempt_sales, other.exempt_sales)?,
            inputs: add(self.inputs, other.inputs)?,
            input_vat: add(self.input_vat, other.input_vat)?,
            equipment_inputs: add(self.equipment_inputs, other.equipment_inputs)?,
            equipment_input_vat: add(self.equipment_input_vat, other.equipment_input_vat)?,
            net: add(self.net, other.net)?,
        })
    }
}

fn add(sum: i64, value: i64) -> Result<i64, VatError> {
    sum.checked_add(value).ok_or(VatError::Overflow)
}
