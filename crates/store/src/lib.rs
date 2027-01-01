//! SQLite storage for auden. The registry file lists the businesses; the books of each
//! business live in a file of their own.

mod account;
mod ai_key;
mod ai_settings;
mod backup;
mod backup_desk;
mod bank;
mod bank_match;
mod bank_recon;
mod book;
mod budget;
mod business;
mod card_match;
mod cash_book;
mod cash_register;
mod cheque;
mod credit_note;
mod customer;
mod deferred_invoice;
mod deposit;
mod doc_admin;
mod document;
mod document_type;
mod donor_summary;
mod edit;
mod exchange_rate;
mod expense;
mod export;
mod home;
mod identifying;
mod identity;
pub use identifying::Identifying;
mod import;
mod import_report;
mod import_template;
mod item;
mod journal;
mod legacy;
mod maintenance;
mod management;
mod opening;
mod pdf;
mod print;
mod private_file;
mod profit;
mod project;
mod purchase;
mod receipt;
mod register;
mod retainer;
mod sales;
mod setting_list;
mod settings;
mod shared;
mod sort_code;
mod tax_allocation;
mod upgrade;
mod user;
mod withholding;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use auden_core::account::AccountError;
use auden_core::bank::BankError;
use auden_core::bank_recon::ReconError;
use auden_core::budget::BudgetError;
use auden_core::business::{BusinessError, BusinessNumber};
use auden_core::card_match::{CardMatchError, LineId};
use auden_core::cash_book::CashError;
use auden_core::cash_register::RegisterError;
use auden_core::cheque::ChequeError;
use auden_core::credit_note::CreditError;
use auden_core::customer::CustomerError;
use auden_core::deposit::DepositError;
use auden_core::document::DocumentError;
use auden_core::expense::ExpenseError;
use auden_core::item::ItemError;
use auden_core::journal::JournalError;
use auden_core::money::RateError;
use auden_core::opening::OpeningError;
use auden_core::project::ProjectError;
use auden_core::receipt::ReceiptError;
use auden_core::retainer::RetainerError;
use auden_core::user::UserError;
use auden_core::vat::VatError;
use rusqlite::{Connection, ErrorCode, OpenFlags, TransactionBehavior};

pub use ai_key::{AiKey, KeyStore, StoredKey};
pub use ai_settings::{
    AI_ACTIONS, AiBook, AiLogRow, AiSend, AiSettings, AiSettingsError, Approval,
};
pub use backup::{
    BackupContents, ListedBackup, Replaced, Restored, create_backup, is_backup_file, list_backups,
    replace_book, restore_backup, restore_business, verify_backup,
};
pub use backup_desk::{BackupKind, BackupSettings, BackupWarning, OnClose, StoredBackup, Written};
pub use bank::{BankAccountCard, BankOpening, ImportReport, RejectedLine, StatementRow};
pub use bank_match::{BankGroup, NewBankGroup};
pub use bank_recon::{
    BankEntry, BankMatch, BankOpenItems, BankProposal, MatchAuditRow, OpenBookLine,
};
pub use book::{BookDb, MonthAuditRow};
pub use card_match::CardMatchAuditRow;
pub use cash_register::{CashAuditRow, CashEdit};
pub use cheque::{
    ChequeAuditRow, ChequeKey, ChequeRow, ChequeSelector, ChequeTarget, OpenInvoice,
    RecordedPayment, SupplierPayment,
};
pub use credit_note::{CreditNote, CreditScope};
pub use customer::CustomerCard;
pub use deposit::{BankAccount, CashLine, Deposit, DepositLine, ReceiptLineRef};
pub use doc_admin::{AdminError, AuditAction, AuditRow, CloseSource};
pub use document::{BookSettings, Document, DocumentReportRow, ImportedDocument, ImportedEntry};
pub use document_type::DocumentType;
pub use donor_summary::{DonorSummary, SummaryLine};
pub use edit::{CellEdit, EditAuditRow, EditError, EntryEdit, ExpenseEdit, Signature};
pub use expense::{ExpenseAccounts, ExpenseInvoice, SupplierBalance, UnallocatedInputs};
pub use export::{Cell, ReportPeriod, ReportRow, ReportTable};
pub use home::{HomeItem, HomeLayout, HomePreset, HomeSection};
pub use identity::Channel;
pub use identity::set_channel;
pub use import::{ImportError, ImportRun, Plan, PlannedRow, RowAction, RunRecord};
pub use import_report::{
    BalanceRow, ImportTotals, SectionCount, counts_text, import_money, report_text, section_counts,
    section_name, totals_text, validation_text,
};
pub use import_template::ImportTemplate;
pub use journal::{
    Corrected, EntryDetail, EntryLock, EntrySource, FoundEntry, JournalFilter, PostOutcome, Posted,
    Reversal, SourceKind,
};
pub use maintenance::{ForeignImport, Imported};
pub use management::NumberSeries;
pub use opening::YearAuditRow;
pub use pdf::{pdf_lines, pdf_report_lines};
pub use print::{PrintFiles, PrintSource};
pub use purchase::{ImportDeclaration, Purchase, PurchaseKind, SelfInvoice};
pub use receipt::{
    Allocation, DonationContent, DonationError, DonationRecord, DonorIdentity,
    FIRST_DONATION_NUMBER, OpenDocument, PaymentAccounts, PendingReport, Receipt,
};
pub use register::{CodeList, RegisterCode};
pub use retainer::{RetainerCard, RetainerCharge};
pub use sales::SalesBy;
pub use setting_list::{ChequeSeries, OptionScreen, SettingCode, SettingList};
pub use settings::{
    ApprovalStatus, BookProfile, BookSetup, Institution, InstitutionKind, PrintHeader,
};
pub use shared::{
    create_data_dirs, create_data_file, default_registry, set_data_dir, share_with_group,
};
pub use tax_allocation::{AllocationEntry, AllocationError};
pub use user::{NewUser, Role, SecurityAuditRow, User};
pub use withholding::{WithholdingAccounts, WithholdingLine, WithholdingSide};

