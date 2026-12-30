use std::path::Path;
use std::process::{Command, Output};

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, CustomerError, TaxId, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_store::{BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";

fn new_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = BUSINESS.parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    (dir, book)
}

fn card(name: &str, kind: CardKind) -> Customer {
    Customer {
        name: name.to_owned(),
        kind,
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
    }
}

fn names(book: &BookDb, text: &str) -> Vec<String> {
    let cards = book.search_customers(text).unwrap();
    cards.into_iter().map(|card| card.customer.name).collect()
}

/// The binary belongs to another package, so it is run through cargo.
fn auden(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.join("auden.db"))
        .args(["--book", BUSINESS, "customer"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn added_card_is_shown_with_all_its_details() {
    let (_dir, book) = new_book();
    let customer = Customer {
        tax_id: Some("12345674".parse().unwrap()),
        address: "הרצל 1".to_owned(),
        city: "חיפה".to_owned(),
        contact: "דנה לוי".to_owned(),
        phone: "04-8000000".to_owned(),
        email: "office@example.com".to_owned(),
        payment_days: 60,
        withholding: "3.5".parse().unwrap(),
        active: false,
        vat_dealer: None,
        ..card("  אבן וסיד  ", CardKind::Both)
    };

    let id = book.add_customer(&customer).unwrap();
    let stored = book.find_customer(id).unwrap();

    assert_eq!(stored.id, id);
    assert_eq!(
        stored.customer,
        Customer {
            name: "אבן וסיד".to_owned(),
            ..customer
        }
    );
    assert_eq!(stored.customer.tax_id.unwrap().as_str(), "012345674");
    assert!(matches!(
        book.find_customer(id + 1),
        Err(StoreError::CustomerNotFound(_))
    ));
}

#[test]
fn lists_by_name_and_searches_substrings() {
    let (_dir, book) = new_book();
    book.add_customer(&card("תעשיות צפון", CardKind::Supplier))
        .unwrap();
    book.add_customer(&Customer {
        city: "אשדוד".to_owned(),
        email: "Sales@example.com".to_owned(),
        ..card("אלון שיווק", CardKind::Customer)
    })
    .unwrap();

    let listed = book.list_customers().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].customer.name, "אלון שיווק");
    assert_eq!(names(&book, "שיות צפ"), ["תעשיות צפון"]);
    assert_eq!(names(&book, "שדו"), ["אלון שיווק"]);
    assert_eq!(names(&book, "sales@"), ["אלון שיווק"]);
    assert!(names(&book, "%").is_empty());
    assert!(names(&book, "אין כזה").is_empty());
}

#[test]
fn rejects_invalid_details() {
    let (_dir, book) = new_book();

    assert_eq!(
        "123456789".parse::<TaxId>(),
        Err(CustomerError::TaxIdCheckDigit("123456789".to_owned()))
    );
    assert_eq!("1234".parse::<TaxId>(), Err(CustomerError::TaxIdLength));
    for rate in ["100.01", "-1", "5.", ".5", "1.234", "abc"] {
        assert!(rate.parse::<WithholdingRate>().is_err(), "{rate}");
    }
    assert!(matches!(
        book.add_customer(&card("   ", CardKind::Customer)),
        Err(StoreError::Customer(CustomerError::EmptyName))
    ));
    assert!(book.list_customers().unwrap().is_empty());
}

#[test]
fn command_line_adds_lists_and_shows_cards() {
    let (dir, book) = new_book();
    let run = |args: &[&str]| {
        let output = auden(dir.path(), args);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };

    run(&[
        "add",
        "--name",
        "אלון שיווק",
        "--type",
        "לקוח",
        "--id-number",
        "012345674",
        "--payment-days",
        "30",
        "--withholding",
        "5",
    ]);
    assert!(run(&["list", "--search", "שיו"]).contains("אלון שיווק"));
    let shown = run(&["show", "1"]);
    assert!(shown.contains("תנאי תשלום בימים: 30"), "{shown}");
    assert!(shown.contains("ניכוי מס במקור: 5%"), "{shown}");

    let rejected = auden(
        dir.path(),
        &[
            "add",
            "--name",
            "x",
            "--type",
            "ספק",
            "--id-number",
            "123456789",
        ],
    );
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    let stderr = String::from_utf8(rejected.stderr).unwrap();
    assert!(stderr.contains("ספרת הביקורת"), "{stderr}");
    assert_eq!(book.list_customers().unwrap().len(), 1);
}

#[test]
fn only_a_card_without_history_is_deleted() {
    let (_dir, book) = new_book();
    let spare = book.add_customer(&card("א", CardKind::Customer)).unwrap();
    let billed = book.add_customer(&card("ב", CardKind::Customer)).unwrap();
    book.add_issued(&DocumentContent {
        kind: DocumentKind::Proforma,
        date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
        due: None,
        customer: billed,
        notes: String::new(),
        lines: vec![DocumentLine {
            project: None,
            item: None,
            description: "מדף".to_owned(),
            quantity: 1_000,
            unit_price: 100,
            sort_code: None,
        }],
    })
    .unwrap();

    book.delete_customer(spare).unwrap();
    assert_eq!(names(&book, ""), ["ב"]);
    assert!(matches!(
        book.delete_customer(billed),
        Err(StoreError::CustomerInUse(id)) if id == billed
    ));
    assert!(matches!(
        book.delete_customer(spare),
        Err(StoreError::CustomerNotFound(_))
    ));
}
