//! Queries of the management reports.

use chrono::NaiveDate;

use auden_core::document::DocumentKind;

use crate::{BookDb, FIRST_DONATION_NUMBER, StoreError};

/// The numbers one document type used, in a year and altogether.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberSeries {
    pub label: &'static str,
    pub within: Vec<u32>,
    pub all: Vec<u32>,
}

impl BookDb {
    /// Cheques received by `as_of` that fall due after it, as customer and sum of each.
    /// Bounced cheques and those of cancelled receipts are left out.
    pub fn deferred_cheques(&self, as_of: NaiveDate) -> Result<Vec<(i64, i64)>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT r.customer, SUM(l.amount) FROM receipt_line l \
             JOIN receipt r ON r.number = l.receipt_number \
             LEFT JOIN received_cheque_status s \
             ON s.receipt_number = l.receipt_number AND s.line_no = l.line_no \
             WHERE l.method = 'cheque' AND r.date <= ?1 AND l.due_date > ?1 \
             AND COALESCE(s.status, 'active') = 'active' \
             AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
             GROUP BY r.customer ORDER BY r.customer",
        )?;
        let rows = statement
            .query_map([as_of.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The numbering of every document type, and of receipts, that was used in `year`.
    pub fn number_series(&self, year: i32) -> Result<Vec<NumberSeries>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT kind, number, date FROM document WHERE number IS NOT NULL \
             UNION ALL SELECT CASE WHEN number < ?1 THEN '' ELSE 'donation' END, number, date \
             FROM receipt ORDER BY 1, 2",
        )?;
        let rows = statement
            .query_map([FIRST_DONATION_NUMBER], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let prefix = format!("{year:04}-");
        let mut series = Vec::new();
        for group in rows.chunk_by(|a, b| a.0 == b.0) {
            let within: Vec<u32> = group
                .iter()
                .filter(|row| row.2.starts_with(&prefix))
                .map(|row| row.1)
                .collect();
            if within.is_empty() {
                continue;
            }
            let kind = &group[0].0;
            let label = match kind.as_str() {
                "" => "קבלה",
                "donation" => "קבלת תרומה",
                _ => kind.parse::<DocumentKind>()?.label(),
            };
            series.push(NumberSeries {
                label,
                within,
                all: group.iter().map(|row| row.1).collect(),
            });
        }
        Ok(series)
    }
}
