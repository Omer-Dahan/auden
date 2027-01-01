use std::path::Path;
use std::process::{Command, Output};

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{
    DocumentContent, DocumentError, DocumentKind, DocumentLine, DocumentTotals, parse_quantity,
};
use auden_core::journal::{JournalEntry, JournalLine};
use auden_store::{BookDb, BookSettings, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "123456782";
const KINDS: [DocumentKind; 4] = [
    DocumentKind::TaxInvoice,
    DocumentKind::InvoiceReceipt,
    DocumentKind::Proforma,
    DocumentKind::DeliveryNote,
];

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn line(quantity: &str, unit_price: i64, sort_code: Option<u32>) -> DocumentLine {
    DocumentLine {
        project: None,
        item: None,
        description: "שירות".to_owned(),
        quantity: parse_quantity(quantity).unwrap(),
        unit_price,
        sort_code,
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

fn simple(kind: DocumentKind) -> DocumentContent {
    content(kind, vec![line("1", 10_000, None)])
}

/// A book with a customer, the accounts documents post to and the settings naming them.
fn book_of(kind: BusinessType) -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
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
    for (code, account_type, sort_code) in [
        (100, AccountType::Asset, None),
        (200, AccountType::Liability, None),
        (300, AccountType::Income, None),
        (310, AccountType::Income, Some(7)),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: account_type.normal_side(),
            kind: account_type,
            sort_code,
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

fn book() -> (TempDir, BookDb) {
    book_of(BusinessType::Licensed)
}

fn journal(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(1), date(31)).unwrap()
}

#[test]
fn numbers_each_type_without_gaps() {
    let (_dir, book) = book();
    for kind in KINDS {
        assert_eq!(book.add_issued(&simple(kind)).unwrap().number, Some(1));
        // A deleted draft and a failed issue take no number.
        let draft = book.add_draft(&simple(kind)).unwrap();
        book.delete_draft(draft).unwrap();
        let unknown_income = content(kind, vec![line("1", 100, Some(99))]);
        if kind.posts_to_journal() {
            assert!(matches!(
                book.add_issued(&unknown_income),
                Err(StoreError::Document(DocumentError::NoIncomeAccount(99)))
            ));
        }
        assert_eq!(book.add_issued(&simple(kind)).unwrap().number, Some(2));
        assert_eq!(book.add_issued(&simple(kind)).unwrap().number, Some(3));
        let numbers: Vec<_> = book
            .list_documents(kind, date(1), date(31))
            .unwrap()
            .iter()
            .map(|document| document.number.unwrap())
            .collect();
        assert_eq!(numbers, [1, 2, 3]);
    }
}

#[test]
fn rounds_half_agorot_up() {
    // 18% of 25 agorot is 4.5 and of 75 agorot is 13.5.
    for (price, vat) in [(25, 5), (75, 14), (24, 4), (125, 23)] {
        let totals = content(DocumentKind::TaxInvoice, vec![line("1", price, None)])
            .totals(1800)
            .unwrap();
        assert_eq!(totals.vat, vat, "price {price}");
        assert_eq!(totals.total, price + vat);
    }
    // Half an agora on a line, and a quantity with three decimals.
    assert_eq!(line("0.5", 1, None).total().unwrap(), 1);
    assert_eq!(line("1.375", 1_000, None).total().unwrap(), 1_375);
    assert!(parse_quantity("1.2345").is_err());
    assert!(parse_quantity("0").is_err());
}

#[test]
fn takes_the_vat_rate_from_the_book() {
    let (_dir, book) = book();
    assert_eq!(book.settings().unwrap().vat_rate, 1800);
    let first = book.add_issued(&simple(DocumentKind::TaxInvoice)).unwrap();
    book.save_settings(&BookSettings {
        vat_rate: 1700,
        ..book.settings().unwrap()
    })
    .unwrap();
    let second = book.add_issued(&simple(DocumentKind::TaxInvoice)).unwrap();
    assert_eq!(second.totals.vat, 1_700);
    assert_eq!(book.document(first.id).unwrap().totals.vat, 1_800);
}

#[test]
fn edits_and_deletes_drafts_only() {
    let (_dir, book) = book();
    let draft = book.add_draft(&simple(DocumentKind::TaxInvoice)).unwrap();
    assert!(journal(&book).is_empty());
    let edited = content(DocumentKind::TaxInvoice, vec![line("2", 500, None)]);
    book.update_draft(draft, &edited).unwrap();
    assert_eq!(book.document(draft).unwrap().content, edited);

    let issued = book.issue_document(draft).unwrap();
    let refused = |result: Result<(), StoreError>| {
        assert!(matches!(
            result,
            Err(StoreError::Document(DocumentError::Issued))
        ));
    };
    refused(book.update_draft(draft, &simple(DocumentKind::TaxInvoice)));
    refused(book.delete_draft(draft));
    refused(book.issue_document(draft).map(drop));
    // The database itself refuses too.
    for sql in [
        "UPDATE document SET total = 1",
        "DELETE FROM document",
        "UPDATE document_line SET unit_price = 1",
        "DELETE FROM document_line",
    ] {
        assert!(book.connection().execute(sql, []).is_err(), "{sql}");
    }
    assert_eq!(book.document(draft).unwrap(), issued);
    assert_eq!(journal(&book).len(), 1);
}

#[test]
fn issuing_posts_a_balanced_entry() {
    let (_dir, book) = book();
    let lines = vec![
        line("1", 1_000, None),
        line("1", 2_000, Some(7)),
        line("1", 25, Some(7)),
    ];
    let document = book
        .add_issued(&content(DocumentKind::TaxInvoice, lines))
        .unwrap();
    assert_eq!(
        document.totals,
        DocumentTotals {
            subtotal: 3_025,
            vat: 545,
            total: 3_570
        }
    );
    let entries = journal(&book);
    assert_eq!(entries.len(), 1);
    entries[0].validate().unwrap();
    let posted = |account, side, amount| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    assert_eq!(
        entries[0].lines,
        [
            posted(100, Side::Debit, 3_570),
            posted(300, Side::Credit, 1_000),
            posted(310, Side::Credit, 2_025),
            posted(200, Side::Credit, 545),
        ]
    );
    for kind in [DocumentKind::Proforma, DocumentKind::DeliveryNote] {
        book.add_issued(&simple(kind)).unwrap();
    }
    assert_eq!(journal(&book).len(), 1);
}

#[test]
fn exempt_dealer_charges_no_vat() {
    let (_dir, book) = book_of(BusinessType::Exempt);
    let document = book.add_issued(&simple(DocumentKind::TaxInvoice)).unwrap();
    assert_eq!(document.totals.vat, 0);
    assert_eq!(journal(&book)[0].lines.len(), 2);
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

fn printed(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn command_line_adds_lists_and_shows() {
    let (dir, _book) = book();
    let added = printed(auden(
        dir.path(),
        &[
            "doc",
            "add",
            "--type",
            "חשבונית מס",
            "--date",
            "2026-03-05",
            "--customer",
            "1",
            "--line",
            "ייעוץ|1.5|100",
        ],
    ));
    assert!(added.contains("מספר 1, סה\"כ 177.00"), "{added}");
    let listed = printed(auden(
        dir.path(),
        &[
            "doc",
            "list",
            "--type",
            "invoice",
            "--from",
            "2026-03-01",
            "--to",
            "2026-03-31",
        ],
    ));
    assert!(
        listed.contains("1 | 2026-03-05 | לקוח | 150.00 | 27.00 | 177.00"),
        "{listed}"
    );
    let shown = printed(auden(dir.path(), &["doc", "show", "invoice", "1"]));
    assert!(shown.contains("ייעוץ | 1.5 | 100.00 | 150.00"), "{shown}");
}
