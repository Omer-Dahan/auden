//! The settings of a book beyond posting: its fiscal year, the header printed on documents and
//! the public institution that receives donations.

use auden_core::business::Business;
use auden_core::journal::parse_date;
use chrono::NaiveDate;
use rusqlite::{Connection, params};

use crate::document::write_settings;
use crate::receipt::{conversion, write_payment_accounts};
use crate::user::SETTINGS_ACTION;
use crate::{
    BookDb, BookSettings, PaymentAccounts, StoreError, WithholdingAccounts, journal, withholding,
};

/// The business details as printed. They start as a copy of the registry and are then the
/// book's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintHeader {
    pub name: String,
    pub number: String,
    pub address: String,
    pub phone: String,
    pub email: String,
}

/// How long before its last day an approval is reported as about to expire.
const EXPIRY_NOTICE_DAYS: i64 = 60;

/// The legal form of a public institution, which decides what its registry number is called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstitutionKind {
    Association,
    PublicCompany,
    Trust,
}

impl InstitutionKind {
    pub const ALL: [Self; 3] = [Self::Association, Self::PublicCompany, Self::Trust];

    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Association => "association",
            Self::PublicCompany => "public_company",
            Self::Trust => "trust",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Association => "עמותה",
            Self::PublicCompany => "חברה לתועלת הציבור",
            Self::Trust => "הקדש ציבורי",
        }
    }

    pub fn number_label(self) -> &'static str {
        match self {
            Self::Association => "מספר עמותה",
            Self::PublicCompany => "ח.פ (חל\"צ)",
            Self::Trust => "מספר הקדש",
        }
    }
}

/// The public institution behind the book. The default is a business that is none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Institution {
    pub kind: Option<InstitutionKind>,
    /// The institution's file number at the tax assessor.
    pub tax_file: String,
    /// First day of the section 46 approval. `None` leaves the start open, as in books that
    /// recorded only the last day.
    pub section46_from: Option<NaiveDate>,
    /// Last day of the section 46 approval. Without it there is no approval.
    pub section46_until: Option<NaiveDate>,
    pub donation_income_account: Option<u32>,
}

/// Where a date stands against the section 46 approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalStatus {
    Missing,
    NotYetValid { from: NaiveDate },
    Valid { until: NaiveDate, days_left: i64 },
    Expired { until: NaiveDate },
}

impl ApprovalStatus {
    pub fn is_valid(self) -> bool {
        matches!(self, Self::Valid { .. })
    }

    /// The one line the settings show.
    pub fn describe(self) -> String {
        let day = |date: NaiveDate| date.format("%d/%m/%Y");
        match self {
            Self::Missing => "לא הוגדר אישור סעיף 46".to_owned(),
            Self::NotYetValid { from } => format!("יהיה בתוקף מ-{}", day(from)),
            Self::Valid { days_left: 0, .. } => "יפוג היום".to_owned(),
            Self::Valid { days_left: 1, .. } => "יפוג מחר".to_owned(),
            Self::Valid { days_left, .. } if days_left <= EXPIRY_NOTICE_DAYS => {
                format!("יפוג בעוד {days_left} ימים")
            }
            Self::Valid { until, .. } => format!("בתוקף עד {}", day(until)),
            Self::Expired { until } => format!("פג ב-{}", day(until)),
        }
    }
}

impl Institution {
    /// Both end dates of the approval are valid days.
    pub fn approval_on(&self, date: NaiveDate) -> ApprovalStatus {
        let Some(until) = self.section46_until else {
            return ApprovalStatus::Missing;
        };
        match self.section46_from {
            Some(from) if date < from => ApprovalStatus::NotYetValid { from },
            _ if date > until => ApprovalStatus::Expired { until },
            _ => ApprovalStatus::Valid {
                until,
                days_left: (until - date).num_days(),
            },
        }
    }
}

