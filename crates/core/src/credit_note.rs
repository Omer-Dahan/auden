//! Credit notes (חשבונית זיכוי): how much of an original document is still left to reverse and
//! the journal lines that reverse a part of it. Amounts are in agorot.

use crate::account::Side;
use crate::document::IncomeKey;
use crate::journal::JournalLine;
use crate::money::format_agorot;

/// The journal reference and the printed title of a credit note.
pub const LABEL: &str = "חשבונית זיכוי";

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CreditError {
    #[error("אפשר לזכות רק חשבונית מס או חשבונית מס/קבלה, לא {0}")]
    NotCreditable(&'static str),
    #[error("המסמך לא נרשם ביומן ולכן אין מה לזכות")]
    NotPosted,
    #[error("סכום הזיכוי חייב להיות גדול מאפס")]
    NotPositive,
    #[error("סכום הזיכוי {amount} גדול מהיתרה שנותרה לזיכוי במסמך {remaining}")]
    ExceedsRemainder { amount: String, remaining: String },
    #[error("תאריך הזיכוי לא יכול להיות מוקדם מתאריך המסמך המקורי")]
    BeforeOriginal,
    #[error("אין במסמך שורה מספר {0}")]
    UnknownLine(u32),
    #[error("שורה מספר {0} כבר זוכתה")]
    LineCredited(u32),
}

/// What no credit note has reversed yet of the journal entry of the original document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remaining {
    pub receivable: u32,
    /// Net amount left per income account and project.
    pub income: Vec<(IncomeKey, i64)>,
    pub vat_account: Option<u32>,
    pub vat: i64,
}

impl Remaining {
    pub fn net(&self) -> i64 {
        self.income.iter().map(|&(_, amount)| amount).sum()
    }

    /// Including VAT. Never more than the total of the original, so it cannot overflow.
    pub fn total(&self) -> i64 {
        self.net() + self.vat
    }

    /// Reverses `amount`, VAT included. VAT and the income accounts each give their share of
    /// what is left, so crediting the whole remainder leaves exactly nothing.
    pub fn credit_amount(&self, amount: i64) -> Result<Vec<JournalLine>, CreditError> {
        self.check(amount)?;
        let total = self.total();
        let vat = share(self.vat, amount, total);
        let net = amount - vat;
        let left = self.net();
        // Largest remainder: the agorot lost to rounding down go to the largest fractions.
        let mut parts: Vec<(IncomeKey, i64, i128)> = self
            .income
            .iter()
            .filter(|&&(_, available)| available > 0)
            .map(|&(account, available)| {
                let exact = i128::from(available) * i128::from(net);
                let left = i128::from(left);
                // At most `available`, because `net` is at most `left`.
                (account, (exact / left) as i64, exact % left)
            })
            .collect();
        let lost = net - parts.iter().map(|part| part.1).sum::<i64>();
        parts.sort_by_key(|&(account, _, fraction)| (std::cmp::Reverse(fraction), account));
        for part in parts.iter_mut().take(lost as usize) {
            part.1 += 1;
        }
        let mut income: Vec<(IncomeKey, i64)> = parts.into_iter().map(|p| (p.0, p.1)).collect();
        income.sort_unstable();
        Ok(self.reversal(&income, vat))
    }

    /// Reverses whole lines of the original, given as income account and net amount.
    /// `original_vat` over `original_net` is the VAT share of the original document.
    pub fn credit_lines(
        &self,
        lines: &[(IncomeKey, i64)],
        original_net: i64,
        original_vat: i64,
    ) -> Result<Vec<JournalLine>, CreditError> {
        let mut income = std::collections::BTreeMap::<IncomeKey, i64>::new();
        for &(account, amount) in lines {
            *income.entry(account).or_default() += amount;
        }
        let net: i64 = income.values().sum();
        // The last net amount takes all the VAT left, so that no agora of it stays behind.
        let vat = if net == self.net() {
            self.vat
        } else {
            share(original_vat, net, original_net).min(self.vat)
        };
        let amount = net + vat;
        self.check(amount)?;
        let fits = income.iter().all(|(account, &wanted)| {
            self.income
                .iter()
                .any(|&(code, left)| code == *account && wanted <= left)
        });
        if !fits {
            return Err(self.exceeds(amount));
        }
        Ok(self.reversal(&income.into_iter().collect::<Vec<_>>(), vat))
    }

    fn check(&self, amount: i64) -> Result<(), CreditError> {
        if amount <= 0 {
            return Err(CreditError::NotPositive);
        }
        if amount > self.total() {
            return Err(self.exceeds(amount));
        }
        Ok(())
    }

    fn exceeds(&self, amount: i64) -> CreditError {
        CreditError::ExceedsRemainder {
            amount: format_agorot(amount),
            remaining: format_agorot(self.total()),
        }
    }

    /// Income and VAT are debited, the customer is credited.
    fn reversal(&self, income: &[(IncomeKey, i64)], vat: i64) -> Vec<JournalLine> {
        let debit = |((account, project), amount)| JournalLine {
            account,
            project,
            side: Side::Debit,
            amount,
            value_date: None,
            second_reference: None,
            sort_code: None,
        };
        let mut lines: Vec<JournalLine> = income
            .iter()
            .copied()
            .filter(|&(_, amount)| amount > 0)
            .map(debit)
            .collect();
        if let Some(account) = self.vat_account.filter(|_| vat > 0) {
            lines.push(debit(((account, None), vat)));
        }
        lines.push(JournalLine {
            project: None,
            account: self.receivable,
            side: Side::Credit,
            amount: lines.iter().map(|line| line.amount).sum(),
            value_date: None,
            second_reference: None,
            sort_code: None,
        });
        lines
    }
}

/// `part * amount / whole` rounded half up, for non-negative values with `amount <= whole`.
fn share(part: i64, amount: i64, whole: i64) -> i64 {
    if whole == 0 {
        return 0;
    }
    let whole = i128::from(whole);
    ((i128::from(part) * i128::from(amount) + whole / 2) / whole) as i64
}
