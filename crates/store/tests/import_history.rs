use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::import::{
    History, ImportBatch, ImportCustomerAccount, ImportDocument, Mapping, Row, Severity, Source,
};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::report::Period;
use auden_store::{AdminError, BookDb, BookSettings, BusinessDb, ImportRun, RowAction, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const LEDGER: u32 = 1001;
const RECEIVABLE: u32 = 1100;
const VAT: u32 = 2400;
const INCOME: u32 = 8000;
/// The source charged 17%, the book's default is 18%.
const OLD_RATE: u32 = 1700;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn year() -> Period {
    Period::new(date(1, 1), date(12, 31)).unwrap()
}

fn book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for (code, kind) in [
        (LEDGER, AccountType::Asset),
        (RECEIVABLE, AccountType::Asset),
        (VAT, AccountType::Liability),
        (INCOME, AccountType::Income),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: kind.normal_side(),
            kind,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    book.save_settings(&BookSettings {
        vat_rate: 1800,
        receivable_account: Some(RECEIVABLE),
        vat_account: Some(VAT),
        income_account: Some(INCOME),
    })
    .unwrap();
    (dir, book)
}

fn row<T>(key: &str, value: T) -> Row<T> {
    Row {
        key: key.to_owned(),
        value,
    }
}

fn customer(tax_id: Option<TaxId>) -> Customer {
    Customer {
        name: "לקוח".to_owned(),
        kind: CardKind::Customer,
        tax_id,
        address: String::new(),
        city: String::new(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 0,
        withholding: WithholdingRate::default(),
        active: true,
        vat_dealer: None,
    }
}

fn entry(number: u32) -> JournalEntry {
    let line = |account, side, amount| JournalLine {
        account,
        side,
        amount,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    JournalEntry {
        date: date(2, number),
        reference: "יבוא".to_owned(),
        number,
        description: "מכירה".to_owned(),
        status: EntryStatus::Open,
        lines: vec![
            line(LEDGER, Side::Debit, 11_700),
            line(INCOME, Side::Credit, 10_000),
            line(VAT, Side::Credit, 1_700),
        ],
    }
}

fn line() -> DocumentLine {
    DocumentLine {
        description: "עבודה".to_owned(),
        quantity: 1_000,
        unit_price: 10_000,
        sort_code: None,
        item: None,
        project: None,
    }
}

fn document(number: u32) -> ImportDocument {
    ImportDocument {
        kind: DocumentKind::TaxInvoice,
        number,
        date: date(2, number),
        due: None,
        customer: "c1".to_owned(),
        notes: String::new(),
        lines: vec![line()],
        total: 11_700,
        history: Some(History {
            reference: "יבוא".to_owned(),
            number,
            vat_rate: OLD_RATE,
            vat: 1_700,
        }),
    }
}

/// The ledger of the source: two sales to a customer who has an account of their own.
fn entries_only() -> ImportBatch {
    ImportBatch {
        source: Source {
            system: "test".to_owned(),
            fingerprint: "v1".to_owned(),
        },
        customers: vec![row("c1", customer(None))],
        customer_accounts: vec![row(
            "c1",
            ImportCustomerAccount {
                customer: "c1".to_owned(),
                account: LEDGER,
            },
        )],
        entries: vec![row("e1", entry(1)), row("e2", entry(2))],
        ..ImportBatch::default()
    }
}

fn with_documents() -> ImportBatch {
    ImportBatch {
        documents: vec![row("d1", document(1)), row("d2", document(2))],
        ..entries_only()
    }
}

fn run(book: &BookDb, batch: &ImportBatch) -> ImportRun {
    let plan = book.preview_import(batch, &Mapping::default()).unwrap();
    book.run_import(batch, &Mapping::default(), &plan.token)
        .unwrap()
}

#[test]
fn historical_documents_count_as_sales_without_posting_twice() {
    let (_plain_dir, plain) = book();
    run(&plain, &entries_only());
    let (_dir, full) = book();
    let done = run(&full, &with_documents());
    assert_eq!(done.plan.count(RowAction::Blocked), 0);

    assert_eq!(
        full.trial_balance_csv(year()).unwrap(),
        plain.trial_balance_csv(year()).unwrap()
    );
    // The entries credit 100.00 of income each, and the sales report says the same.
    let sales = full.sales(year()).unwrap();
    assert_eq!(sales.iter().map(|sale| sale.net).sum::<i64>(), 20_000);
    assert_eq!(sales.iter().map(|sale| sale.vat).sum::<i64>(), 3_400);

    full.undo_import(done.id).unwrap();
    assert!(full.sales(year()).unwrap().is_empty());
}

#[test]
fn a_historical_document_keeps_its_number_amounts_and_rate() {
    let (_dir, book) = book();
    run(&book, &with_documents());
    let stored = book.find_document(DocumentKind::TaxInvoice, 2).unwrap();
    assert!(stored.historical && stored.posted);
    assert_eq!(stored.vat_rate, OLD_RATE);
    assert_eq!(stored.content.date, date(2, 2));
    assert_eq!((stored.totals.vat, stored.totals.total), (1_700, 11_700));
    assert_eq!(book.next_number(DocumentKind::TaxInvoice).unwrap(), 3);
    assert!(matches!(
        book.cancel_document(DocumentKind::TaxInvoice, 2, date(3, 1), "דנה", "טעות"),
        Err(StoreError::Admin(AdminError::Historical))
    ));
}

#[test]
fn a_document_without_its_entry_blocks_the_run() {
    let (_dir, book) = book();
    let mut batch = with_documents();
    batch.entries.pop();
    let plan = book.preview_import(&batch, &Mapping::default()).unwrap();
    assert_eq!(plan.count(RowAction::Blocked), 1);
}

#[test]
fn a_customer_with_an_account_keeps_the_source_balance_and_posts_to_it() {
    let (_dir, book) = book();
    run(&book, &with_documents());
    let imported = book.list_entries(date(1, 1), date(12, 31)).unwrap();
    assert!(
        imported
            .iter()
            .flat_map(|entry| &entry.lines)
            .all(|line| line.account != RECEIVABLE)
    );

    let card = book.list_customers().unwrap()[0].id;
    let issued = book
        .add_issued(&DocumentContent {
            kind: DocumentKind::TaxInvoice,
            date: date(4, 1),
            due: None,
            customer: card,
            notes: String::new(),
            lines: vec![line()],
        })
        .unwrap();
    assert!(!issued.historical);
    let entries = book.list_entries(date(4, 1), date(4, 1)).unwrap();
    assert_eq!(entries[0].lines[0].account, LEDGER);

    book.set_customer_account(card, None).unwrap();
    assert_eq!(book.customer_account(card).unwrap(), None);
}

#[test]
fn a_wrong_check_digit_imports_with_a_warning() {
    let (_dir, book) = book();
    let mut batch = entries_only();
    batch.customers[0].value = customer(Some(TaxId::from_source("12345678").unwrap()));
    let done = run(&book, &batch);
    let warnings: Vec<_> = done
        .plan
        .issues
        .iter()
        .filter(|issue| issue.severity == Severity::Warning)
        .collect();
    assert_eq!(warnings.len(), 1);
    let stored = book.list_customers().unwrap().remove(0).customer;
    assert_eq!(stored.tax_id.unwrap().as_str(), "12345678");
    assert!("12345678".parse::<TaxId>().is_err());
}