/// Everything the settings commands change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookSetup {
    pub settings: BookSettings,
    pub profile: BookProfile,
    pub withholding: WithholdingAccounts,
    pub payments: PaymentAccounts,
    pub institution: Institution,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookProfile {
    /// 1 is January.
    pub fiscal_start_month: u32,
    pub header: PrintHeader,
}

impl BookDb {
    pub fn profile(&self) -> Result<BookProfile, StoreError> {
        let profile = self.connection().query_row(
            "SELECT fiscal_start_month, print_name, print_number, print_address, print_phone, \
             print_email FROM book_settings",
            [],
            |row| {
                Ok(BookProfile {
                    fiscal_start_month: row.get(0)?,
                    header: PrintHeader {
                        name: row.get(1)?,
                        number: row.get(2)?,
                        address: row.get(3)?,
                        phone: row.get(4)?,
                        email: row.get(5)?,
                    },
                })
            },
        )?;
        Ok(profile)
    }

    pub fn institution(&self) -> Result<Institution, StoreError> {
        let institution = self.connection().query_row(
            "SELECT institution_kind, institution_tax_file, section46_from, section46_until, \
             donation_income_account FROM book_settings",
            [],
            |row| {
                let date = |column| {
                    row.get::<_, Option<String>>(column)?
                        .map(|text| parse_date(&text).map_err(|err| conversion(column, err)))
                        .transpose()
                };
                let kind: Option<String> = row.get(0)?;
                Ok(Institution {
                    // The column's CHECK allows no other value.
                    kind: InstitutionKind::ALL
                        .into_iter()
                        .find(|known| Some(known.code()) == kind.as_deref()),
                    tax_file: row.get(1)?,
                    section46_from: date(2)?,
                    section46_until: date(3)?,
                    donation_income_account: row.get(4)?,
                })
            },
        )?;
        Ok(institution)
    }

    pub fn save_institution(&self, institution: &Institution) -> Result<(), StoreError> {
        let mut setup = self.setup()?;
        setup.institution = institution.clone();
        self.save_setup(&setup)
    }

    /// The VAT rate to charge, in basis points. An exempt dealer charges none, whatever the
    /// book's rate is.
    pub fn vat_rate(&self) -> Result<u32, StoreError> {
        if self.vat_exempt() {
            return Ok(0);
        }
        Ok(self.settings()?.vat_rate)
    }

    pub fn save_profile(&self, profile: &BookProfile) -> Result<(), StoreError> {
        let mut setup = self.setup()?;
        setup.profile = profile.clone();
        self.save_setup(&setup)
    }

    /// Stores both or, when either is rejected, neither.
    pub fn save_settings_and_profile(
        &self,
        settings: &BookSettings,
        profile: &BookProfile,
    ) -> Result<(), StoreError> {
        let mut setup = self.setup()?;
        setup.settings = *settings;
        setup.profile = profile.clone();
        self.save_setup(&setup)
    }

    pub fn setup(&self) -> Result<BookSetup, StoreError> {
        Ok(BookSetup {
            settings: self.settings()?,
            profile: self.profile()?,
            withholding: self.withholding_accounts()?,
            payments: self.payment_accounts()?,
            institution: self.institution()?,
        })
    }

