use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::document::DocumentError;
use auden_store::{BookSettings, BusinessDb, StoreError};
use tempfile::TempDir;

const NUMBER: &str = "514000009";

fn number() -> BusinessNumber {
    NUMBER.parse().unwrap()
}

fn registry() -> (TempDir, BusinessDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number(),
        kind: BusinessType::Company,
        address: "הרצל 1, חיפה".to_owned(),
        phone: "04-8000000".to_owned(),
        email: "office@example.com".to_owned(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    (dir, db)
}

#[test]
fn a_new_book_has_the_defaults_and_the_registry_header() {
    let (_dir, db) = registry();
    let book = db.open_book(&number()).unwrap();
    assert_eq!(book.settings().unwrap().vat_rate, 1800);
    assert_eq!(book.vat_rate().unwrap(), 1800);
    let profile = book.profile().unwrap();
    assert_eq!(profile.fiscal_start_month, 1);
    assert_eq!(profile.header.name, "בנייה בע\"מ");
    assert_eq!(profile.header.number, NUMBER);
    assert_eq!(profile.header.address, "הרצל 1, חיפה");
    assert_eq!(profile.header.phone, "04-8000000");
    assert_eq!(profile.header.email, "office@example.com");
}

#[test]
fn a_change_persists_across_opens() {
    let (_dir, db) = registry();
    let book = db.open_book(&number()).unwrap();
    let settings = BookSettings {
        vat_rate: 1700,
        ..book.settings().unwrap()
    };
    let mut profile = book.profile().unwrap();
    profile.fiscal_start_month = 4;
    profile.header.name = "שם להדפסה".to_owned();
    book.save_settings_and_profile(&settings, &profile).unwrap();
    drop(book);

    // Reopening must not copy the registry over the edited header.
    let book = db.open_book(&number()).unwrap();
    assert_eq!(book.settings().unwrap().vat_rate, 1700);
    assert_eq!(book.profile().unwrap(), profile);
}

#[test]
fn out_of_range_values_are_rejected_and_nothing_is_saved() {
    let (_dir, db) = registry();
    let book = db.open_book(&number()).unwrap();
    let settings = book.settings().unwrap();
    let profile = book.profile().unwrap();

    let too_high = BookSettings {
        vat_rate: 9901,
        ..settings
    };
    assert!(matches!(
        book.save_settings(&too_high),
        Err(StoreError::Document(DocumentError::VatRateOutOfRange))
    ));

    let mut bad_month = profile.clone();
    bad_month.fiscal_start_month = 13;
    let valid_rate = BookSettings {
        vat_rate: 9900,
        ..settings
    };
    assert!(matches!(
        book.save_settings_and_profile(&valid_rate, &bad_month),
        Err(StoreError::FiscalMonth(13))
    ));
    assert_eq!(book.settings().unwrap(), settings);
    assert_eq!(book.profile().unwrap(), profile);

    book.save_settings(&valid_rate).unwrap();
}
