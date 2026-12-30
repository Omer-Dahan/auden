use std::path::Path;
use std::process::{Command, Output};

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::credit_note::CreditError;
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentError, DocumentKind, DocumentLine};
use auden_core::journal::JournalEntry;
use auden_store::{BookDb, BookSettings, BusinessDb, CreditScope, DocumentType, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "123456782";

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let kind = BusinessType::Licensed;
    let number = BusinessNumber::parse(BUSINESS, kind).unwrap();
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
    (dir, book)
}

fn line(description: &str, quantity: i64) -> DocumentLine {
    DocumentLine {
        project: None,
        item: None,
        description: description.to_owned(),
        quantity: quantity * 1_000,
        unit_price: 10_000,
        sort_code: None,
    }
}

fn content(kind: DocumentKind, lines: Vec<DocumentLine>) -> DocumentContent {
    DocumentContent {
        kind,
        date: date(5),
        due: None,
        customer: 1,
        notes: String::new(),
        lines,
    }
}

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(1), date(31)).unwrap()
}

#[test]
fn each_type_numbers_independently_without_gaps() {
    let (_dir, book) = book();
    let delivery = content(DocumentKind::DeliveryNote, vec![line("ברז", 10)]);
    for expected in 1..=3 {
        for kind in DocumentKind::ALL {
            let goods = content(kind, vec![line("ברז", 1)]);
            let document = if kind == DocumentKind::Return {
                book.add_return(&goods, 1)
            } else if kind == DocumentKind::DeliveryNote {
                book.add_issued(&delivery)
            } else {
                book.add_issued(&goods)
            }
            .unwrap();
            assert_eq!(document.number, Some(expected), "{}", kind.code());
        }
    }
}

#[test]
fn a_converted_order_yields_one_invoice_and_posts_nothing_itself() {
    let (_dir, book) = book();
    let order = content(DocumentKind::Order, vec![line("ברז", 2), line("צינור", 1)]);
    book.add_issued(&order).unwrap();
    assert!(entries(&book).is_empty());
    let convert =
        || book.convert_document(DocumentKind::Order, 1, DocumentKind::TaxInvoice, date(8));
    let invoice = convert().unwrap();
    assert_eq!(invoice.number, Some(1));
    assert_eq!(invoice.content.lines, order.lines);
    assert_eq!(invoice.source, Some((DocumentKind::Order, 1)));
    let source = book.find_document(DocumentKind::Order, 1).unwrap();
    assert_eq!(source.converted_to, Some((DocumentKind::TaxInvoice, 1)));
    assert!(matches!(
        convert(),
        Err(StoreError::Document(DocumentError::AlreadyConverted(_, 1)))
    ));
    let posted = entries(&book);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].reference, DocumentKind::TaxInvoice.label());
    let invoices = book
        .list_documents(DocumentKind::TaxInvoice, date(1), date(31))
        .unwrap();
    assert_eq!(invoices.len(), 1);
}

#[test]
fn a_non_posting_type_posts_nothing() {
    let (_dir, book) = book();
    let current = book.document_type(DocumentKind::TaxInvoice).unwrap();
    book.save_document_type(&DocumentType {
        posts_to_journal: false,
        ..current
    })
    .unwrap();
    let invoice = book
        .add_issued(&content(DocumentKind::TaxInvoice, vec![line("ברז", 1)]))
        .unwrap();
    assert!(entries(&book).is_empty());
    assert!(matches!(
        book.add_credit_note(&invoice, date(9), CreditScope::Amount(100)),
        Err(StoreError::Credit(CreditError::NotPosted))
    ));
}

#[test]
fn default_types_post_only_invoices() {
    let (_dir, book) = book();
    let types = book.document_types().unwrap();
    assert_eq!(types.len(), DocumentKind::ALL.len());
    for entry in types {
        assert_eq!(entry.posts_to_journal, entry.kind.posts_to_journal());
        assert_eq!(entry.name, entry.kind.label());
    }
}

#[test]
fn a_return_takes_back_only_what_was_delivered() {
    let (_dir, book) = book();
    let goods = |kind, quantity| content(kind, vec![line("ברז", quantity)]);
    book.add_issued(&goods(DocumentKind::DeliveryNote, 3))
        .unwrap();
    let back = |quantity| book.add_return(&goods(DocumentKind::Return, quantity), 1);
    let first = back(2).unwrap();
    assert_eq!(first.source, Some((DocumentKind::DeliveryNote, 1)));
    assert!(matches!(
        back(2),
        Err(StoreError::Document(DocumentError::ExceedsDelivered(_)))
    ));
    assert_eq!(back(1).unwrap().number, Some(2));
    assert!(matches!(
        book.add_issued(&goods(DocumentKind::Return, 1)),
        Err(StoreError::Document(DocumentError::ReturnWithoutDelivery))
    ));
    assert!(entries(&book).is_empty());
}

fn auden(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--manifest-path"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
        .args(["--", "--db"])
        .arg(dir.join("auden.db"))
        .args(["--book", BUSINESS])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn command_line_adds_converts_and_configures() {
    let (dir, book) = book();
    let run = |args: &[&str], expected: &str| {
        let output = auden(dir.path(), args);
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(
            printed.contains(expected),
            "{args:?}: {printed}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let add = ["doc", "add", "--type", "quote", "--date", "2026-03-05"];
    let rest = ["--customer", "1", "--line", "ברז|1|100"];
    run(&[&add[..], &rest[..]].concat(), "הצעת מחיר מספר 1");
    run(
        &[
            "doc",
            "convert",
            "quote",
            "1",
            "--to",
            "invoice",
            "--date",
            "2026-03-06",
        ],
        "חשבונית מס מספר 1",
    );
    run(&["doctype", "list"], "order | הזמנה | 6 | לא");
    run(
        &["doctype", "set", "--type", "order", "--name", "הזמנת לקוח"],
        "order | הזמנת לקוח | 6 | לא",
    );
    assert_eq!(entries(&book).len(), 1);
}