    /// Stores every changed part or, when any is rejected, none, with one audit row that holds
    /// the old and the new value of each changed field.
    pub fn save_setup(&self, setup: &BookSetup) -> Result<(), StoreError> {
        let tx = self.write()?;
        // Runs on the same connection, so it reads inside the transaction.
        let old = self.setup()?;
        if setup.settings != old.settings {
            write_settings(&tx, &setup.settings)?;
        }
        if setup.profile != old.profile {
            write_profile(&tx, &setup.profile)?;
        }
        if setup.withholding != old.withholding {
            withholding::write_accounts(&tx, &setup.withholding)?;
        }
        if setup.payments != old.payments {
            write_payment_accounts(&tx, &setup.payments)?;
        }
        if setup.institution != old.institution {
            write_institution(&tx, &setup.institution)?;
        }
        let changes: Vec<String> = fields(&old)
            .into_iter()
            .zip(fields(&self.setup()?))
            .filter(|((_, old), (_, new))| old != new)
            .map(|((name, old), (_, new))| format!("{name}: {old:?} -> {new:?}"))
            .collect();
        if !changes.is_empty() {
            self.audit(&tx, SETTINGS_ACTION, &changes.join("; "))?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn fields(setup: &BookSetup) -> [(&'static str, String); 21] {
    let code = |account: Option<u32>| account.map_or_else(|| "-".to_owned(), |c| c.to_string());
    let BookSetup {
        settings,
        profile,
        withholding,
        payments,
        institution,
    } = setup;
    let date = |day: Option<NaiveDate>| day.map_or_else(|| "-".to_owned(), |d| d.to_string());
    let header = &profile.header;
    [
        ("vat_rate", settings.vat_rate.to_string()),
        ("receivable_account", code(settings.receivable_account)),
        ("vat_account", code(settings.vat_account)),
        ("income_account", code(settings.income_account)),
        ("fiscal_start_month", profile.fiscal_start_month.to_string()),
        ("print_name", header.name.clone()),
        ("print_number", header.number.clone()),
        ("print_address", header.address.clone()),
        ("print_phone", header.phone.clone()),
        ("print_email", header.email.clone()),
        ("withholding_receivable", code(withholding.receivable)),
        ("withholding_payable", code(withholding.payable)),
        ("cash_account", code(payments.cash)),
        ("cheque_account", code(payments.cheque)),
        ("bank_account", code(payments.bank)),
        ("card_account", code(payments.card)),
        (
            "institution_kind",
            institution
                .kind
                .map_or("-", InstitutionKind::code)
                .to_owned(),
        ),
        ("institution_tax_file", institution.tax_file.clone()),
        ("section46_from", date(institution.section46_from)),
        ("section46_until", date(institution.section46_until)),
        (
            "donation_income_account",
            code(institution.donation_income_account),
        ),
    ]
}

fn write_profile(conn: &Connection, profile: &BookProfile) -> Result<(), StoreError> {
    if !(1..=12).contains(&profile.fiscal_start_month) {
        return Err(StoreError::FiscalMonth(profile.fiscal_start_month));
    }
    let header = &profile.header;
    if header.name.trim().is_empty() {
        return Err(StoreError::EmptyPrintName);
    }
    conn.execute(
        "UPDATE book_settings SET fiscal_start_month = ?1, print_name = ?2, print_number = ?3, \
         print_address = ?4, print_phone = ?5, print_email = ?6",
        params![
            profile.fiscal_start_month,
            header.name.trim(),
            header.number.trim(),
            header.address.trim(),
            header.phone.trim(),
            header.email.trim(),
        ],
    )?;
    Ok(())
}

fn write_institution(conn: &Connection, institution: &Institution) -> Result<(), StoreError> {
    if let (Some(from), Some(until)) = (institution.section46_from, institution.section46_until)
        && from > until
    {
        return Err(StoreError::ApprovalPeriod { from, until });
    }
    if let Some(account) = institution.donation_income_account {
        journal::require_account(conn, account)?;
    }
    conn.execute(
        "UPDATE book_settings SET institution_kind = ?1, institution_tax_file = ?2, \
         section46_from = ?3, section46_until = ?4, donation_income_account = ?5",
        params![
            institution.kind.map(InstitutionKind::code),
            institution.tax_file.trim(),
            institution.section46_from.map(|day| day.to_string()),
            institution.section46_until.map(|day| day.to_string()),
            institution.donation_income_account,
        ],
    )?;
    Ok(())
}

/// Fills the print header of a book that has none yet.
pub(crate) fn copy_header(conn: &Connection, business: &Business) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE book_settings SET print_name = ?1, print_number = ?2, print_address = ?3, \
         print_phone = ?4, print_email = ?5 WHERE print_name IS NULL",
        params![
            business.name,
            business.number.as_str(),
            business.address,
            business.phone,
            business.email,
        ],
    )?;
    Ok(())
}
