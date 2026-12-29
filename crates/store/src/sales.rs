//! The documents and credit notes that the sales reports are computed from.

use auden_core::document::format_quantity;
use auden_core::journal::parse_date;
use auden_core::report::Period;
use auden_core::sales::{Sale, SaleLine, by_customer, by_item, by_month, totals};

use crate::document::{self, Document};
use crate::{BookDb, Cell, ReportPeriod, ReportTable, StoreError};

/// How a sales report is split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SalesBy {
    Month,
    Customer,
    Item,
}

impl BookDb {
    /// A sales report in columns, with the figures of `auden report sales`. The last row is
    /// the total.
    pub fn sales_table(&self, by: SalesBy, period: Period) -> Result<ReportTable, StoreError> {
        let sales = self.sales(period)?;
        let headers: &[&str] = match by {
            SalesBy::Month => &["חודש", "מספר מסמכים", "לפני מע\"מ", "מע\"מ", "סה\"כ"],
            SalesBy::Customer => &["לקוח", "סה\"כ כולל מע\"מ", "אחוז מהמכירות"],
            SalesBy::Item => &["מספר פריט", "שם הפריט", "כמות", "סכום לפני מע\"מ"],
        };
        let mut table = ReportTable::new(headers, ReportPeriod::Range(period));
        table.empty = sales.is_empty();
        let all = totals(&sales)?;
        let total = Cell::text("סה\"כ");
        match by {
            SalesBy::Month => {
                for row in by_month(&sales)? {
                    table.row(vec![
                        Cell::Code(format!("{:04}-{:02}", row.year, row.month)),
                        Cell::Code(row.totals.documents.to_string()),
                        Cell::Money(row.totals.net),
                        Cell::Money(row.totals.vat),
                        Cell::Money(row.totals.total),
                    ]);
                }
                table.summary(vec![
                    total,
                    Cell::Code(all.documents.to_string()),
                    Cell::Money(all.net),
                    Cell::Money(all.vat),
                    Cell::Money(all.total),
                ]);
            }
            SalesBy::Customer => {
                for row in by_customer(&sales)? {
                    let name = self.find_customer(row.customer)?.customer.name;
                    table.row(vec![
                        Cell::Text(name),
                        Cell::Money(row.total),
                        row.share
                            .map_or(Cell::Empty, |share| Cell::Code(percent(share))),
                    ]);
                }
                table.summary(vec![total, Cell::Money(all.total), Cell::Empty]);
            }
            SalesBy::Item => {
                let report = by_item(&sales)?;
                for row in report.rows {
                    let (number, name) = match row.item {
                        Some(number) => {
                            (Cell::Code(number.to_string()), self.find_item(number)?.name)
                        }
                        None => (Cell::Empty, "ללא כרטיס פריט".to_owned()),
                    };
                    // A period may hold more returns by credit note than sales.
                    let sign = if row.quantity < 0 { "-" } else { "" };
                    let quantity = format_quantity(row.quantity.abs());
                    table.row(vec![
                        number,
                        Cell::Text(name),
                        Cell::Code(format!("{sign}{quantity}")),
                        Cell::Money(row.amount),
                    ]);
                }
                if report.unallocated != 0 {
                    table.row(vec![
                        Cell::Empty,
                        Cell::text("זיכויים לפי סכום, ללא שיוך לפריט"),
                        Cell::Empty,
                        Cell::Money(report.unallocated),
                    ]);
                }
                table.summary(vec![
                    total,
                    Cell::Empty,
                    Cell::Empty,
                    Cell::Money(report.total),
                ]);
            }
        }
        Ok(table)
    }

