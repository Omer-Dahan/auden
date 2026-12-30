use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::print::Mark;
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    ApprovalStatus, BookDb, BusinessDb, CodeList, Institution, InstitutionKind, PrintSource,
    RegisterCode, StoreError,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const NUMBER: &str = "514000009";

fn number() -> BusinessNumber {
    NUMBER.parse().unwrap()
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn exempt_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "אור לחסד".to_owned(),
        number: number(),
        kind: BusinessType::Company,
        address: "הרצל 1, חיפה".to_owned(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Exempt,
    })
    .unwrap();
    let book = db.open_book(&number()).unwrap();
    (dir, book)
}

fn approved(from: Option<NaiveDate>, until: Option<NaiveDate>) -> Institution {
    Institution {
        section46_from: from,
        section46_until: until,
        ..Institution::default()
    }
}

#[test]
fn a_vat_exempt_institution_prints_its_registry_number_as_such() {
    let (_dir, book) = exempt_book();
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
            withholding: WithholdingRate::default(),
            active: true,
            vat_dealer: None,
        })
        .unwrap();
    let receipt = book
        .add_receipt(
            &ReceiptContent {
                date: date(2026, 3, 1),
                customer: donor,
                notes: String::new(),
                payments: vec![Payment {
                    method: PaymentMethod::Cash,
                    amount: 10_000,
                }],
            },
            &[],
        )
        .unwrap();
    let html = || {
        book.print_page(PrintSource::Receipt(receipt.number), Mark::Original)
            .unwrap()
            .to_html()
    };
    assert!(html().contains("עוסק פטור"));

    let institution = Institution {
        kind: Some(InstitutionKind::Association),
        ..Institution::default()
    };
    book.save_institution(&institution).unwrap();
    let printed = html();
    assert!(printed.contains("מספר עמותה"), "{printed}");
    assert!(!printed.contains("עוסק פטור"), "{printed}");
}

#[test]
fn both_ends_of_the_approval_are_valid_days() {
    let institution = approved(Some(date(2026, 1, 1)), Some(date(2028, 12, 31)));
    let valid = |day| institution.approval_on(day).is_valid();
    assert!(!valid(date(2025, 12, 31)));
    assert!(valid(date(2026, 1, 1)));
    assert!(valid(date(2028, 12, 31)));
    assert!(!valid(date(2029, 1, 1)));
}

#[test]
fn an_approval_without_a_first_day_is_open_at_the_start_only() {
    let day = date(2026, 6, 1);
    assert!(
        approved(None, Some(day))
            .approval_on(date(2000, 1, 1))
            .is_valid()
    );
    assert_eq!(
        approved(Some(day), None).approval_on(day),
        ApprovalStatus::Missing
    );
}

#[test]
fn the_status_line_names_the_state() {
    let institution = approved(Some(date(2026, 1, 1)), Some(date(2028, 12, 31)));
    let line = |day| institution.approval_on(day).describe();
    assert_eq!(line(date(2025, 6, 1)), "יהיה בתוקף מ-01/01/2026");
    assert_eq!(line(date(2027, 6, 1)), "בתוקף עד 31/12/2028");
    assert_eq!(line(date(2028, 11, 16)), "יפוג בעוד 45 ימים");
    assert_eq!(line(date(2028, 12, 31)), "יפוג היום");
    assert_eq!(line(date(2029, 1, 1)), "פג ב-31/12/2028");
}

#[test]
fn the_settings_persist_and_are_audited() {
    let (_dir, book) = exempt_book();
    assert_eq!(book.institution().unwrap(), Institution::default());
    let institution = Institution {
        kind: Some(InstitutionKind::Trust),
        tax_file: "935000001".to_owned(),
        ..approved(Some(date(2026, 1, 1)), Some(date(2026, 1, 1)))
    };
    book.save_institution(&institution).unwrap();
    assert_eq!(book.institution().unwrap(), institution);
    let log = book.security_audit_log().unwrap();
    assert!(log.last().unwrap().subject.contains("institution_kind"));
}

#[test]
fn a_reversed_period_or_an_unknown_account_stores_nothing() {
    let (_dir, book) = exempt_book();
    let reversed = approved(Some(date(2026, 1, 2)), Some(date(2026, 1, 1)));
    assert!(matches!(
        book.save_institution(&reversed),
        Err(StoreError::ApprovalPeriod { .. })
    ));
    let unknown = Institution {
        donation_income_account: Some(4242),
        ..Institution::default()
    };
    assert!(book.save_institution(&unknown).is_err());
    assert_eq!(book.institution().unwrap(), Institution::default());
}

#[test]
fn only_a_receipt_type_can_be_a_donation_type() {
    let (_dir, book) = exempt_book();
    let row = RegisterCode {
        code: 1,
        name: "תרומה".to_owned(),
        section46: false,
        donation: true,
    };
    book.save_register_code(CodeList::ReceiptType, &row)
        .unwrap();
    assert_eq!(
        book.register_codes(CodeList::ReceiptType).unwrap(),
        [row.clone()]
    );
    assert!(book.save_register_code(CodeList::Bank, &row).is_err());
}
