use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::print::Mark;
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    BookDb, BookSettings, BusinessDb, CodeList, DonationContent, DonationError, DonorIdentity,
    Institution, InstitutionKind, PaymentAccounts, PrintSource, RegisterCode, StoreError,
    pdf_lines,
};
use chrono::NaiveDate;
use tempfile::TempDir;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn open_book(kind: BusinessType) -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "אור לחסד".to_owned(),
        number: number.clone(),
        kind,
        address: "רחוב החסד 3, חיפה".to_owned(),
        phone: "04-8000000".to_owned(),
        email: "office@or.example".to_owned(),
        start_year: None,
        active: true,
        vat_status: kind.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    (dir, book)
}

fn donor(book: &BookDb, tax_id: Option<&str>) -> i64 {
    book.add_customer(&Customer {
        name: "דנה לוי".to_owned(),
        kind: CardKind::Customer,
        tax_id: tax_id.map(|id| id.parse().unwrap()),
        address: "הנביאים 12".to_owned(),
        city: "ירושלים".to_owned(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 0,
        withholding: WithholdingRate::default(),
        active: true,
        vat_dealer: None,
    })
    .unwrap()
}

fn content(customer: i64) -> ReceiptContent {
    ReceiptContent {
        date: date(2026, 3, 9),
        customer,
        notes: "תודה".to_owned(),
        payments: vec![Payment {
            method: PaymentMethod::Cheque(Cheque {
                bank: 12,
                branch: 600,
                number: 5001,
                due: date(2026, 3, 30),
            }),
            amount: 123_450,
        }],
    }
}

/// The golden PDF predates donation receipts; the golden HTML is a receipt with no donation.
#[test]
fn a_regular_receipt_prints_exactly_as_before() {
    let (dir, book) = open_book(BusinessType::Company);
    let customer = donor(&book, None);
    let receipt = book.add_receipt(&content(customer), &[]).unwrap();
    let files = book
        .export_print(
            PrintSource::Receipt(receipt.number),
            Mark::Original,
            dir.path(),
        )
        .unwrap();
    let html = std::fs::read_to_string(&files.html).unwrap();
    assert_eq!(html, include_str!("fixtures/regular_receipt.html"));
    let pdf = std::fs::read(&files.pdf).unwrap();
    assert!(
        pdf == include_bytes!("fixtures/regular_receipt.pdf"),
        "the PDF of a regular receipt changed"
    );
}

const SECTION46: u32 = 1;
const PLAIN_DONATION: u32 = 2;
const INCOME: u32 = 800;
const STATEMENT: &str = "למוסד אישור מס הכנסה לענין תרומות לפי סעיף 46 לפקודה";

/// An association approved for 2026, with a receipt type for each sort of donation.
fn institution() -> (TempDir, BookDb) {
    let (dir, book) = open_book(BusinessType::Company);
    for (code, kind) in [
        (100, AccountType::Asset),
        (130, AccountType::Asset),
        (INCOME, AccountType::Income),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: kind.normal_side(),
            kind,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    book.save_settings(&BookSettings {
        receivable_account: Some(100),
        ..book.settings().unwrap()
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(100),
        cheque: Some(130),
        bank: Some(100),
        card: Some(100),
    })
    .unwrap();
    book.save_institution(&Institution {
        kind: Some(InstitutionKind::Association),
        tax_file: "935000123".to_owned(),
        section46_from: Some(date(2026, 1, 1)),
        section46_until: Some(date(2026, 12, 31)),
        donation_income_account: Some(INCOME),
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
    (dir, book)
}

fn donate(
    book: &BookDb,
    receipt_type: u32,
    identity: Option<DonorIdentity>,
    tax_id: Option<&str>,
) -> u32 {
    let customer = donor(book, tax_id);
    book.add_donation(&DonationContent {
        receipt: content(customer),
        receipt_type,
        identity,
        purpose: "מלגות".to_owned(),
    })
    .unwrap()[0]
        .number
}

/// The HTML of a printout and the text its PDF draws, after writing both files.
fn outputs(dir: &TempDir, book: &BookDb, number: u32, mark: Mark) -> [String; 2] {
    let source = PrintSource::Receipt(number);
    let files = book.export_print(source, mark, dir.path()).unwrap();
    assert!(std::fs::read(&files.pdf).unwrap().starts_with(b"%PDF-"));
    let page = book.print_page(source, mark).unwrap();
    [
        std::fs::read_to_string(&files.html).unwrap(),
        // Long lines wrap in the PDF.
        pdf_lines(&page).unwrap().join(" "),
    ]
}

fn assert_all(outputs: &[String; 2], expected: &[&str]) {
    for (output, kind) in outputs.iter().zip(["HTML", "PDF"]) {
        for text in expected {
            assert!(output.contains(text), "{kind} is missing {text}");
        }
        assert!(!output.contains("אישור מס הכנסה מס'"), "{kind}");
    }
}

#[test]
fn a_donation_receipt_prints_every_required_field_to_both_outputs() {
    let (dir, book) = institution();
    let number = donate(&book, SECTION46, None, Some("123456782"));
    book.set_report_number(number, "123456789").unwrap();
    let outputs = outputs(&dir, &book, number, Mark::Original);
    assert_all(
        &outputs,
        &[
            "תרומה",
            STATEMENT,
            "מספר אישור דיווח התרומה לרשות המסים 123456789",
            "אור לחסד",
            "מספר עמותה: 514000009",
            "935000123",
            &format!("קבלה על תרומה מספר {number}"),
            "09/03/2026",
            "₪1,234.50",
            "מהות התקבול: תרומה",
            "מלגות",
            "דנה לוי",
            "מספר זהות: 123456782",
            "הנביאים 12, ירושלים",
            "צ'ק 5001",
            "בנק 12",
            "סניף 600",
            "פירעון 30/03/2026",
            "חתימה",
            "מקור",
        ],
    );
}

#[test]
fn the_original_waits_for_the_report_number() {
    let (dir, book) = institution();
    let number = donate(&book, SECTION46, None, Some("123456782"));
    let source = PrintSource::Receipt(number);
    let folder = dir.path().join("print");
    let refused = book.export_print(source, Mark::Original, &folder);
    assert!(matches!(
        refused,
        Err(StoreError::Donation(DonationError::OriginalUnreported(n))) if n == number
    ));
    assert!(!folder.exists());

    for mark in [Mark::Draft, Mark::Copy] {
        let outputs = outputs(&dir, &book, number, mark);
        assert_all(&outputs, &[mark.label(), "טרם דווח"]);
        assert!(outputs.iter().all(|output| !output.contains("מקור")));
    }
}

#[test]
fn a_donor_without_an_id_is_printed_by_the_reporting_number() {
    let (dir, book) = institution();
    let number = donate(&book, SECTION46, Some(DonorIdentity::Anonymous), None);
    let outputs = outputs(&dir, &book, number, Mark::Draft);
    assert_all(&outputs, &["תרומה בעילום שם", "999999999"]);
    for output in &outputs {
        assert!(!output.contains("דנה") && !output.contains("הנביאים"));
    }
}

#[test]
fn a_donation_without_section_46_claims_no_approval() {
    let (dir, book) = institution();
    let number = donate(&book, PLAIN_DONATION, None, None);
    let outputs = outputs(&dir, &book, number, Mark::Original);
    assert_all(&outputs, &["תרומה", "דנה לוי"]);
    for output in &outputs {
        assert!(!output.contains("סעיף 46") && !output.contains("דווח"));
    }
}
