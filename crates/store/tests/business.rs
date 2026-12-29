use auden_core::business::{Business, BusinessError, BusinessNumber, BusinessType, VatStatus};
use auden_store::{BusinessDb, StoreError};
use tempfile::TempDir;

fn open_db() -> (TempDir, BusinessDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    (dir, db)
}

fn business(name: &str, number: &str, kind: BusinessType) -> Business {
    Business {
        name: name.to_owned(),
        number: number.parse().unwrap(),
        kind,
        address: "הרצל 1, חיפה".to_owned(),
        phone: "04-8000000".to_owned(),
        email: "office@example.com".to_owned(),
        start_year: Some(2020),
        active: true,
        vat_status: kind.default_vat_status(),
    }
}

#[test]
fn adds_and_lists_several_businesses_in_one_db() {
    let (_dir, db) = open_db();
    let company = business("בנייה בע\"מ", "514000009", BusinessType::Company);
    let mut dealer = business("אבי שיפוצים", "12345674", BusinessType::Exempt);
    dealer.start_year = None;
    dealer.active = false;

    db.add_business(&company).unwrap();
    db.add_business(&dealer).unwrap();

    assert_eq!(db.list_businesses().unwrap(), [dealer, company]);
}

#[test]
fn shows_a_business_by_number_with_or_without_the_leading_zero() {
    let (_dir, db) = open_db();
    let dealer = business("אבי שיפוצים", "12345674", BusinessType::Licensed);
    db.add_business(&dealer).unwrap();

    for number in ["12345674", "012345674"] {
        let found = db.find_business(&number.parse().unwrap()).unwrap();
        assert_eq!(found, dealer);
        assert_eq!(found.vat_status, VatStatus::Liable);
    }
    let missing = db.find_business(&"514000009".parse().unwrap());
    assert!(matches!(missing, Err(StoreError::BusinessNotFound(_))));
}

#[test]
fn rejects_a_duplicate_number() {
    let (_dir, db) = open_db();
    db.add_business(&business("ראשון", "12345674", BusinessType::Licensed))
        .unwrap();

    let err = db
        .add_business(&business("שני", "012345674", BusinessType::Exempt))
        .unwrap_err();

    assert!(matches!(err, StoreError::DuplicateNumber(_)));
    assert_eq!(db.list_businesses().unwrap().len(), 1);
}

#[test]
fn rejects_an_invalid_check_digit() {
    for number in ["123456789", "514000005", "000000000"] {
        assert_eq!(
            number.parse::<BusinessNumber>(),
            Err(BusinessError::CheckDigit(number.to_owned()))
        );
    }
}

#[test]
fn rejects_a_number_of_the_wrong_length() {
    for number in ["1234567", "5140000090", "51400000a"] {
        assert_eq!(
            BusinessNumber::parse(number, BusinessType::Licensed),
            Err(BusinessError::DealerNumberLength)
        );
    }
    assert_eq!(
        BusinessNumber::parse("12345674", BusinessType::Company),
        Err(BusinessError::CompanyNumberLength)
    );
}

#[test]
fn rejects_an_empty_name() {
    let (_dir, db) = open_db();

    let err = db
        .add_business(&business("  ", "12345674", BusinessType::Licensed))
        .unwrap_err();

    assert!(matches!(
        err,
        StoreError::Business(BusinessError::EmptyName)
    ));
    assert!(db.list_businesses().unwrap().is_empty());
}

#[test]
fn updates_the_details_and_keeps_the_number_of_a_business_with_a_book() {
    let (_dir, db) = open_db();
    let first = business("אבי", "12345674", BusinessType::Licensed);
    db.add_business(&first).unwrap();
    let mut renumbered = business("אבי שיפוצים", "513456780", BusinessType::Licensed);
    db.update_business(&first.number, &renumbered).unwrap();
    assert_eq!(db.list_businesses().unwrap(), [renumbered.clone()]);

    db.open_book(&renumbered.number).unwrap();
    let number = renumbered.number.clone();
    renumbered.number = first.number.clone();
    let refused = db.update_business(&number, &renumbered);
    assert!(matches!(refused, Err(StoreError::NumberHasBook)));
}

#[test]
fn deletes_a_business_only_while_its_book_is_empty() {
    let (_dir, db) = open_db();
    let empty = business("ריק", "12345674", BusinessType::Licensed);
    let used = business("פעיל", "513456780", BusinessType::Company);
    db.add_business(&empty).unwrap();
    db.add_business(&used).unwrap();
    db.open_book(&empty.number).unwrap();
    let file = db.book_path(&empty.number).unwrap();
    db.open_book(&used.number)
        .unwrap()
        .connection()
        .execute("INSERT INTO item_group (name) VALUES ('א')", [])
        .unwrap();

    db.delete_business(&empty.number).unwrap();
    assert!(!file.exists());
    let refused = db.delete_business(&used.number);
    assert!(matches!(refused, Err(StoreError::BookNotEmpty)));
    assert!(db.book_path(&used.number).unwrap().exists());
    assert_eq!(db.list_businesses().unwrap(), [used]);
}
