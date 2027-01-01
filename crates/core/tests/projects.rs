use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::project::Project;
use auden_core::report::Period;
use auden_store::{BookDb, BookSettings, BusinessDb, CreditScope, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn march() -> Period {
    Period::new(date(1), date(31)).unwrap()
}

/// Customer 1, projects 7 and 8, and accounts for invoices and one expense.
fn book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let kind = BusinessType::Licensed;
    let number = BusinessNumber::parse("123456782", kind).unwrap();
    db.add_business(&Business {
        name: "עסק".to_owned(),
        number: number.clone(),
        kind,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: kind.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    book.add_customer(&Customer {
        name: "לקוח".to_owned(),
        kind: CardKind::Customer,
        tax_id: None,
        address: String::new(),
        city: String::new(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 0,
        withholding: WithholdingRate::default(),
        active: true,
        vat_dealer: None,
    })
    .unwrap();
    for (code, account_type) in [
        (100, AccountType::Asset),
        (200, AccountType::Liability),
        (300, AccountType::Income),
        (400, AccountType::Expense),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: account_type.normal_side(),
            kind: account_type,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    book.save_settings(&BookSettings {
        receivable_account: Some(100),
        vat_account: Some(200),
        income_account: Some(300),
        ..book.settings().unwrap()
    })
    .unwrap();
    for code in [7, 8] {
        book.add_project(&Project {
            code,
            name: format!("פרויקט {code}"),
            active: true,
        })
        .unwrap();
    }
    (dir, book)
}

fn invoice(book: &BookDb, lines: &[(i64, Option<u32>)]) -> Result<(), StoreError> {
    let lines = lines
        .iter()
        .map(|&(unit_price, project)| DocumentLine {
            item: None,
            description: "שורה".to_owned(),
            quantity: 1_000,
            unit_price,
            sort_code: None,
            project,
        })
        .collect();
    book.add_issued(&DocumentContent {
        kind: DocumentKind::TaxInvoice,
        date: date(2),
        due: None,
        customer: 1,
        notes: String::new(),
        lines,
    })?;
    Ok(())
}

fn expense(book: &BookDb, number: u32, amount: i64, project: Option<u32>) {
    let line = |account, side, project| JournalLine {
        account,
        side,
        amount,
        project,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    book.post_entry(&JournalEntry {
        date: date(5),
        reference: "הוצאה".to_owned(),
        number,
        description: String::new(),
        status: EntryStatus::Open,
        lines: vec![
            line(400, Side::Debit, project),
            line(100, Side::Credit, None),
        ],
    })
    .unwrap();
}

#[test]
fn a_document_keeps_the_project_of_its_lines() {
    let (_dir, book) = book();
    invoice(&book, &[(10_000, Some(7)), (5_000, None)]).unwrap();

    let document = book.find_document(DocumentKind::TaxInvoice, 1).unwrap();
    let projects: Vec<_> = document.content.lines.iter().map(|l| l.project).collect();
    assert_eq!(projects, [Some(7), None]);
}

#[test]
fn totals_are_kept_per_project() {
    let (_dir, book) = book();
    invoice(&book, &[(10_000, Some(7)), (20_000, Some(8))]).unwrap();
    invoice(&book, &[(3_000, Some(7))]).unwrap();
    expense(&book, 1, 4_000, Some(7));

    let report = book.project_report(7, march()).unwrap();
    assert_eq!((report.income, report.expense), (13_000, 4_000));
    assert_eq!(report.net(), 9_000);
    assert_eq!(report.unassigned, []);
    assert_eq!(book.project_report(8, march()).unwrap().income, 20_000);
}

#[test]
fn lines_without_a_project_are_reported_as_unassigned() {
    let (_dir, book) = book();
    invoice(&book, &[(10_000, Some(7)), (5_000, None)]).unwrap();
    expense(&book, 1, 2_000, None);

    let report = book.project_report(7, march()).unwrap();
    assert_eq!((report.income, report.expense), (10_000, 0));
    let unassigned: Vec<_> = report
        .unassigned
        .iter()
        .map(|line| (line.account, line.income, line.amount))
        .collect();
    assert_eq!(unassigned, [(300, true, 5_000), (400, false, 2_000)]);
}

#[test]
fn a_credit_note_takes_the_income_back_from_its_project() {
    let (_dir, book) = book();
    invoice(&book, &[(10_000, Some(7)), (20_000, Some(8))]).unwrap();
    let original = book.find_document(DocumentKind::TaxInvoice, 1).unwrap();
    book.add_credit_note(&original, date(3), CreditScope::Lines(&[2]))
        .unwrap();

    assert_eq!(book.project_report(7, march()).unwrap().income, 10_000);
    let other = book.project_report(8, march()).unwrap();
    assert_eq!(other.income, 0);
    assert_eq!(other.unassigned, []);
}

#[test]
fn an_unknown_project_is_refused() {
    let (_dir, book) = book();
    let refused = invoice(&book, &[(10_000, Some(9))]);
    assert!(matches!(refused, Err(StoreError::ProjectNotFound(9))));
}
