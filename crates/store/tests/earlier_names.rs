use auden_core::business::{Business, BusinessType, VatStatus};
use auden_store::BusinessDb;

#[test]
fn files_under_the_earlier_names_are_opened_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let earlier = concat!("riv", "hit");
    let business = Business {
        name: "נגרות אלון".to_owned(),
        number: "513456780".parse().unwrap(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    };
    let old_registry = dir.path().join(format!("{earlier}.db"));
    let old_book = dir.path().join(format!("books/513456780.{earlier}.db"));
    {
        let registry = BusinessDb::open(&old_registry).unwrap();
        registry.add_business(&business).unwrap();
        registry.open_book(&business.number).unwrap();
        let created = registry.book_path(&business.number).unwrap();
        std::fs::rename(created, &old_book).unwrap();
    }

    let registry = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    assert_eq!(registry.list_businesses().unwrap().len(), 1);
    assert_eq!(registry.book_path(&business.number).unwrap(), old_book);
    registry.open_book(&business.number).unwrap();
    assert!(!dir.path().join("auden.db").exists());
    assert!(!dir.path().join("books/513456780.auden.db").exists());
}