    /// Documents recorded in the journal and credit notes, each dated within the period.
    /// Drafts, quotes and orders are not sales.
    pub fn sales(&self, period: Period) -> Result<Vec<Sale>, StoreError> {
        let range = [period.from().to_string(), period.to().to_string()];
        let conn = self.connection();
        // One snapshot, so that the reports agree with themselves while others write.
        let tx = conn.unchecked_transaction()?;

        let mut statement = tx.prepare(
            "SELECT id FROM document WHERE number IS NOT NULL AND posted = 1 \
             AND kind NOT IN ('quote', 'order', 'stock-out', 'stock-in') AND date BETWEEN ?1 AND ?2",
        )?;
        let ids = statement
            .query_map(range.clone(), |row| row.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        let mut sales = Vec::new();
        for id in ids {
            let document = document::read_document(&tx, id)?;
            sales.push(Sale {
                date: document.content.date,
                customer: document.content.customer,
                credit: false,
                net: document.totals.subtotal,
                vat: document.totals.vat,
                lines: sale_lines(&document)?,
            });
        }

        let mut statement = tx.prepare(
            "SELECT c.number, c.date, c.amount, c.vat, c.document_id FROM credit_note c \
             JOIN document d ON d.id = c.document_id \
             WHERE d.kind NOT IN ('quote', 'order', 'stock-out', 'stock-in') AND c.date BETWEEN ?1 AND ?2",
        )?;
        let notes = statement
            .query_map(range, |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })?
            .collect::<Result<Vec<(u32, String, i64, i64, i64)>, _>>()?;
        for (number, date, amount, vat, original) in notes {
            let original = document::read_document(&tx, original)?;
            let lines = sale_lines(&original)?;
            let mut statement =
                tx.prepare("SELECT line_no FROM credit_note_line WHERE credit_number = ?1")?;
            let credited = statement
                .query_map([number], |row| row.get(0))?
                .collect::<Result<Vec<u32>, _>>()?;
            sales.push(Sale {
                date: parse_date(&date)?,
                customer: original.content.customer,
                credit: true,
                net: vat - amount,
                vat: -vat,
                lines: credited
                    .into_iter()
                    .filter_map(|line_no| lines.get(usize::try_from(line_no).ok()?.checked_sub(1)?))
                    .map(|line| SaleLine {
                        item: line.item,
                        quantity: -line.quantity,
                        amount: -line.amount,
                    })
                    .collect(),
            });
        }
        // A cancelled document is taken back in the period it was cancelled in, as the
        // journal does.
        let mut statement = tx.prepare(
            "SELECT d.id FROM document_cancellation x JOIN document d ON d.id = x.document_id \
             WHERE d.posted = 1 AND d.kind NOT IN ('quote', 'order', 'stock-out', 'stock-in') AND x.date BETWEEN ?1 AND ?2",
        )?;
        let ids = statement
            .query_map(
                [period.from().to_string(), period.to().to_string()],
                |row| row.get(0),
            )?
            .collect::<Result<Vec<i64>, _>>()?;
        for id in ids {
            let document = document::read_document(&tx, id)?;
            sales.push(Sale {
                date: document.cancelled_on.unwrap_or(document.content.date),
                customer: document.content.customer,
                credit: true,
                net: -document.totals.subtotal,
                vat: -document.totals.vat,
                lines: sale_lines(&document)?
                    .into_iter()
                    .map(|line| SaleLine {
                        quantity: -line.quantity,
                        amount: -line.amount,
                        ..line
                    })
                    .collect(),
            });
        }
        Ok(sales)
    }
}

fn sale_lines(document: &Document) -> Result<Vec<SaleLine>, StoreError> {
    let lines = &document.content.lines;
    lines
        .iter()
        .map(|line| {
            Ok(SaleLine {
                item: line.item,
                quantity: line.quantity,
                amount: line.total()?,
            })
        })
        .collect()
}

/// Basis points as a percentage, for example `64.29%`.
fn percent(basis_points: i64) -> String {
    let sign = if basis_points < 0 { "-" } else { "" };
    let value = basis_points.unsigned_abs();
    format!("{sign}{}.{:02}%", value / 100, value % 100)
}
