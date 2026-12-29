//! Customer balances and the aging report (גיול יתרות). Amounts are in agorot.

use std::collections::BTreeMap;

use chrono::{Datelike, Days, NaiveDate};

use crate::document::{DocumentError, DocumentKind};

/// An open document: what is still due on it after its allocations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenItem {
    /// Customer card number.
    pub customer: i64,
    pub date: NaiveDate,
    /// Explicit due date, which wins over the payment terms.
    pub due: Option<NaiveDate>,
    /// Payment terms of the customer.
    pub payment_days: u16,
    pub balance: i64,
}

impl OpenItem {
    pub fn due_date(&self) -> NaiveDate {
        self.due.unwrap_or_else(|| {
            self.date
                .checked_add_days(Days::new(self.payment_days.into()))
                .unwrap_or(NaiveDate::MAX)
        })
    }
}

/// An open document with what identifies it and how much of it was already closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenEntry {
    pub kind: DocumentKind,
    pub number: u32,
    pub total: i64,
    /// Closed by receipts.
    pub paid: i64,
    /// Returned by credit notes.
    pub credited: i64,
    pub item: OpenItem,
}

/// The documents whose due date has arrived by `as_of`, the longest overdue first, each with
/// the days that passed since its due date. Documents due on the same day keep their order.
pub fn due_documents(entries: &[OpenEntry], as_of: NaiveDate) -> Vec<(OpenEntry, i64)> {
    let mut due: Vec<(OpenEntry, i64)> = entries
        .iter()
        .map(|&entry| (entry, (as_of - entry.item.due_date()).num_days()))
        .filter(|&(_, days)| days >= 0)
        .collect();
    due.sort_by_key(|(entry, _)| entry.item.due_date());
    due
}

/// How long past its due date a debt is. A debt due on the report date is not past due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    NotDue,
    UpTo30,
    UpTo60,
    UpTo90,
    Over90,
}

impl Bucket {
    pub const ALL: [Self; 5] = [
        Self::NotDue,
        Self::UpTo30,
        Self::UpTo60,
        Self::UpTo90,
        Self::Over90,
    ];

    pub fn of(due: NaiveDate, as_of: NaiveDate) -> Self {
        match (as_of - due).num_days() {
            ..=0 => Self::NotDue,
            1..=30 => Self::UpTo30,
            31..=60 => Self::UpTo60,
            61..=90 => Self::UpTo90,
            _ => Self::Over90,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NotDue => "טרם הגיע מועד הפירעון",
            Self::UpTo30 => "פיגור 1-30 ימים",
            Self::UpTo60 => "פיגור 31-60 ימים",
            Self::UpTo90 => "פיגור 61-90 ימים",
            Self::Over90 => "פיגור מעל 90 ימים",
        }
    }
}

/// Open balances split by bucket, in the order of [`Bucket::ALL`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgedAmounts {
    pub buckets: [i64; 5],
    pub total: i64,
}

impl AgedAmounts {
    pub fn get(&self, bucket: Bucket) -> i64 {
        self.buckets[bucket as usize]
    }

    fn add(&mut self, bucket: Bucket, amount: i64) -> Result<(), DocumentError> {
        self.total = self
            .total
            .checked_add(amount)
            .ok_or(DocumentError::Overflow)?;
        // No bucket can exceed the total, as open balances are positive.
        self.buckets[bucket as usize] += amount;
        Ok(())
    }
}

/// Money received from a customer that closes no document (זיכוי לקוח).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CustomerCredit {
    /// Customer card number.
    pub customer: i64,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgingReport {
    /// One row per customer that owes money, by card number.
    pub rows: Vec<(i64, AgedAmounts)>,
    /// The debts of all rows, without the credits.
    pub totals: AgedAmounts,
    /// Credit is not aged. It is reported on its own and reduces the balance.
    pub credits: Vec<CustomerCredit>,
    /// The debts less the credits.
    pub balance: i64,
}

/// What is still due on the items less the credit. Negative when the credit is larger.
pub fn balance(items: &[OpenItem], credits: &[CustomerCredit]) -> Result<i64, DocumentError> {
    let due = items.iter().try_fold(0_i64, |sum, item| {
        sum.checked_add(item.balance).ok_or(DocumentError::Overflow)
    })?;
    credits.iter().try_fold(due, |sum, credit| {
        sum.checked_sub(credit.amount)
            .ok_or(DocumentError::Overflow)
    })
}

/// Ages the items against `as_of`. The caller passes the items and credits as they stood on that
/// date.
pub fn aging(
    items: &[OpenItem],
    credits: &[CustomerCredit],
    as_of: NaiveDate,
) -> Result<AgingReport, DocumentError> {
    let mut rows = BTreeMap::<i64, AgedAmounts>::new();
    let mut totals = AgedAmounts::default();
    for item in items {
        let bucket = Bucket::of(item.due_date(), as_of);
        totals.add(bucket, item.balance)?;
        rows.entry(item.customer)
            .or_default()
            .add(bucket, item.balance)?;
    }
    Ok(AgingReport {
        rows: rows.into_iter().collect(),
        totals,
        credits: credits.to_vec(),
        balance: balance(items, credits)?,
    })
}

/// Open debts by the month of the document and by how overdue they are (גיול חובות לפי חודשים).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthlyAging {
    /// One row per year and month that has open documents, oldest first.
    pub rows: Vec<((i32, u32), AgedAmounts)>,
    /// The debts of all rows, without the credit.
    pub totals: AgedAmounts,
    /// Customer credit, which is not aged.
    pub credit: i64,
    /// The debts less the credit, which is the sum of the customer balances.
    pub balance: i64,
}

/// Ages the items against `as_of` by document month. The caller passes the items and credits as
/// they stood on that date.
pub fn monthly_aging(
    items: &[OpenItem],
    credits: &[CustomerCredit],
    as_of: NaiveDate,
) -> Result<MonthlyAging, DocumentError> {
    let mut rows = BTreeMap::<(i32, u32), AgedAmounts>::new();
    let mut totals = AgedAmounts::default();
    for item in items {
        let bucket = Bucket::of(item.due_date(), as_of);
        totals.add(bucket, item.balance)?;
        rows.entry((item.date.year(), item.date.month()))
            .or_default()
            .add(bucket, item.balance)?;
    }
    let balance = balance(items, credits)?;
    Ok(MonthlyAging {
        rows: rows.into_iter().collect(),
        totals,
        credit: totals.total - balance,
        balance,
    })
}
