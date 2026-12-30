use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::print::{Mark, NOT_A_RECEIPT};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_core::vat::{SortCode, VatClass};
use auden_store::{
    BookDb, BookSettings, BusinessDb, Cell, CodeList, DonationContent, DonationError, Institution,
    PaymentAccounts, PrintSource, RegisterCode, StoreError, pdf_lines,
};
use chrono::{Datelike, NaiveDate};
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

fn refusal<T: std::fmt::Debug>(result: Result<T, StoreError>) -> DonationError {
    match result {
        Err(StoreError::Donation(err)) => err,
        other => panic!("expected a donation refusal, got {other:?}"),
    }
}

/// The waiting list as (receipt number, report number that is being cancelled).
fn waiting(book: &BookDb) -> Vec<(u32, Option<String>)> {
    book.awaiting_report()
        .unwrap()
        .into_iter()
        .map(|pending| (pending.receipt_number, pending.cancels))
        .collect()
}

fn cancel(book: &BookDb, number: u32) {
    book.cancel_receipt(number, date(2026, 12, 2), "עומר", "טעות")
        .unwrap();
}

#[test]
fn cancelling_a_reported_receipt_creates_a_document_that_waits_for_a_report() {
    let (_dir, book, donor) = new_book();
    let receipts = book.add_donation(&donation(donor)).unwrap();
    let (first, second) = (receipts[0].number, receipts[1].number);
    assert_eq!(waiting(&book), [(first, None), (second, None)]);

    book.set_report_number(first, " 111 ").unwrap();
    assert_eq!(waiting(&book), [(second, None)]);

    cancel(&book, first);
    assert_eq!(
        waiting(&book),
        [(first, Some("111".to_owned())), (second, None)]
    );
    assert_eq!(book.awaiting_report().unwrap()[0].date, date(2026, 12, 2));

    book.set_report_number(first, "222").unwrap();
    assert_eq!(waiting(&book), [(second, None)]);
    assert_eq!(
        refusal(book.set_report_number(first, "333")),
        DonationError::NotAwaitingReport(first)
    );
}

#[test]
fn a_receipt_cancelled_before_its_report_has_nothing_to_report() {
    let (_dir, book, donor) = new_book();
    for receipt in book.add_donation(&donation(donor)).unwrap() {
        cancel(&book, receipt.number);
    }
    assert_eq!(waiting(&book), []);
}

#[test]
fn a_report_number_is_given_once_and_only_to_a_section_46_receipt() {
    let (_dir, book, donor) = new_book();
    let receipts = book.add_donation(&donation(donor)).unwrap();
    let (first, second) = (receipts[0].number, receipts[1].number);
    assert_eq!(
        refusal(book.set_report_number(first, "  ")),
        DonationError::EmptyReportNumber
    );
    book.set_report_number(first, "111").unwrap();
    assert_eq!(
        refusal(book.set_report_number(second, "111")),
        DonationError::ReportNumberTaken("111".to_owned())
    );
    let mut plain = donation(donor);
    plain.receipt_type = PLAIN_DONATION;
    let unapproved = book.add_donation(&plain).unwrap()[0].number;
    assert_eq!(
        refusal(book.set_report_number(unapproved, "444")),
        DonationError::NotAwaitingReport(unapproved)
    );
    assert_eq!(waiting(&book), [(second, None)]);
}

#[test]
fn the_annual_summary_equals_the_receipts_less_the_cancellations() {
    let (_dir, book, donor) = new_book();
    let first = book.add_donation(&donation(donor)).unwrap();
    let second = book.add_donation(&donation(donor)).unwrap();
    book.set_report_number(first[0].number, "111").unwrap();
    cancel(&book, second[0].number);
    cancel(&book, second[1].number);
    let mut plain = donation(donor);
    plain.receipt_type = PLAIN_DONATION;
    plain.receipt.payments = vec![cheque(9, date(2026, 12, 20))];
    let third = book.add_donation(&plain).unwrap();

    // Every receipt that was issued, and every one that was cancelled, by tax year.
    let issued = |year: i32| -> (i64, i64) {
        let mut totals = (0, 0);
        for receipt in first.iter().chain(&second).chain(&third) {
            let stored = book.receipt(receipt.number).unwrap();
            let PaymentMethod::Cheque(paid) = stored.content.payments[0].method else {
                panic!("every payment here is a cheque");
            };
            if paid.due.year() == year {
                totals.0 += stored.total;
                if stored.cancelled_on.is_some() {
                    totals.1 += stored.total;
                }
            }
        }
        totals
    };
    for (year, expected) in [(2026, 20_000), (2027, 20_000)] {
        let donors = book.donor_summaries(year, None).unwrap();
        let summed: i64 = donors.iter().map(|d| d.total()).sum();
        let (all, cancelled) = issued(year);
        assert_eq!(summed, all - cancelled, "{year}");
        assert_eq!(summed, expected, "{year}");
        let table = book.donor_table(year, Some(donor)).unwrap();
        assert_eq!(table.rows.last().unwrap().cells[8], Cell::Money(summed));
    }

    let this_year = &book.donor_summaries(2026, None).unwrap()[0];
    assert_eq!(this_year.approved_total(), 10_000);
    let reports: Vec<&str> = this_year.lines.iter().map(|l| l.report_text()).collect();
    assert_eq!(reports, ["111", "לא נדרש"]);
    assert!(book.donor_summaries(2028, None).unwrap().is_empty());
}

#[test]
fn the_donor_letter_says_it_is_not_a_receipt() {
    let (dir, book, donor) = new_book();
    book.add_donation(&donation(donor)).unwrap();
    let source = PrintSource::DonorSummary {
        customer: donor,
        year: 2027,
    };
    let page = book.print_page(source, Mark::Letter).unwrap();
    let files = book.export_print(source, Mark::Letter, dir.path()).unwrap();
    let html = std::fs::read_to_string(files.html).unwrap();
    let pdf = pdf_lines(&page).unwrap().join("\n");
    for text in [NOT_A_RECEIPT, "ריכוז תרומות לשנת המס 2027", "200.00"] {
        assert!(html.contains(text) && pdf.contains(text), "{text}");
    }
    let empty = PrintSource::DonorSummary {
        customer: donor,
        year: 2025,
    };
    assert_eq!(
        refusal(book.print_page(empty, Mark::Letter)),
        DonationError::NothingDonated(2025)
    );
}
