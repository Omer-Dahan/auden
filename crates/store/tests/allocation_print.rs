use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::print::Mark;
use auden_store::{BookDb, BookSettings, BusinessDb, Document, PrintSource, StoreError, pdf_lines};
use chrono::NaiveDate;
use tempfile::TempDir;

const NUMBER: &str = "514000009";
const NOT_YET: &str = "טרם התקבל מספר הקצאה";

fn new_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = NUMBER.parse().unwrap();
    let kind = BusinessType::Company;
    db.add_business(&Business {
        name: "בנייה".to_owned(),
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
        vat_rate: 1_800,
        receivable_account: Some(100),
        vat_account: Some(200),
        income_account: Some(300),
    })
    .unwrap();
    (dir, book)
}

/// A tax invoice above the threshold, to a VAT dealer.
fn invoice(book: &BookDb) -> Document {
    let customer = book
        .add_customer(&Customer {
            name: "לקוח".to_owned(),
            kind: CardKind::Customer,
            tax_id: Some(TaxId::from_source("514000009").unwrap()),
            address: String::new(),
            city: String::new(),
            contact: String::new(),
            phone: String::new(),
            email: String::new(),
            payment_days: 0,
            withholding: WithholdingRate::default(),
            active: true,
            vat_dealer: Some(true),
        })
        .unwrap();
    book.add_issued(&DocumentContent {
        kind: DocumentKind::TaxInvoice,
        date: NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            item: None,
            description: "ייעוץ".to_owned(),
            quantity: 1_000,
            unit_price: 600_000,
            sort_code: None,
            project: None,
        }],
    })
    .unwrap()
}

/// The printed HTML and the lines of the PDF.
fn printed(book: &BookDb, dir: &TempDir, id: i64, mark: Mark) -> (String, Vec<String>) {
    let source = PrintSource::Document(id);
    let files = book.export_print(source, mark, dir.path()).unwrap();
    let html = std::fs::read_to_string(files.html).unwrap();
    let lines = pdf_lines(&book.print_page(source, mark).unwrap()).unwrap();
    (html, lines)
}

#[test]
fn a_pending_original_is_refused_while_a_copy_prints_with_the_note() {
    let (dir, book) = new_book();
    let id = invoice(&book).id;
    let out = dir.path().join("out");

    let refused = book.export_print(PrintSource::Document(id), Mark::Original, &out);
    let Err(error @ StoreError::AllocationMissing(_)) = refused else {
        panic!("{refused:?}");
    };
    assert!(error.to_string().contains("ממתין למספר הקצאה"), "{error}");
    assert!(!out.exists());

    let (html, lines) = printed(&book, &dir, id, Mark::Copy);
    assert!(html.contains(NOT_YET));
    assert!(lines.iter().any(|line| line == NOT_YET), "{lines:?}");
}

#[test]
fn an_entered_number_opens_the_original_and_prints_its_short_form() {
    let (dir, book) = new_book();
    let id = invoice(&book).id;
    book.connection()
        .execute(
            "UPDATE allocation SET status = 'approved', source = 'manual', \
             confirmation_number = '20260601000000123456789' WHERE document_id = ?1",
            [id],
        )
        .unwrap();

    let (html, lines) = printed(&book, &dir, id, Mark::Original);

    let line = "מספר הקצאה: 123456789";
    assert!(
        html.contains("<p class=\"allocation\">מספר הקצאה: <bdi dir=\"ltr\">123456789</bdi></p>")
    );
    assert!(html.contains(".allocation { font-size: 13pt; font-weight: 700; }"));
    assert!(lines.iter().any(|drawn| drawn == line), "{lines:?}");
    assert!(!html.contains("20260601") && !html.contains(NOT_YET));
}

/// The golden PDF predates allocation numbers; the golden HTML is the sheet without one.
#[test]
fn a_document_that_was_never_checked_prints_as_before() {
    let (dir, book) = new_book();
    let id = invoice(&book).id;
    // As for a document issued before the allocation table existed.
    book.connection()
        .execute_batch("DROP TRIGGER allocation_delete; DELETE FROM allocation;")
        .unwrap();

    let files = book
        .export_print(PrintSource::Document(id), Mark::Original, dir.path())
        .unwrap();

    let html = std::fs::read_to_string(files.html).unwrap();
    assert_eq!(html, include_str!("fixtures/unchecked_invoice.html"));
    let pdf = std::fs::read(files.pdf).unwrap();
    assert!(
        pdf == include_bytes!("fixtures/unchecked_invoice.pdf"),
        "the PDF changed"
    );
}