type Migrations = &'static [(u32, &'static str)];

/// How long a connection waits for another process to release its lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

/// Numbered migrations of the registry, in ascending order. Never edit one that has shipped.
const MIGRATIONS: Migrations = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (2, include_str!("../migrations/0002_business_details.sql")),
    (3, include_str!("../migrations/0003_backup_log.sql")),
    (4, include_str!("../migrations/0004_backup_settings.sql")),
    (5, include_str!("../migrations/0005_ai.sql")),
];

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    AiSettings(#[from] AiSettingsError),
    #[error(transparent)]
    TextFile(#[from] auden_core::text_file::TextError),
    #[error("שורה {0}: {1}")]
    ImportRow(usize, Box<StoreError>),
    #[error("ערך לא תקין: {0}")]
    ImportValue(String),
    #[error(transparent)]
    Amount(#[from] auden_core::money::AmountError),
    #[error("הקובץ אינו בקידוד UTF-8: {}", .0.display())]
    NotUtf8Text(PathBuf),
    #[error("לא נמצא כרטיס לקוח יחיד בשם או במספר: {0}")]
    CustomerByName(String),
    #[error("{0} מספר {1} כבר קיים בספר עם תוכן אחר")]
    NumberTaken(&'static str, u32),
    #[error("סה\"כ המסמך בקובץ {file} שונה מהחישוב בספר {book}")]
    TotalMismatch { file: String, book: String },
    #[error("שגיאת קובץ: {0}")]
    Io(#[from] std::io::Error),
    #[error("שגיאת מסד נתונים: {0}")]
    Sqlite(rusqlite::Error),
    #[error(
        "אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבתקופה סגורה. \
         פותחים מחדש עם period reopen (חודש) או opening reopen (שנת מס)"
    )]
    ClosedPeriod,
    #[error("החודש {0} סגור. פותחים אותו מחדש עם period reopen")]
    ClosedMonth(String),
    #[error("החודש {0} כבר סגור")]
    MonthAlreadyClosed(String),
    #[error("החודש {0} אינו סגור")]
    MonthNotClosed(String),
    #[error("חובה לציין סיבה לפתיחת החודש")]
    EmptyMonthReason,
    #[error("לא ניתן להפעיל מצב WAL, מצב היומן הנוכחי: {0}")]
    WalUnavailable(String),
    #[error("קובץ הנתונים נוצר בגרסה חדשה יותר (סכמה {found}, נתמכת עד {supported})")]
    SchemaTooNew { found: u32, supported: u32 },
    #[error("הקובץ לא נמצא: {}", .0.display())]
    FileNotFound(PathBuf),
    #[error(
        "השדרוג לא בוצע כי הגיבוי שלפניו נכשל, והקובץ נשאר בגרסה {version}. \
         תיקיית הגיבוי: {}. {cause}",
        dir.display()
    )]
    UpgradeBackup {
        version: u32,
        dir: PathBuf,
        cause: Box<StoreError>,
    },
    #[error("קובץ הגיבוי פגום: {}", .0.display())]
    BackupCorrupt(PathBuf),
    #[error("הקובץ אינו גיבוי של אודן: {}", .0.display())]
    NotABackup(PathBuf),
    #[error("הגיבוי שייך לעסק {found} ולא לעסק {expected}")]
    WrongBusiness {
        found: BusinessNumber,
        expected: BusinessNumber,
    },
    #[error("מבנה הקובץ {} אינו תואם את גרסת הסכמה שלו. {difference}", file.display())]
    SchemaMismatch { file: PathBuf, difference: String },
    #[error("הקובץ הוא רשימת העוסקים ולא ספר חשבונות: {}", .0.display())]
    RegistryAsBook(PathBuf),
    #[error("הקובץ הוא ספר חשבונות ולא רשימת העוסקים: {}", .0.display())]
    BookAsRegistry(PathBuf),
    #[error("אפשר להדפיס רק מסמך שהופק ויש לו מספר")]
    PrintDraft,
    #[error(transparent)]
    Allocation(#[from] AllocationError),
    #[error("אי אפשר להדפיס מקור: {0}. אפשר להדפיס העתק")]
    AllocationMissing(&'static str),
    #[error("לא נמצא זיכוי מספר {0}")]
    CreditNoteNotFound(u32),
    #[error("יצירת קובץ ה-PDF נכשלה: {0}")]
    Pdf(String),
    #[error("קובץ היעד כבר קיים: {}", .0.display())]
    TargetExists(PathBuf),
    #[error("נתיב שאינו טקסט תקין: {}", .0.display())]
    PathNotUtf8(PathBuf),
    #[error(transparent)]
    Business(#[from] BusinessError),
    #[error("כבר קיים עסק עם המספר {0}")]
    DuplicateNumber(BusinessNumber),
    #[error("לא נמצא עסק עם המספר {0}")]
    BusinessNotFound(BusinessNumber),
    #[error("לעסק כבר יש ספר חשבונות, לכן אי אפשר לשנות את מספרו")]
    NumberHasBook,
    #[error("בספר החשבונות של העסק כבר יש רשומות, ומחיקת העסק הייתה מאבדת אותן")]
    BookNotEmpty,
    #[error(transparent)]
    Customer(#[from] CustomerError),
    #[error("לא נמצא כרטיס מספר {0}")]
    CustomerNotFound(i64),
    #[error("לכרטיס {0} יש מסמכים, קבלות או ריטיינרים, לכן אי אפשר למחוק אותו")]
    CustomerInUse(i64),
    #[error(transparent)]
    Account(#[from] AccountError),
    #[error("כבר קיים חשבון עם הקוד {0}")]
    DuplicateAccount(u32),
    #[error("לא נמצא חשבון עם הקוד {0}")]
    AccountNotFound(u32),
    #[error(transparent)]
    Rate(#[from] RateError),
    #[error("קוד מטבע לא תקין: {0} (שלוש אותיות באנגלית)")]
    InvalidCurrencyCode(String),
    #[error("חסר שם למטבע")]
    EmptyCurrencyName,
    #[error(transparent)]
    Item(#[from] ItemError),
    #[error("כבר קיים פריט מספר {0}")]
    DuplicateItem(u32),
    #[error("לא נמצא פריט מספר {0}")]
    ItemNotFound(u32),
    #[error("לא נמצאה קבוצת פריטים מספר {0}")]
    ItemGroupNotFound(u32),
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error("כבר קיים פרויקט עם הקוד {0}")]
    DuplicateProject(u32),
    #[error("לא נמצא פרויקט עם הקוד {0}")]
    ProjectNotFound(u32),
    #[error(transparent)]
    Vat(#[from] VatError),
    #[error("כבר קיים קוד מיון {0}")]
    DuplicateSortCode(u32),
    #[error(transparent)]
    Budget(#[from] BudgetError),
    #[error(transparent)]
    Cash(#[from] CashError),
    #[error(transparent)]
    CardMatch(#[from] CardMatchError),
    #[error("לא נמצאה שורת יומן {0}")]
    CardLineNotFound(LineId),
    #[error("לא נמצאה התאמת כרטיס מספר {0}")]
    CardMatchNotFound(i64),
    #[error("חובה לציין את שם המשתמש")]
    CardMatchUser,
    #[error("ההתאמה כוללת שורה מתקופה סגורה, לכן חובה לציין סיבה לביטולה")]
    CardUnmatchReason,
    #[error("התנועה מותאמת בכרטיס, יש לבטל את ההתאמה לפני תיקון")]
    CardMatched,
    #[error(transparent)]
    Register(#[from] RegisterError),
    #[error(transparent)]
    Cheque(#[from] ChequeError),
    #[error(transparent)]
    Journal(#[from] JournalError),
    #[error(transparent)]
    Opening(#[from] OpeningError),
    #[error(transparent)]
    Document(#[from] DocumentError),
    #[error(transparent)]
    Expense(#[from] ExpenseError),
    #[error(transparent)]
    Retainer(#[from] RetainerError),
    #[error("לא נמצא ריטיינר מספר {0}")]
    RetainerNotFound(i64),
    #[error("חודש תחילת שנת המס חייב להיות בין 1 ל-12: {0}")]
    FiscalMonth(u32),
    #[error("שם העסק להדפסה הוא שדה חובה")]
    EmptyPrintName,
    #[error("אישור סעיף 46 מסתיים ({until}) לפני שהוא מתחיל ({from})")]
    ApprovalPeriod {
        from: chrono::NaiveDate,
        until: chrono::NaiveDate,
    },
    #[error(transparent)]
    Receipt(#[from] ReceiptError),
    #[error(transparent)]
    Import(#[from] ImportError),
    #[error(transparent)]
    Credit(#[from] CreditError),
    #[error(transparent)]
    Admin(#[from] AdminError),
    #[error(transparent)]
    Donation(#[from] DonationError),
    #[error(transparent)]
    Edit(#[from] EditError),
    #[error(transparent)]
    Deposit(#[from] DepositError),
    #[error(transparent)]
    Bank(#[from] BankError),
    #[error(transparent)]
    Recon(#[from] ReconError),
    #[error(transparent)]
    User(#[from] UserError),
    #[error("לא נמצא קוד {1} בטבלת {0}")]
    CodeNotFound(&'static str, u32),
    #[error("קוד חייב להיות מספר חיובי ושמו אינו יכול להיות ריק")]
    InvalidCode,
    #[error("בטבלת {0} כבר קיים קוד {1}")]
    DuplicateCode(&'static str, u32),
    #[error("סעיף לדוחות חייב להשתייך לקבוצה, ורק סעיף משתייך לקבוצה")]
    SectionGroup,
    #[error("לחשבון הבנק כבר הוגדר מספר שיק")]
    DuplicateChequeSeries,
    #[error("לחשבון הבנק לא הוגדר מספר שיק")]
    ChequeSeriesNotFound,
    #[error("ערך לא תקין בהגדרה {0}")]
    InvalidOption(String),
    #[error("{kind} לא מוכר: {id}. אפשר לבחור: {known}", kind = .0.label(), id = .1, known = .0.catalog().join(", "))]
    UnknownHomeId(HomeSection, String),
    #[error("{kind} מופיע יותר מפעם אחת: {id}", kind = .0.label(), id = .1)]
    RepeatedHomeId(HomeSection, String),
    #[error("מקום לא תקין בשביל {0}: {1} (בין 1 ל-{2})")]
    HomePosition(String, usize, usize),
    #[error("לא נמצא קוד מיון {0}")]
    SortCodeNotFound(u32),
    #[error("קוד מיון {0} כבר משמש בפקודות יומן, לכן אפשר לשנות רק את שמו")]
    SortCodeInUse(u32),
    #[error("סוג קבלה {0} משמש בקבלות, לכן אי אפשר למחוק אותו")]
    CodeInUse(u32),
    #[error("לא נמצאה הפקדה מספר {0}")]
    DepositNotFound(u32),
    #[error("לא נמצאה קבלה מספר {0}")]
    ReceiptNotFound(u32),
    #[error("לא נמצא מסמך מזהה {0}")]
    DocumentNotFound(i64),
    #[error("לא נמצא מסמך {0} מספר {1}")]
    DocumentNumberNotFound(&'static str, u32),
    #[error("לא נמצאה פקודה עם אסמכתא {reference} ומספר {number}")]
    EntryNotFound { reference: String, number: u32 },
    #[error("חשבון {0} אינו מופיע בפקודה")]
    AccountNotInEntry(u32),
    #[error("לפקודה כבר משויך מסמך")]
    ImageAlreadyAttached,
    #[error("הפניה לתמונת המסמך היא שדה חובה")]
    EmptyImage,
    #[error("כבר נקלטה פקודה אחרת עם אסמכתא {reference} ומספר {number}")]
    EntryConflict { reference: String, number: u32 },
    #[error(
        "האסמכתא {0} שמורה למסמכים שהמערכת ממספרת. יש להפיק את המסמך עם doc add (קבלה: receipt add)"
    )]
    ReservedReference(String),
}

/// The message raised by the triggers of `0039_closed_year_lock.sql`. They guard closed months
/// too, so it is only matched, never shown.
const CLOSED_YEAR: &str = "אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. \
                           יש לפתוח את השנה מחדש עם opening reopen";

/// The message raised by the line triggers of `0048_card_match.sql`.
const CARD_MATCHED: &str = "התנועה מותאמת בכרטיס, יש לבטל את ההתאמה לפני תיקון";

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        match &error {
            rusqlite::Error::SqliteFailure(_, Some(message)) if message == CLOSED_YEAR => {
                Self::ClosedPeriod
            }
            rusqlite::Error::SqliteFailure(_, Some(message)) if message == CARD_MATCHED => {
                Self::CardMatched
            }
            _ => Self::Sqlite(error),
        }
    }
}

/// The open, fully migrated businesses registry.
#[derive(Debug)]
pub struct BusinessDb {
    conn: Connection,
    path: PathBuf,
}

impl BusinessDb {
    /// Opens the database at `path`, creating the file if needed, and applies pending migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = legacy::registry_path(path.as_ref());
        let mut backed_up = None;
        let conn = open_migrated(&path, MIGRATIONS, |version| {
            backed_up = Some(upgrade::back_up_registry(&path, version)?);
            Ok(())
        })?;
        if let Some(file) = backed_up {
            upgrade::log(&conn, None, "upgrade", Ok(&file));
        }
        let db = Self { conn, path };
        // The bodies are masked, so failing to remove old ones does not stop the program.
        let _ = db.expire_ai_bodies();
        Ok(db)
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn schema_version(&self) -> Result<u32, StoreError> {
        read_version(&self.conn)
    }
}

/// `before_upgrade` is given the version of an existing file that is about to be upgraded, and
/// its failure leaves the file at that version.
fn open_migrated(
    path: &Path,
    migrations: Migrations,
    before_upgrade: impl FnOnce(u32) -> Result<(), StoreError>,
) -> Result<Connection, StoreError> {
    if shared::is_shared(path) {
        if let Some(dir) = path.parent() {
            create_data_dirs(dir)?;
        }
        create_data_file(path)?;
    }
    let mut conn = connect(path, OpenFlags::default())?;
    conn.pragma_update(None, "foreign_keys", true)?;
    let mode = enable_wal(&conn)?;
    if mode != "wal" {
        return Err(StoreError::WalUnavailable(mode));
    }
    migrate(&mut conn, migrations, before_upgrade)?;
    Ok(conn)
}

/// Every connection to a file is opened here, so that all of them wait for locks.
fn connect(path: &Path, flags: OpenFlags) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// Switches to WAL and returns the resulting journal mode. SQLite reports a busy database here
/// without calling the busy handler, as when two processes convert a new file, so this retries.
fn enable_wal(conn: &Connection) -> rusqlite::Result<String> {
    let deadline = Instant::now() + BUSY_TIMEOUT;
    loop {
        match conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0)) {
            Err(err)
                if err.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

fn read_version(conn: &Connection) -> Result<u32, StoreError> {
    let version = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_version",
        [],
        |row| row.get(0),
    )?;
    Ok(version)
}

fn migrate(
    conn: &mut Connection,
    migrations: Migrations,
    before_upgrade: impl FnOnce(u32) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    // Take the write lock before reading the version, so two processes cannot apply the same step.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY)")?;
    let current = read_version(&tx)?;
    let supported = migrations.last().map_or(0, |&(version, _)| version);
    if current > supported {
        return Err(StoreError::SchemaTooNew {
            found: current,
            supported,
        });
    }
    // Still under the write lock: the backup is of exactly what is upgraded, and a second
    // process finds the upgrade done. A new file has nothing to keep.
    if current > 0 && current < supported {
        before_upgrade(current)?;
    }
    for &(version, sql) in migrations.iter().filter(|&&(version, _)| version > current) {
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO schema_version (version) VALUES (?1)",
            [version],
        )?;
    }
    tx.commit()?;
    Ok(())
}
