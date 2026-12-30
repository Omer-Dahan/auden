use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::cheque::{ChequeDirection, ChequeError, ChequeRecord, ChequeStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{BookDb, BusinessDb, ChequeSelector, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn number(number: u64) -> ChequeSelector {
    ChequeSelector {
        number,
        ..ChequeSelector::default()
    }
}

fn issued(number: u64, due: NaiveDate, amount: i64, status: ChequeStatus) -> ChequeRecord {
    ChequeRecord {
        direction: ChequeDirection::Issued,
        bank: 10,
        branch: 800,
        number,
        due,
        amount,
        party: "ספק".to_owned(),
        status,
    }
}

/// Received cheques 1 (March, 100.00) and 2 (April, 200.00).
fn filled_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let business: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: business.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&business).unwrap();
    let customer = book
        .add_customer(&Customer {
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
        .unwrap();
    let cheque = |number, due, amount| Payment {
        method: PaymentMethod::Cheque(Cheque {
            bank: 12,
            branch: 600,
            number,
            due,
        }),
        amount,
    };
    let content = ReceiptContent {
        date: date(3, 1),
        customer,
        notes: String::new(),
        payments: vec![
            cheque(1, date(3, 31), 10_000),
            cheque(2, date(4, 1), 20_000),
        ],
    };
    book.add_receipt(&content, &[]).unwrap();
    (dir, book)
}

fn months(book: &BookDb) -> Vec<(ChequeDirection, u32, Vec<u64>, i64)> {
    book.cheque_report(date(1, 1), date(12, 31))
        .unwrap()
        .months
        .into_iter()
        .map(|month| {
            let numbers = month.cheques.iter().map(|c| c.number).collect();
            (month.direction, month.month, numbers, month.total)
        })
        .collect()
}

#[test]
fn a_due_date_change_persists_with_an_audit_row() {
    let (dir, book) = filled_book();

    book.set_cheque_due_date(number(1), date(5, 15), "omer")
        .unwrap();

    drop(book);
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let book = db.open_book(&"514000009".parse().unwrap()).unwrap();
    let report = book.cheque_report(date(5, 1), date(5, 31)).unwrap();
    assert_eq!(report.months[0].cheques[0].due, date(5, 15));
    let audit = book.cheque_audit_log().unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!((audit[0].number, audit[0].user.as_str()), (1, "omer"));
    assert_eq!(
        (audit[0].old_due, audit[0].new_due),
        (date(3, 31), date(5, 15))
    );
}

#[test]
fn the_report_groups_by_due_month_and_leaves_void_cheques_out_of_totals() {
    let (_dir, book) = filled_book();
    for cheque in [
        issued(7, date(4, 10), 500, ChequeStatus::Active),
        issued(8, date(4, 20), 900, ChequeStatus::Cancelled),
    ] {
        book.add_issued_cheque(&cheque).unwrap();
    }
    book.set_cheque_status(number(2), ChequeStatus::Bounced)
        .unwrap();

    use ChequeDirection::{Issued, Received};
    assert_eq!(
        months(&book),
        [
            (Received, 3, vec![1], 10_000),
            (Received, 4, vec![2], 0),
            (Issued, 4, vec![7, 8], 500),
        ]
    );
    let report = book.cheque_report(date(4, 1), date(4, 10)).unwrap();
    assert_eq!((report.received_total, report.issued_total), (0, 500));
}

#[test]
fn an_unclear_or_unknown_cheque_is_refused() {
    let (_dir, book) = filled_book();
    book.add_issued_cheque(&issued(1, date(6, 1), 500, ChequeStatus::Active))
        .unwrap();

    for (selector, expected) in [
        (number(1), ChequeError::Ambiguous(1)),
        (number(9), ChequeError::NotFound(9)),
    ] {
        let err = book
            .set_cheque_due_date(selector, date(7, 1), "omer")
            .unwrap_err();
        assert!(matches!(err, StoreError::Cheque(e) if e == expected));
    }
    assert!(book.cheque_audit_log().unwrap().is_empty());

    let selector = ChequeSelector {
        direction: Some(ChequeDirection::Issued),
        ..number(1)
    };
    let cheque = book
        .set_cheque_due_date(selector, date(7, 1), "omer")
        .unwrap();
    assert_eq!(cheque.due, date(7, 1));
}
