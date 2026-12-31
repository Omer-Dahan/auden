//! A bank statement file (xls, xlsx or delimited text) as statement lines.

use std::path::Path;

use crate::table::{self, Cell, Format, Sheet, TableError};
use auden_core::bank::{BankError, StatementEntry, StatementLine};

/// The header names of a column, the preferred one first.
struct Column {
    label: &'static str,
    names: &'static [&'static str],
}

const DATE: Column = Column {
    label: "תאריך",
    names: &["תאריך ערך", "תאריך", "תאריך פעולה", "date"],
};
const AMOUNT: Column = Column {
    label: "סכום",
    names: &["סכום", "amount"],
};
const DEBIT: Column = Column {
    label: "חובה",
    names: &["חובה", "debit"],
};
const CREDIT: Column = Column {
    label: "זכות",
    names: &["זכות", "credit"],
};
const REFERENCE: Column = Column {
    label: "אסמכתא",
    names: &["אסמכתא", "reference", "ref"],
};
const DESCRIPTION: Column = Column {
    label: "תיאור",
    names: &["תיאור", "פרטים", "תיאור פעולה", "description"],
};

/// Where the money of a row is written.
#[derive(Clone, Copy)]
enum Money {
    Signed(usize),
    Sides { debit: usize, credit: usize },
}

/// Why a file gives no statement lines at all. A bad line does not refuse the file.
#[derive(Debug, thiserror::Error)]
pub enum StatementError {
    #[error(transparent)]
    Table(#[from] TableError),
    #[error(transparent)]
    Columns(#[from] BankError),
}

pub fn read(path: &Path) -> Result<Vec<StatementLine>, StatementError> {
    let workbook = table::read(path)?;
    let sheet = workbook.table()?;
    let delimited = matches!(workbook.format, Format::Delimited { .. });
    Ok(lines(sheet, delimited)?)
}

fn find(sheet: &Sheet, column: &Column) -> Result<Option<usize>, BankError> {
    let titles: Vec<String> = sheet
        .columns
        .iter()
        .map(|title| title.trim().to_lowercase())
        .collect();
    for name in column.names {
        let mut found = (0..titles.len()).filter(|&at| titles[at] == *name);
        if let Some(at) = found.next() {
            return match found.next() {
                Some(_) => Err(BankError::DuplicateColumn(column.label)),
                None => Ok(Some(at)),
            };
        }
    }
    Ok(None)
}

fn lines(sheet: &Sheet, delimited: bool) -> Result<Vec<StatementLine>, BankError> {
    let date = find(sheet, &DATE)?.ok_or(BankError::MissingColumn(DATE.label))?;
    let money = match (find(sheet, &DEBIT)?, find(sheet, &CREDIT)?) {
        (Some(debit), Some(credit)) => Money::Sides { debit, credit },
        (debit, credit) => match find(sheet, &AMOUNT)? {
            Some(at) => Money::Signed(at),
            None => {
                let missing = match (debit, credit) {
                    (Some(_), None) => CREDIT.label,
                    (None, Some(_)) => DEBIT.label,
                    _ => AMOUNT.label,
                };
                return Err(BankError::MissingColumn(missing));
            }
        },
    };
    let reference = find(sheet, &REFERENCE)?;
    let description = find(sheet, &DESCRIPTION)?;
    let named = sheet
        .columns
        .iter()
        .rposition(|title| !title.is_empty())
        .map_or(0, |at| at + 1);

    let lines = sheet.rows.iter().enumerate().map(|(index, row)| {
        let text = |at: Option<usize>| at.map_or_else(String::new, |at| row.cells[at].text());
        let entry = || {
            // A value past the last title means the line was split wrongly, for example by
            // an unquoted thousands comma.
            if delimited && row.cells[named..].iter().any(|cell| *cell != Cell::Empty) {
                return Err(BankError::FieldCount {
                    expected: named,
                    found: row.cells.len(),
                });
            }
            Ok(StatementEntry {
                value_date: sheet
                    .date(index, date)
                    .ok_or_else(|| BankError::Date(row.cells[date].text()))?,
                amount: amount(&row.cells, money)?,
                reference: text(reference),
                description: text(description),
            })
        };
        StatementLine {
            line: row.number as usize,
            entry: entry(),
        }
    });
    Ok(lines.collect())
}

/// Positive is money into the account.
fn amount(cells: &[Cell], money: Money) -> Result<i64, BankError> {
    let amount = match money {
        Money::Signed(at) => agorot(&cells[at])?,
        Money::Sides { debit, credit } => {
            let side = |at: usize| {
                let cell = &cells[at];
                if *cell == Cell::Empty {
                    return Ok(0);
                }
                // A sign in one of the two columns would leave the direction unclear.
                match agorot(cell)? {
                    value if value < 0 => Err(BankError::Amount(cell.text())),
                    value => Ok(value),
                }
            };
            match (side(debit)?, side(credit)?) {
                (0, credit) => credit,
                (debit, 0) => -debit,
                _ => return Err(BankError::BothSides),
            }
        }
    };
    if amount == 0 {
        return Err(BankError::ZeroAmount);
    }
    Ok(amount)
}

fn agorot(cell: &Cell) -> Result<i64, BankError> {
    let value = match cell {
        Cell::Text(text) => match text.strip_prefix('+') {
            Some(rest) => Cell::Text(rest.to_owned()).agorot().filter(|&v| v >= 0),
            None => cell.agorot(),
        },
        _ => cell.agorot(),
    };
    value.ok_or_else(|| BankError::Amount(cell.text()))
}
