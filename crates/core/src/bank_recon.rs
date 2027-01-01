//! Bank reconciliation (התאמת בנקים): a line of the books is paired with a statement row of
//! the same amount and a near date. Amounts are signed agorot, positive is money into the
//! account: a journal debit of the bank's ledger account, or income in the cash book.

use std::fmt;
use std::str::FromStr;

use chrono::NaiveDate;

/// How far apart the two dates of a match may be, unless another window is chosen.
pub const DEFAULT_WINDOW_DAYS: u32 = 3;

/// The widest window a match accepts, enough for a post-dated cheque.
pub const MAX_WINDOW_DAYS: u32 = 180;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReconError {
    #[error("מזהה תנועה בספרים לא תקין: {0} (j<פקודה>.<שורה> או c<תנועת קופה>)")]
    BookLineText(String),
    #[error("לא נמצאה תנועה {0} בספרים של חשבון הבנק")]
    UnknownBookLine(BookLineId),
    #[error("לא נמצאה שורת דף בנק {0} בחשבון")]
    UnknownStatementLine(i64),
    #[error("התנועה {0} כבר הותאמה")]
    BookLineMatched(BookLineId),
    #[error("שורת דף הבנק {0} כבר הותאמה")]
    StatementLineMatched(i64),
    #[error("הסכומים אינם זהים, ולכן אי אפשר להתאים")]
    AmountMismatch,
    #[error("בין התאריכים {days} ימים, יותר מהחלון שנבחר ({window})")]
    OutsideWindow { days: u64, window: u32 },
    #[error("חלון של {0} ימים רחב מדי, המרבי הוא {MAX_WINDOW_DAYS}")]
    WindowTooWide(u32),
    #[error("ההתאמה כוללת שורה מתקופה סגורה, לכן חובה לציין סיבה לביטולה")]
    ReasonRequired,
    #[error("לא נמצאה התאמה מספר {0}")]
    UnknownMatch(i64),
    #[error("שם המשתמש הוא שדה חובה")]
    EmptyUser,
    #[error("בעסק חד-צידי אין פקודות יומן, ולכן אי אפשר לרשום פקודה משורת בנק")]
    SingleEntry,
    #[error("בפקודה משורת בנק חייבת להיות שורה אחת בדיוק בחשבון הבנק")]
    BankLineCount,
    #[error("בהתאמה קבוצתית יש שורה אחת בצד אחד ושתיים או יותר בצד השני, או עמלה, בלי כפילויות")]
    GroupShape,
    #[error("אין עמלה לרשום: סכום שורות הבנק אינו קטן מסכום התנועות בספרים")]
    NoFee,
    #[error("לא נמצאה התאמה קבוצתית מספר {0}")]
    UnknownGroup(i64),
    #[error("הסיכום גדול מדי")]
    Overflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BookLineId {
    /// A line of a journal entry, both numbered as stored.
    Journal { entry: i64, line: i64 },
    /// A row of the single-entry cash book.
    Cash(i64),
}

impl fmt::Display for BookLineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Journal { entry, line } => write!(f, "j{entry}.{line}"),
            Self::Cash(row) => write!(f, "c{row}"),
        }
    }
}

impl FromStr for BookLineId {
    type Err = ReconError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || ReconError::BookLineText(text.to_owned());
        let number = |part: &str| part.parse().map_err(|_| bad());
        if let Some(row) = text.strip_prefix('c') {
            return Ok(Self::Cash(number(row)?));
        }
        let (entry, line) = text
            .strip_prefix('j')
            .and_then(|rest| rest.split_once('.'))
            .ok_or_else(bad)?;
        Ok(Self::Journal {
            entry: number(entry)?,
            line: number(line)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookLine {
    pub id: BookLineId,
    pub date: NaiveDate,
    pub amount: i64,
    pub reference: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementItem {
    pub id: i64,
    pub date: NaiveDate,
    pub amount: i64,
    pub reference: String,
    pub description: String,
}

/// Whether a book line and a statement row, given as date and amount, may be matched.
pub fn check_match(
    book: (NaiveDate, i64),
    statement: (NaiveDate, i64),
    window: u32,
) -> Result<(), ReconError> {
    if window > MAX_WINDOW_DAYS {
        return Err(ReconError::WindowTooWide(window));
    }
    if book.1 != statement.1 {
        return Err(ReconError::AmountMismatch);
    }
    let days = (book.0 - statement.0).num_days().unsigned_abs();
    if days > u64::from(window) {
        return Err(ReconError::OutsideWindow { days, window });
    }
    Ok(())
}

/// The state of one bank account as of a date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciliation {
    pub to: NaiveDate,
    pub book_balance: i64,
    pub statement_balance: i64,
    pub unmatched_book: Vec<BookLine>,
    pub unmatched_statement: Vec<StatementItem>,
}

impl Reconciliation {
    /// Book balance less statement balance.
    pub fn difference(&self) -> Result<i64, ReconError> {
        self.book_balance
            .checked_sub(self.statement_balance)
            .ok_or(ReconError::Overflow)
    }

    /// Whether the account is fully reconciled. A zero difference is not enough: two open
    /// lines may cancel each other out.
    pub fn reconciled(&self) -> bool {
        self.unmatched_book.is_empty()
            && self.unmatched_statement.is_empty()
            && self.difference() == Ok(0)
            && self.unexplained() == Ok(0)
    }

    /// The part of the difference that the unmatched lines do not account for, such as an
    /// opening balance the statement rows never held.
    pub fn unexplained(&self) -> Result<i64, ReconError> {
        let book = sum(self.unmatched_book.iter().map(|line| line.amount))?;
        let statement = sum(self.unmatched_statement.iter().map(|row| row.amount))?;
        book.checked_sub(statement)
            .and_then(|listed| self.difference().ok()?.checked_sub(listed))
            .ok_or(ReconError::Overflow)
    }
}

pub fn sum(amounts: impl IntoIterator<Item = i64>) -> Result<i64, ReconError> {
    amounts
        .into_iter()
        .try_fold(0_i64, i64::checked_add)
        .ok_or(ReconError::Overflow)
}
