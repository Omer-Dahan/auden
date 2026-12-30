use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::DocumentKind;
use auden_core::journal::JournalEntry;
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_core::report::Period;
use auden_core::statements::profit_and_loss;
use auden_core::vat::{SortCode, VatClass, vat_report};
use auden_store::{
    Allocation, BookDb, BookSettings, BusinessDb, ChequeSelector, CodeList, DonationContent,
    DonationError, FIRST_DONATION_NUMBER, Institution, PaymentAccounts, RegisterCode, StoreError,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;
const CHEQUES: u32 = 130;
const INCOME: u32 = 800;
const OUTSIDE_SORT: u32 = 99;
const SECTION46: u32 = 1;
const PLAIN_DONATION: u32 = 2;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

/// An institution approved for 2026 and 2027, with one donor who has a withholding rate.
fn new_book() -> (TempDir, BookDb, i64) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "אור לחסד".to_owned(),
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
    book.add_sort_code(&SortCode {
        code: OUTSIDE_SORT,
        name: "מחוץ למע\"מ".to_owned(),
        class: VatClass::Outside,
        vat_rate: 0,
    })
    .unwrap();
    for (code, kind) in [
        (RECEIVABLE, AccountType::Asset),
        (CHEQUES, AccountType::Asset),
        (110, AccountType::Asset),
        (INCOME, AccountType::Income),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: Side::Debit,
            kind,
            sort_code: Some(OUTSIDE_SORT),
            vat_code: None,
            report_section: if code == INCOME {
                "4".to_owned()
            } else {
                String::new()
            },
        })
        .unwrap();
    }
    book.save_settings(&BookSettings {
        receivable_account: Some(RECEIVABLE),
        ..book.settings().unwrap()
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(110),
        cheque: Some(CHEQUES),
        bank: Some(110),
        card: Some(110),
    })
    .unwrap();
    book.save_institution(&Institution {
        section46_from: Some(date(2026, 1, 1)),
        section46_until: Some(date(2027, 12, 31)),
        donation_income_account: Some(INCOME),
        ..Institution::default()
    })
    .unwrap();
    for (code, section46) in [(SECTION46, true), (PLAIN_DONATION, false)] {
        book.save_register_code(
            CodeList::ReceiptType,
            &RegisterCode {
                code,
                name: format!("תרומה {code}"),
                section46,
                donation: !section46,
            },
        )
        .unwrap();
    }
    let donor = book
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
            withholding: WithholdingRate::from_hundredths(2_000).unwrap(),
            active: true,
            vat_dealer: None,
        })
        .unwrap();
    (dir, book, donor)
}

fn cheque(number: u64, due: NaiveDate) -> Payment {
    Payment {
        method: PaymentMethod::Cheque(Cheque {
            bank: 12,
            branch: 600,
            number,
            due,
        }),
        amount: 10_000,
    }
}

/// Three cheques of 100.00 received in December 2026, two of them due in 2027.
fn donation(donor: i64) -> DonationContent {
    DonationContent {
        receipt: ReceiptContent {
            date: date(2026, 12, 1),
            customer: donor,
            notes: String::new(),
            payments: vec![
                cheque(1, date(2026, 12, 10)),
                cheque(2, date(2027, 1, 10)),
                cheque(3, date(2027, 2, 10)),
            ],
        },
        receipt_type: SECTION46,
        identity: None,
        purpose: "מלגות".to_owned(),
    }
}

fn year(year: i32) -> Period {
    Period::new(date(year, 1, 1), date(year, 12, 31)).unwrap()
}

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(2026, 1, 1), date(2026, 12, 31))
        .unwrap()
}

/// The income of the donation account in the profit and loss of 2026.
fn donated_income(book: &BookDb) -> i64 {
    let report = profit_and_loss(&book.list_accounts().unwrap(), &entries(book), year(2026));
    report
        .unwrap()
        .sections
        .iter()
        .flat_map(|(_, section)| &section.rows)
        .filter(|row| row.code == INCOME)
        .map(|row| row.amount)
        .sum()
}

fn refusal<T: std::fmt::Debug>(result: Result<T, StoreError>) -> DonationError {
    match result {
        Err(StoreError::Donation(err)) => err,
        other => panic!("expected a donation refusal, got {other:?}"),
    }
}

