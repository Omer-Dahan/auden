use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::item::Item;
use auden_store::{BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

fn new_book() -> (TempDir, BookDb) {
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
    (dir, book)
}

fn item(number: u32, group: Option<u32>) -> Item {
    Item {
        number,
        name: "בורג".to_owned(),
        part_number: "AB-10".to_owned(),
        unit: "יחידה".to_owned(),
        cost: 120,
        price: 250,
        vat_code: Some(1),
        group,
        active: true,
    }
}

fn delivery(customer: i64, item: Option<u32>) -> DocumentContent {
    let line = |item| DocumentLine {
        project: None,
        item,
        description: "בורג".to_owned(),
        quantity: 2_000,
        unit_price: 250,
        sort_code: None,
    };
    DocumentContent {
        kind: DocumentKind::DeliveryNote,
        date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![line(item), line(None)],
    }
}

fn customer(book: &BookDb) -> i64 {
    book.add_customer(&Customer {
        name: "דנה".to_owned(),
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
    .unwrap()
}

#[test]
fn item_round_trips_with_its_group() {
    let (_dir, book) = new_book();
    let group = book.add_item_group("חומרה").unwrap();
    let card = item(100, Some(group));
    book.add_item(&card).unwrap();

    assert_eq!(book.find_item(100).unwrap(), card);
    assert_eq!(book.search_items("ab-1").unwrap(), [card]);
    assert!(book.search_items("%").unwrap().is_empty());
    assert_eq!(book.list_item_groups().unwrap()[0].name, "חומרה");
}

#[test]
fn duplicate_item_number_is_rejected() {
    let (_dir, book) = new_book();
    book.add_item(&item(100, None)).unwrap();

    let err = book.add_item(&item(100, None)).unwrap_err();

    assert!(matches!(err, StoreError::DuplicateItem(100)));
    assert_eq!(book.search_items("").unwrap().len(), 1);
}

#[test]
fn unknown_group_is_rejected() {
    let (_dir, book) = new_book();

    let err = book.add_item(&item(100, Some(7))).unwrap_err();

    assert!(matches!(err, StoreError::ItemGroupNotFound(7)));
}

#[test]
fn document_line_keeps_its_item_number() {
    let (_dir, book) = new_book();
    let customer = customer(&book);
    book.add_item(&item(100, None)).unwrap();

    let id = book.add_draft(&delivery(customer, Some(100))).unwrap();
    let lines = book.document(id).unwrap().content.lines;

    assert_eq!(lines[0].item, Some(100));
    assert_eq!(lines[1].item, None);
}

#[test]
fn document_line_with_unknown_item_is_rejected() {
    let (_dir, book) = new_book();
    let customer = customer(&book);

    let err = book.add_draft(&delivery(customer, Some(5))).unwrap_err();

    assert!(matches!(err, StoreError::ItemNotFound(5)));
}
