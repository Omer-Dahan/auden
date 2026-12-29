//! One test only: it changes the environment of its own test process.

use auden_core::business::{Business, BusinessType, VatStatus};
use auden_store::{BusinessDb, default_registry};

#[test]
fn two_handles_on_the_shared_folder_see_the_same_books() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared");
    // SAFETY: this is the only test of the binary, so no other thread reads the environment.
    unsafe { std::env::set_var("AUDEN_DATA_DIR", &shared) };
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

    let first = BusinessDb::open(default_registry()).unwrap();
    first.add_business(&business).unwrap();
    let _first_book = first.open_book(&business.number).unwrap();

    let second = BusinessDb::open(default_registry()).unwrap();
    assert_eq!(
        second.list_businesses().unwrap(),
        first.list_businesses().unwrap()
    );
    assert_eq!(second.list_businesses().unwrap().len(), 1);
    second.open_book(&business.number).unwrap();
    let book = second.book_path(&business.number).unwrap();
    assert_eq!(book, shared.join("books/513456780.auden.db"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&shared), 0o770);
        assert_eq!(mode(&shared.join("books")), 0o770);
        let registry = shared.join("auden.db");
        for file in [
            &registry,
            &book,
            &shared.join("books/513456780.auden.db-wal"),
        ] {
            assert_eq!(mode(file), 0o660, "{}", file.display());
        }
    }
}
