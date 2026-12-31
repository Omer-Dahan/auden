use std::path::PathBuf;

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::money::format_ils;
use auden_core::print::Mark;
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    Allocation, BookDb, BookSettings, BusinessDb, CreditScope, PrintSource, StoreError,
};
use chrono::NaiveDate;
use tempfile::TempDir;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn book() -> (TempDir, BookDb, i64) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let kind = BusinessType::Licensed;
    let number = BusinessNumber::parse("123456782", kind).unwrap();
    db.add_business(&Business {
        name: "נגריית האלון".to_owned(),
        number: number.clone(),
        kind,
        address: "רחוב המלאכה 7, חיפה".to_owned(),
        phone: "04-8512345".to_owned(),
        email: "office@alon.example".to_owned(),
        start_year: None,
        active: true,
        vat_status: kind.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    let customer = book
        .add_customer(&Customer {
            name: "מאפיית <השכונה> בע\"מ".to_owned(),
            kind: CardKind::Customer,
            tax_id: None,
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
        .unwrap();
    (dir, book, customer)
}

fn line(description: &str, quantity: i64, unit_price: i64) -> DocumentLine {
    DocumentLine {
        item: None,
        description: description.to_owned(),
        quantity,
        unit_price,
        sort_code: None,
        project: None,
    }
}

fn invoice(customer: i64, lines: Vec<DocumentLine>) -> DocumentContent {
    DocumentContent {
        // A kind that needs no posting accounts.
        kind: DocumentKind::Proforma,
        date: date(5),
        due: None,
        customer,
        notes: "אספקה תוך 14 יום (כולל התקנה).".to_owned(),
        lines,
    }
}

fn output() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/print")
}

#[test]
fn a_sample_invoice_prints_its_fields_to_html_and_pdf() {
    let (_dir, book, customer) = book();
    let content = invoice(
        customer,
        vec![
            line("מדף עץ אלון 120x30 ס\"מ", 3_000, 25_000),
            line("שעות התקנה", 2_500, 18_000),
        ],
    );
    let document = book.add_issued(&content).unwrap();
    let source = PrintSource::Document(document.id);
    let html = book.print_page(source, Mark::Original).unwrap().to_html();

    let vat = format_ils(document.totals.vat);
    let total = format_ils(document.totals.total);
    for expected in [
        "dir=\"rtl\"",
        "נגריית האלון",
        "עוסק מורשה: 123456782",
        "רחוב המלאכה 7, חיפה",
        "04-8512345",
        "מקור",
        "חשבון עסקה מספר 1",
        "05/03/2026",
        "מאפיית &lt;השכונה&gt; בע&quot;מ",
        &format!("מספר לקוח: {customer}"),
        "מדף עץ אלון",
        "2.5",
        "₪250.00",
        "₪750.00",
        "₪1,200.00",
        &vat,
        &total,
        "חתימה",
    ] {
        assert!(html.contains(expected), "missing {expected}");
    }
    assert!(!html.contains("<השכונה>"));

    let files = book
        .export_print(source, Mark::Original, &output())
        .unwrap();
    assert_eq!(std::fs::read_to_string(&files.html).unwrap(), html);
    assert!(std::fs::read(&files.pdf).unwrap().starts_with(b"%PDF-"));
    println!("{}\n{}", files.html.display(), files.pdf.display());

    let copy = book.print_page(source, Mark::Copy).unwrap().to_html();
    assert!(copy.contains("העתק") && !copy.contains("מקור"));
}

#[test]
fn a_long_receipt_and_invoice_export_and_a_draft_does_not() {
    let (dir, book, customer) = book();
    let cheque = Cheque {
        bank: 12,
        branch: 600,
        number: 5001,
        due: date(30),
    };
    let receipt = book
        .add_receipt(
            &ReceiptContent {
                date: date(9),
                customer,
                notes: String::new(),
                payments: vec![Payment {
                    method: PaymentMethod::Cheque(cheque),
                    amount: 123_450,
                }],
            },
            &[],
        )
        .unwrap();
    let source = PrintSource::Receipt(receipt.number);
    let html = book.print_page(source, Mark::Original).unwrap().to_html();
    for expected in ["קבלה מספר 1", "צ'ק 5001", "30/03/2026", "₪1,234.50"] {
        assert!(html.contains(expected), "missing {expected}");
    }
    book.export_print(source, Mark::Original, &output())
        .unwrap();

    let many = (0..80)
        .map(|_| line(&"תיאור ארוך מאוד ".repeat(8), 1_000, 100))
        .collect();
    let long = book.add_issued(&invoice(customer, many)).unwrap();
    book.export_print(PrintSource::Document(long.id), Mark::Copy, dir.path())
        .unwrap();

    let draft = book
        .add_draft(&invoice(customer, vec![line("טיוטה", 1_000, 100)]))
        .unwrap();
    let refused = book.print_page(PrintSource::Document(draft), Mark::Original);
    assert!(matches!(refused, Err(StoreError::PrintDraft)));
}

#[test]
fn a_tax_invoice_and_its_credit_note_print() {
    let (_dir, book, customer) = book();
    for (code, account_type) in [
        (100, AccountType::Asset),
        (200, AccountType::Liability),
        (300, AccountType::Income),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: account_type.normal_side(),
            kind: account_type,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    book.save_settings(&BookSettings {
        receivable_account: Some(100),
        vat_account: Some(200),
        income_account: Some(300),
        ..book.settings().unwrap()
    })
    .unwrap();
    let mut content = invoice(customer, vec![line("ייעוץ", 1_000, 100_000)]);
    content.kind = DocumentKind::TaxInvoice;
    let document = book.add_issued(&content).unwrap();
    book.export_print(
        PrintSource::Document(document.id),
        Mark::Original,
        &output(),
    )
    .unwrap();
    let note = book
        .add_credit_note(&document, date(10), CreditScope::Amount(11_800))
        .unwrap();
    assert_eq!(book.credit_numbers(document.id).unwrap(), [note.number]);
    let source = PrintSource::CreditNote(note.number);
    let html = book.print_page(source, Mark::Original).unwrap().to_html();
    for expected in [
        "חשבונית זיכוי מספר 1",
        "זיכוי עבור חשבונית מס מספר 1",
        "₪100.00",
        "₪18.00",
        "₪118.00",
    ] {
        assert!(html.contains(expected), "missing {expected}");
    }
    book.export_print(source, Mark::Original, &output())
        .unwrap();
}

#[test]
fn a_receipt_names_what_it_settles_and_the_balance_left() {
    let (_dir, book, customer) = book();
    let document = book
        .add_issued(&invoice(customer, vec![line("ייעוץ", 1_000, 100_000)]))
        .unwrap();
    let receipt = |amounts: &[i64], closing: i64| {
        let content = ReceiptContent {
            date: date(9),
            customer,
            notes: String::new(),
            payments: amounts
                .iter()
                .map(|&amount| Payment {
                    method: PaymentMethod::Cash,
                    amount,
                })
                .collect(),
        };
        let allocations: Vec<Allocation> = (closing > 0)
            .then_some(Allocation {
                kind: document.content.kind,
                number: document.number.unwrap(),
                amount: closing,
            })
            .into_iter()
            .collect();
        let number = book.add_receipt(&content, &allocations).unwrap().number;
        PrintSource::Receipt(number)
    };
    let html = |source| book.print_page(source, Mark::Copy).unwrap().to_html();

    let first = receipt(&[30_000, 20_000], 40_000);
    let left = format_ils(document.totals.total - 40_000);
    let settled = format!("חשבון עסקה מספר 1: שולם ₪400.00, יתרה לתשלום {left}");
    for expected in [
        settled.as_str(),
        "נותר על החשבון: ₪100.00",
        "סה&quot;כ התקבל (2 תשלומים)",
    ] {
        assert!(html(first).contains(expected), "missing {expected}");
    }

    // A later payment does not rewrite the balance of an earlier receipt.
    receipt(&[10_000], 10_000);
    assert!(html(first).contains(&settled));

    assert!(html(receipt(&[5_000], 0)).contains("מהות התקבול: תשלום על החשבון"));
}
