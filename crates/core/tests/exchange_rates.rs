use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::money::{Rate, RateError};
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

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn rate(text: &str) -> Rate {
    text.parse().unwrap()
}

#[test]
fn rate_is_looked_up_by_currency_and_date() {
    let (_dir, book) = new_book();
    book.add_exchange_rate("USD", day(1), rate("3.651"))
        .unwrap();
    book.add_exchange_rate("USD", day(2), rate("3.7")).unwrap();
    book.add_exchange_rate("EUR", day(1), rate("4.02")).unwrap();

    assert_eq!(book.exchange_rate("usd", day(1)).unwrap(), rate("3.651"));
    assert_eq!(book.exchange_rate("USD", day(2)).unwrap(), rate("3.7"));
    assert_eq!(book.exchange_rate("EUR", day(1)).unwrap(), rate("4.02"));
}

#[test]
fn missing_rate_is_refused_even_next_to_a_recorded_date() {
    let (_dir, book) = new_book();
    book.add_exchange_rate("USD", day(1), rate("3.65")).unwrap();

    for (code, date) in [("USD", day(2)), ("EUR", day(1))] {
        assert!(matches!(
            book.exchange_rate(code, date),
            Err(StoreError::Rate(RateError::Missing { .. }))
        ));
    }
}

#[test]
fn update_replaces_a_recorded_rate_only() {
    let (_dir, book) = new_book();
    book.add_exchange_rate("USD", day(1), rate("3.65")).unwrap();

    assert!(matches!(
        book.add_exchange_rate("USD", day(1), rate("3.9")),
        Err(StoreError::Rate(RateError::Duplicate { .. }))
    ));
    assert_eq!(book.exchange_rate("USD", day(1)).unwrap(), rate("3.65"));

    book.update_exchange_rate("USD", day(1), rate("3.9"))
        .unwrap();
    assert_eq!(book.exchange_rate("USD", day(1)).unwrap(), rate("3.9"));

    assert!(matches!(
        book.update_exchange_rate("USD", day(2), rate("3.9")),
        Err(StoreError::Rate(RateError::Missing { .. }))
    ));
}

#[test]
fn unknown_currency_and_bad_rates_are_rejected() {
    let (_dir, book) = new_book();

    assert!(matches!(
        book.add_exchange_rate("XXX", day(1), rate("1")),
        Err(StoreError::Rate(RateError::UnknownCurrency(_)))
    ));
    for text in ["0", "-1", "", "1.1234567"] {
        assert!(text.parse::<Rate>().is_err(), "{text}");
    }
    assert_eq!(rate("0.024567").millionths(), 24_567);
}
