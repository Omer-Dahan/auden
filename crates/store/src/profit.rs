//! The documents and credit notes that the profit reports are computed from.

use std::collections::{BTreeSet, HashMap};

use auden_core::credit_note::LABEL;
use auden_core::document::line_cost;
use auden_core::journal::parse_date;
use auden_core::profit::{ProfitDocument, ProfitLine};
use auden_core::report::Period;
use rusqlite::{Connection, params};

use crate::{BookDb, StoreError, document};

impl BookDb {
    /// Documents recorded in the journal by number, then credit notes, each dated within the
    /// period. Costs are the ones stored on the lines at issue.
    pub fn profit_documents(&self, period: Period) -> Result<Vec<ProfitDocument>, StoreError> {
        let range = params![period.from().to_string(), period.to().to_string()];
        let tx = self.connection().unchecked_transaction()?;

        let mut statement = tx.prepare(
            "SELECT id FROM document WHERE number IS NOT NULL AND posted = 1 \
             AND kind NOT IN ('quote', 'order', 'stock-out', 'stock-in') AND date BETWEEN ?1 AND ?2 \
             ORDER BY date, kind, number",
        )?;
        let ids = statement
            .query_map(range, |row| row.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        let mut documents = Vec::new();
        for id in ids {
            let original = document::read_document(&tx, id)?;
            documents.push(ProfitDocument {
                date: original.content.date,
                label: original.content.kind.label().to_owned(),
                number: original.number.unwrap_or_default(),
                customer: original.content.customer,
                lines: profit_lines(&tx, id)?,
                unallocated: 0,
            });
        }

        let mut statement = tx.prepare(
            "SELECT c.number, c.date, c.amount, c.vat, c.document_id FROM credit_note c \
             JOIN document d ON d.id = c.document_id \
             WHERE d.kind NOT IN ('quote', 'order', 'stock-out', 'stock-in') AND c.date BETWEEN ?1 AND ?2 \
             ORDER BY c.date, c.number",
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
        for (number, date, amount, vat, original_id) in notes {
            let original = document::read_document(&tx, original_id)?;
            let (by_lines, returned) = returned_lines(&tx, original_id, number)?;
            let lines: Vec<ProfitLine> = profit_lines(&tx, original_id)?
                .into_iter()
                .filter(|line| returned.contains(&line.line_no))
                .map(negated)
                .collect();
            // What a note by amount takes off beyond the lines it returns, so that a cancelled
            // line without a cost leaves no revenue behind in the total.
            let unallocated = if by_lines {
                0
            } else {
                vat - amount - lines.iter().map(|line| line.revenue).sum::<i64>()
            };
            documents.push(ProfitDocument {
                date: parse_date(&date)?,
                label: LABEL.to_owned(),
                number,
                customer: original.content.customer,
                lines,
                unallocated,
            });
        }
        // A cancelled document is taken back in the period it was cancelled in.
        let mut statement = tx.prepare(
            "SELECT d.id FROM document_cancellation x JOIN document d ON d.id = x.document_id \
             WHERE d.posted = 1 AND d.kind NOT IN ('quote', 'order', 'stock-out', 'stock-in') AND x.date BETWEEN ?1 AND ?2 \
             ORDER BY x.date, d.kind, d.number",
        )?;
        let ids = statement
            .query_map(
                params![period.from().to_string(), period.to().to_string()],
                |row| row.get(0),
            )?
            .collect::<Result<Vec<i64>, _>>()?;
        for id in ids {
            let original = document::read_document(&tx, id)?;
            documents.push(ProfitDocument {
                date: original.cancelled_on.unwrap_or(original.content.date),
                label: format!("ביטול {}", original.content.kind.label()),
                number: original.number.unwrap_or_default(),
                customer: original.content.customer,
                lines: profit_lines(&tx, id)?.into_iter().map(negated).collect(),
                unallocated: 0,
            });
        }
        Ok(documents)
    }
}

fn negated(line: ProfitLine) -> ProfitLine {
    ProfitLine {
        quantity: -line.quantity,
        revenue: -line.revenue,
        cost: line.cost.map(|cost| -cost),
        ..line
    }
}

fn profit_lines(conn: &Connection, id: i64) -> Result<Vec<ProfitLine>, StoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT line_no, item, quantity, total, cost FROM document_line \
         WHERE document_id = ?1 ORDER BY line_no",
    )?;
    let rows = statement
        .query_map([id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<Vec<(u32, Option<u32>, i64, i64, Option<i64>)>, _>>()?;
    rows.into_iter()
        .map(|(line_no, item, quantity, revenue, cost)| {
            Ok(ProfitLine {
                line_no,
                item,
                quantity,
                revenue,
                cost: cost.map(|unit| line_cost(quantity, unit)).transpose()?,
            })
        })
        .collect()
}

/// Whether the credit note is by lines, and the lines whose goods it takes back. A note by
/// amount takes back nothing, unless it is the one that cancels the document: then it takes
/// back every line that no note by lines did.
fn returned_lines(
    conn: &Connection,
    document: i64,
    credit: u32,
) -> Result<(bool, BTreeSet<u32>), StoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT l.credit_number, l.line_no FROM credit_note_line l JOIN credit_note c \
         ON c.number = l.credit_number WHERE c.document_id = ?1",
    )?;
    let credited = statement
        .query_map([document], |row| Ok((row.get(1)?, row.get(0)?)))?
        .collect::<Result<HashMap<u32, u32>, _>>()?;
    let own: BTreeSet<u32> = credited
        .iter()
        .filter(|&(_, &number)| number == credit)
        .map(|(&line, _)| line)
        .collect();
    if !own.is_empty() {
        return Ok((true, own));
    }
    let cancels: bool = conn.query_row(
        "SELECT (SELECT SUM(amount) FROM credit_note WHERE document_id = ?1 AND number <= ?2) \
         >= (SELECT total FROM document WHERE id = ?1)",
        params![document, credit],
        |row| row.get(0),
    )?;
    if !cancels {
        return Ok((false, BTreeSet::new()));
    }
    let mut statement =
        conn.prepare_cached("SELECT line_no FROM document_line WHERE document_id = ?1")?;
    let mut left = statement
        .query_map([document], |row| row.get(0))?
        .collect::<Result<BTreeSet<u32>, _>>()?;
    left.retain(|line| !credited.contains_key(line));
    Ok((false, left))
}
