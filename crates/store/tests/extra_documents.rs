use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentError, DocumentKind, DocumentLine};
use auden_core::search::TextFilter;
use auden_store::{BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

/// An exempt dealer, so a document total equals its line price.
fn new_book() -> (TempDir, BookDb, i64) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "סטודיו".to_owned(),
        number: number.clone(),
        kind: BusinessType::Exempt,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Exempt.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    let customer = book
        .add_customer(&Customer {
            name: "דנה לוי".to_owned(),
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
    (dir, book, customer)
}

fn content(kind: DocumentKind, customer: i64, price: i64) -> DocumentContent {
    DocumentContent {
        kind,
        date: date(1),
        due: None,
        customer,
        notes: "מקור".to_owned(),
        lines: vec![DocumentLine {
            item: None,
            description: "שירות".to_owned(),
            quantity: 1000,
            unit_price: price,
            sort_code: None,
            project: None,
        }],
    }
}

/// Invoices post to the journal; these tests do not need accounts for that.
fn stop_posting(book: &BookDb, kind: DocumentKind) {
    let mut settings = book.document_type(kind).unwrap();
    settings.posts_to_journal = false;
    book.save_document_type(&settings).unwrap();
}

#[test]
fn extra_document_types_are_issued_under_their_own_numbers() {
    let (_dir, book, customer) = new_book();
    for kind in [DocumentKind::StockOut, DocumentKind::StockIn] {
        let note = book.add_issued(&content(kind, customer, 500)).unwrap();
        assert_eq!((note.number, note.posted), (Some(1), false));
        let mut settings = book.document_type(kind).unwrap();
        settings.posts_to_journal = true;
        assert!(book.save_document_type(&settings).is_err());
    }

    stop_posting(&book, DocumentKind::PadInvoice);
    let pad = content(DocumentKind::PadInvoice, customer, 500);
    assert_eq!(book.add_pad_invoice(&pad, 1204).unwrap().number, Some(1204));
    assert!(matches!(
        book.add_pad_invoice(&pad, 1204),
        Err(StoreError::Document(DocumentError::PadNumberTaken(1204)))
    ));
    assert_eq!(book.add_issued(&pad).unwrap().number, Some(1205));
    assert_eq!(book.open_documents(customer).unwrap().len(), 2);
}

#[test]
fn batch_issuing_converts_all_the_documents_or_none() {
    let (_dir, book, customer) = new_book();
    stop_posting(&book, DocumentKind::TaxInvoice);
    for kind in [DocumentKind::Quote, DocumentKind::Order] {
        book.add_issued(&content(kind, customer, 500)).unwrap();
    }
    let sources = [(DocumentKind::Quote, 1), (DocumentKind::Order, 1)];
    let missing = [sources[0], (DocumentKind::Order, 9)];
    let target = DocumentKind::TaxInvoice;

    assert!(book.convert_documents(&missing, target, date(2)).is_err());
    assert_eq!(book.next_number(target).unwrap(), 1);

    let issued = book.convert_documents(&sources, target, date(2)).unwrap();
    assert_eq!(
        issued.iter().map(|d| d.number).collect::<Vec<_>>(),
        [Some(1), Some(2)]
    );
    assert!(book.convert_documents(&sources, target, date(2)).is_err());
}

#[test]
fn a_document_is_copied_to_a_new_number_or_a_draft() {
    let (_dir, book, customer) = new_book();
    book.add_issued(&content(DocumentKind::Quote, customer, 500))
        .unwrap();

    let copy = book
        .copy_document(DocumentKind::Quote, 1, date(5), true)
        .unwrap();
    assert_eq!((copy.number, copy.content.date), (Some(2), date(5)));
    assert_eq!(copy.source, None);

    let draft = book
        .copy_document(DocumentKind::Quote, 1, date(6), false)
        .unwrap();
    assert_eq!(draft.number, None);
    assert_eq!(draft.content.lines, copy.content.lines);
    assert_eq!(book.next_number(DocumentKind::Quote).unwrap(), 3);
}

#[test]
fn the_note_of_an_issued_document_can_be_replaced() {
    let (_dir, book, customer) = new_book();
    book.add_issued(&content(DocumentKind::Quote, customer, 500))
        .unwrap();

    for note in ["ראשונה", "שנייה"] {
        book.update_document_note(DocumentKind::Quote, 1, note, "omer")
            .unwrap();
    }

    let quote = book.find_document(DocumentKind::Quote, 1).unwrap();
    assert_eq!(quote.content.notes, "שנייה");
    assert_eq!(quote.totals.total, 500);
    assert!(
        book.update_document_note(DocumentKind::Quote, 1, "x", " ")
            .is_err()
    );
}

#[test]
fn the_documents_report_filters_by_customer_reference_and_amount() {
    let (_dir, book, customer) = new_book();
    for price in [500, 700] {
        book.add_issued(&content(DocumentKind::Quote, customer, price))
            .unwrap();
    }
    let numbers = |filter: TextFilter| -> Vec<u32> {
        book.documents_report(date(1), date(31), &filter)
            .unwrap()
            .iter()
            .map(|row| row.number)
            .collect()
    };

    assert_eq!(numbers(TextFilter::default()), [1, 2]);
    let by_all = TextFilter {
        reference: Some("2".to_owned()),
        description: Some("דנה".to_owned()),
        amount: Some(700),
    };
    assert_eq!(numbers(by_all), [2]);
    let other = TextFilter {
        description: Some("משה".to_owned()),
        ..TextFilter::default()
    };
    assert!(numbers(other).is_empty());
}
