//! Profit reports: revenue less the cost of goods, by document, item and customer.
//! Amounts are in agorot, quantities in thousandths.

use std::collections::BTreeMap;

use chrono::NaiveDate;

/// An issued sales document, or a credit note with its amounts negated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfitDocument {
    pub date: NaiveDate,
    /// The printed name of the document type.
    pub label: String,
    pub number: u32,
    /// Customer card number.
    pub customer: i64,
    pub lines: Vec<ProfitLine>,
    /// Revenue of a credit note by amount, which belongs to no line and returns no goods.
    pub unallocated: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfitLine {
    /// Position in the document, starting at 1.
    pub line_no: u32,
    /// Item card number. Absent for a free text line.
    pub item: Option<u32>,
    pub quantity: i64,
    /// Before VAT.
    pub revenue: i64,
    /// Of the whole quantity, as it was at issue. Absent when the line has no cost.
    pub cost: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Profit {
    /// Before VAT.
    pub revenue: i64,
    pub cost: i64,
}

impl Profit {
    pub fn profit(self) -> i64 {
        self.revenue - self.cost
    }

    fn add(&mut self, revenue: i64, cost: i64) {
        self.revenue += revenue;
        self.cost += cost;
    }
}

/// A line left out of every total because its cost is unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingCost {
    pub label: String,
    pub number: u32,
    pub line_no: u32,
    pub revenue: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfitReport<K> {
    pub rows: Vec<(K, Profit)>,
    /// Credit notes by amount. Counted in the total and, except by item, in the rows.
    pub unallocated: i64,
    pub total: Profit,
    pub missing: Vec<MissingCost>,
}

/// A row per document or credit note, in the given order.
pub fn by_document(documents: &[ProfitDocument]) -> ProfitReport<(NaiveDate, String, u32)> {
    let report = grouped(documents, |index, _| Some(index), true);
    ProfitReport {
        rows: report
            .rows
            .into_iter()
            .map(|(index, profit)| {
                let document = &documents[index];
                let key = (document.date, document.label.clone(), document.number);
                (key, profit)
            })
            .collect(),
        unallocated: report.unallocated,
        total: report.total,
        missing: report.missing,
    }
}

/// By item number. A free text line has no cost, so it only shows up as missing.
pub fn by_item(documents: &[ProfitDocument]) -> ProfitReport<u32> {
    grouped(documents, |_, line| line.and_then(|line| line.item), false)
}

/// By customer card number.
pub fn by_customer(documents: &[ProfitDocument]) -> ProfitReport<i64> {
    grouped(documents, |index, _| Some(documents[index].customer), true)
}

/// `key` gets the document's position and the line, or no line for the unallocated revenue.
fn grouped<K: Ord>(
    documents: &[ProfitDocument],
    key: impl Fn(usize, Option<&ProfitLine>) -> Option<K>,
    rows_take_unallocated: bool,
) -> ProfitReport<K> {
    let mut rows = BTreeMap::<K, Profit>::new();
    let mut total = Profit::default();
    let mut unallocated = 0;
    let mut missing = Vec::new();
    for (index, document) in documents.iter().enumerate() {
        for line in &document.lines {
            let Some(cost) = line.cost else {
                missing.push(MissingCost {
                    label: document.label.clone(),
                    number: document.number,
                    line_no: line.line_no,
                    revenue: line.revenue,
                });
                continue;
            };
            total.add(line.revenue, cost);
            if let Some(key) = key(index, Some(line)) {
                rows.entry(key).or_default().add(line.revenue, cost);
            }
        }
        if document.unallocated != 0 {
            unallocated += document.unallocated;
            total.add(document.unallocated, 0);
            if rows_take_unallocated && let Some(key) = key(index, None) {
                rows.entry(key).or_default().add(document.unallocated, 0);
            }
        }
    }
    ProfitReport {
        rows: rows.into_iter().collect(),
        unallocated,
        total,
        missing,
    }
}