#[test]
fn three_cheques_in_two_tax_years_make_two_receipts() {
    let (_dir, book, donor) = new_book();
    let receipts = book.add_donation(&donation(donor)).unwrap();
    let summary: Vec<_> = receipts
        .iter()
        .map(|r| (r.number, r.total, r.withheld, r.content.payments.len()))
        .collect();
    assert_eq!(
        summary,
        [
            (FIRST_DONATION_NUMBER, 10_000, 0, 1),
            (FIRST_DONATION_NUMBER + 1, 20_000, 0, 2),
        ]
    );
    assert!(receipts.iter().all(|r| r.content.date == date(2026, 12, 1)));
    let record = book.donation_record(receipts[0].number).unwrap().unwrap();
    assert!(record.approved);
    assert_eq!(
        (record.donor_name.as_str(), record.purpose.as_str()),
        ("דנה", "מלגות")
    );
}

#[test]
fn payment_methods_get_receipts_of_their_own_and_ordinary_numbers_are_separate() {
    let (_dir, book, donor) = new_book();
    let mut mixed = donation(donor);
    mixed.receipt.payments = vec![
        cheque(1, date(2026, 12, 10)),
        Payment {
            method: PaymentMethod::Cash,
            amount: 500,
        },
    ];
    assert_eq!(book.add_donation(&mixed).unwrap().len(), 2);
    let mut content = mixed.receipt;
    content.customer = book
        .add_customer(&Customer {
            withholding: WithholdingRate::default(),
            ..book.find_customer(donor).unwrap().customer
        })
        .unwrap();
    let ordinary = book.add_receipt(&content, &[]).unwrap();
    assert_eq!(ordinary.number, 1);
    let series = book.number_series(2026).unwrap();
    assert!(series.iter().all(|s| s.all.len() < 3), "{series:?}");
}

#[test]
fn an_expired_approval_is_refused_and_takes_no_number() {
    let (_dir, book, donor) = new_book();
    let mut late = donation(donor);
    late.receipt.date = date(2028, 1, 1);
    assert!(matches!(
        refusal(book.add_donation(&late)),
        DonationError::NoApproval(_)
    ));
    late.receipt_type = PLAIN_DONATION;
    let receipts = book.add_donation(&late).unwrap();
    assert_eq!(receipts[0].number, FIRST_DONATION_NUMBER);
    assert!(
        !book
            .donation_record(receipts[0].number)
            .unwrap()
            .unwrap()
            .approved
    );
}

#[test]
fn the_ordinary_path_refuses_a_donation_type() {
    let (_dir, book, donor) = new_book();
    let content = donation(donor).receipt;
    assert_eq!(
        refusal(book.add_typed_receipt(&content, &[], Some(SECTION46))),
        DonationError::OwnPath
    );
}

#[test]
fn a_donation_changes_no_figure_of_the_vat_report() {
    let (_dir, book, donor) = new_book();
    let report = || {
        vat_report(
            &book.list_accounts().unwrap(),
            &book.list_sort_codes().unwrap(),
            book.vat_accounts().unwrap(),
            &entries(&book),
            year(2026),
        )
        .unwrap()
    };
    let before = report();
    book.add_donation(&donation(donor)).unwrap();
    assert_eq!(report(), before);
}

#[test]
fn a_donation_is_income_until_it_is_cancelled() {
    let (_dir, book, donor) = new_book();
    let receipts = book.add_donation(&donation(donor)).unwrap();
    assert_eq!(donated_income(&book), 30_000);
    for receipt in receipts {
        book.cancel_receipt(receipt.number, date(2026, 12, 2), "עומר", "טעות")
            .unwrap();
    }
    assert_eq!(donated_income(&book), 0);
}

#[test]
fn a_donation_is_no_credit_and_closes_no_invoice() {
    let (_dir, book, donor) = new_book();
    let number = book.add_donation(&donation(donor)).unwrap()[0].number;
    assert_eq!(book.customer_credit(donor).unwrap(), 0);
    assert_eq!(book.receipt(number).unwrap().unallocated, 0);
    let allocation = Allocation {
        kind: DocumentKind::TaxInvoice,
        number: 1,
        amount: 100,
    };
    let refused = DonationError::NotACustomerPayment(number);
    assert_eq!(
        refusal(book.close_documents(number, &[allocation])),
        refused
    );
    assert_eq!(
        refusal(book.invoice_from_payment(number, date(2026, 12, 2))),
        refused
    );
}

#[test]
fn a_cheque_of_a_donation_stays_in_its_tax_year() {
    let (_dir, book, donor) = new_book();
    let number = book.add_donation(&donation(donor)).unwrap()[0].number;
    let selector = ChequeSelector {
        number: 1,
        ..ChequeSelector::default()
    };
    assert_eq!(
        refusal(book.set_cheque_due_date(selector, date(2027, 1, 5), "עומר")),
        DonationError::OtherTaxYear(number)
    );
    book.set_cheque_due_date(selector, date(2026, 12, 20), "עומר")
        .unwrap();
}
