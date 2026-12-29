//! Sales reports by month, customer and item. Amounts are in agorot, quantities in thousandths.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};

use crate::document::DocumentError;

/// An issued sales document, or a credit note with every amount negated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sale {
    pub date: NaiveDate,
    /// Customer card number.
    pub customer: i64,
    pub credit: bool,
    /// Before VAT.
    pub net: i64,
    pub vat: i64,
    /// Empty for a credit note by amount, which belongs to no item.
    pub lines: Vec<SaleLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaleLine {
    /// Item card number. Absent for a free text line.
    pub item: Option<u32>,
    pub quantity: i64,
    /// Before VAT.
    pub amount: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SalesTotals {
    /// Credit notes are not counted.
    pub documents: u32,
    pub net: i64,
    pub vat: i64,
    pub total: i64,
}

impl SalesTotals {
    fn add(&mut self, sale: &Sale) -> Result<(), DocumentError> {
        self.documents += u32::from(!sale.credit);
        self.net = add(self.net, sale.net)?;
        self.vat = add(self.vat, sale.vat)?;
        self.total = add(self.total, add(sale.net, sale.vat)?)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthSales {
    pub year: i32,
    pub month: u32,
    pub totals: SalesTotals,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CustomerSales {
    pub customer: i64,
    /// Including VAT.
    pub total: i64,
    /// Of the period total, in basis points. Absent when that total is not positive.
    pub share: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemSales {
    /// Absent for the free text lines.
    pub item: Option<u32>,
    pub quantity: i64,
    /// Before VAT.
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemReport {
    pub rows: Vec<ItemSales>,
    /// Net of the credit notes by amount. Never positive.
    pub unallocated: i64,
    /// Before VAT, the same as the net of the other reports.
    pub total: i64,
}

fn add(sum: i64, amount: i64) -> Result<i64, DocumentError> {
    sum.checked_add(amount).ok_or(DocumentError::Overflow)
}

pub fn totals(sales: &[Sale]) -> Result<SalesTotals, DocumentError> {
    let mut totals = SalesTotals::default();
    for sale in sales {
        totals.add(sale)?;
    }
    Ok(totals)
}

/// Months with any document or credit note, in order.
pub fn by_month(sales: &[Sale]) -> Result<Vec<MonthSales>, DocumentError> {
    let mut months = BTreeMap::<(i32, u32), SalesTotals>::new();
    for sale in sales {
        let key = (sale.date.year(), sale.date.month());
        months.entry(key).or_default().add(sale)?;
    }
    Ok(months
        .into_iter()
        .map(|((year, month), totals)| MonthSales {
            year,
            month,
            totals,
        })
        .collect())
}

/// Largest total first.
pub fn by_customer(sales: &[Sale]) -> Result<Vec<CustomerSales>, DocumentError> {
    let whole = totals(sales)?.total;
    let mut customers = BTreeMap::<i64, i64>::new();
    for sale in sales {
        let total = customers.entry(sale.customer).or_default();
        *total = add(*total, add(sale.net, sale.vat)?)?;
    }
    let mut rows: Vec<CustomerSales> = customers
        .into_iter()
        .map(|(customer, total)| CustomerSales {
            customer,
            total,
            share: (whole > 0).then(|| basis_points(total, whole)),
        })
        .collect();
    rows.sort_by_key(|row| (std::cmp::Reverse(row.total), row.customer));
    Ok(rows)
}

/// By item number, the free text lines last.
pub fn by_item(sales: &[Sale]) -> Result<ItemReport, DocumentError> {
    let mut items = BTreeMap::<(bool, Option<u32>), (i64, i64)>::new();
    let mut unallocated = 0;
    for sale in sales {
        if sale.lines.is_empty() {
            unallocated = add(unallocated, sale.net)?;
        }
        for line in &sale.lines {
            let row = items.entry((line.item.is_none(), line.item)).or_default();
            row.0 = add(row.0, line.quantity)?;
            row.1 = add(row.1, line.amount)?;
        }
    }
    Ok(ItemReport {
        rows: items
            .into_iter()
            .map(|((_, item), (quantity, amount))| ItemSales {
                item,
                quantity,
                amount,
            })
            .collect(),
        unallocated,
        total: totals(sales)?.net,
    })
}

/// `part / whole` in basis points, rounded half away from zero, for a positive `whole`.
fn basis_points(part: i64, whole: i64) -> i64 {
    let scaled = i128::from(part) * 10_000;
    let whole = i128::from(whole);
    ((scaled + scaled.signum() * (whole / 2)) / whole) as i64
}
