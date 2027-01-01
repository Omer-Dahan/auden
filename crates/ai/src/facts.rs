//! What a tool may tell the model. Every value has a type that says how it leaves the
//! computer; there is no raw string among them.

use chrono::NaiveDate;

/// What a reference points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefKind {
    Document,
    Receipt,
    Expense,
    Entry,
    BankRow,
    Deposit,
    /// A combination the code computed, numbered within one run.
    Candidate,
}

impl RefKind {
    pub(crate) fn letter(self) -> char {
        match self {
            Self::Document => 'D',
            Self::Receipt => 'R',
            Self::Expense => 'E',
            Self::Entry => 'J',
            Self::BankRow => 'B',
            Self::Deposit => 'K',
            Self::Candidate => 'C',
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Facts {
    /// Written in the code, never read from a book.
    Label(&'static str),
    /// Agorot.
    Money(i64),
    Date(NaiveDate),
    Count(i64),
    /// A customer or supplier card, sent as a token.
    Party(i64),
    /// A record, sent as a token.
    Ref(RefKind, i64),
    /// An account code. The account's name is [`Facts::Free`].
    Account(u32),
    /// Text somebody typed: only card names (as tokens) and dictionary words leave.
    Free(String),
    /// Never leaves, not even as a token.
    Secret(String),
    List(Vec<Facts>),
    Record(Vec<(&'static str, Facts)>),
}

impl std::fmt::Debug for Facts {
    /// Only the shape of the sensitive values, so they cannot reach a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Label(label) => write!(f, "Label({label:?})"),
            Self::Money(agorot) => write!(f, "Money({agorot})"),
            Self::Date(date) => write!(f, "Date({date})"),
            Self::Count(count) => write!(f, "Count({count})"),
            Self::Party(card) => write!(f, "Party({card})"),
            Self::Ref(kind, id) => write!(f, "Ref({kind:?}, {id})"),
            Self::Account(code) => write!(f, "Account({code})"),
            Self::Free(_) => f.write_str("Free(..)"),
            Self::Secret(_) => f.write_str("Secret(..)"),
            Self::List(items) => f.debug_list().entries(items).finish(),
            Self::Record(fields) => f
                .debug_map()
                .entries(fields.iter().map(|(key, value)| (key, value)))
                .finish(),
        }
    }
}
