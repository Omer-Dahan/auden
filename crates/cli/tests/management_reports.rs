//! The management reports, run through the built binary on a small book.

use std::process::Command;

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::expense::{ExpenseContent, ExpenseLine, ExpenseTarget};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine, parse_date};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_core::vat::{SortCode, VatClass};
use auden_store::{
    BookDb, BookSettings, BusinessDb, ExpenseAccounts, PaymentAccounts, SelfInvoice,
};

const NUMBER: &str = "514000009";

fn card(name: &str, kind: CardKind, tax_id: Option<&str>) -> Customer {
    Customer {
        name: name.to_owned(),
        kind,
        tax_id: tax_id.map(|id| id.parse().unwrap()),
        address: String::new(),
        city: String::new(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 30,
        withholding: WithholdingRate::from_hundredths(500).unwrap(),
        active: true,
        vat_dealer: None,
    }
}

fn entry(book: &BookDb, date: &str, reference: &str, status: EntryStatus, lines: [(u32, i64); 2]) {
    let [debit, credit] = lines;
    let line = |(account, amount), side| JournalLine {
        account,
        side,
        amount,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    book.post_entry(&JournalEntry {
        date: parse_date(date).unwrap(),
        reference: reference.to_owned(),
        number: 1,
        description: String::new(),
        status,
        lines: vec![line(debit, Side::Debit), line(credit, Side::Credit)],
    })
    .unwrap();
}

fn small_book(book: &BookDb) {
    book.add_sort_code(&SortCode {
        code: 7,
        name: "הוצאות".to_owned(),
        class: VatClass::Input,
        vat_rate: 1800,
    })
    .unwrap();
    for (code, kind, sort_code) in [
        (100, AccountType::Asset, None),
        (110, AccountType::Asset, None),
        (210, AccountType::Asset, None),
        (900, AccountType::Asset, None),
        (200, AccountType::Liability, None),
        (300, AccountType::Liability, None),
        (400, AccountType::Income, None),
        (600, AccountType::Expense, Some(7)),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: kind.normal_side(),
            kind,
            sort_code,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    book.save_settings(&BookSettings {
        vat_rate: 1800,
        receivable_account: Some(110),
        vat_account: Some(200),
        income_account: Some(400),
    })
    .unwrap();
    book.save_expense_accounts(&ExpenseAccounts {
        payable: Some(300),
        input_vat: Some(210),
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(100),
        cheque: Some(100),
        bank: Some(100),
        card: Some(100),
    })
    .unwrap();

    let customer = book
        // No rate, so the receipt below settles exactly its cheque.
        .add_customer(&Customer {
            withholding: WithholdingRate::default(),
            ..card("דנה", CardKind::Customer, None)
        })
        .unwrap();
    let supplier = book
        .add_customer(&card("ספק", CardKind::Supplier, Some(NUMBER)))
        .unwrap();

    let invoice = DocumentContent {
        kind: DocumentKind::PadInvoice,
        date: parse_date("2026-01-10").unwrap(),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            item: None,
            description: "שירות".to_owned(),
            quantity: 1000,
            unit_price: 100_000,
            sort_code: None,
            project: None,
        }],
    };
    for number in [1, 2, 5] {
        book.add_pad_invoice(&invoice, number).unwrap();
    }
    book.add_receipt(
        &ReceiptContent {
            date: parse_date("2026-01-12").unwrap(),
            customer,
            notes: String::new(),
            payments: vec![Payment {
                method: PaymentMethod::Cheque(Cheque {
                    bank: 12,
                    branch: 1,
                    number: 77,
                    due: parse_date("2026-05-01").unwrap(),
                }),
                amount: 50_000,
            }],
        },
        &[],
    )
    .unwrap();

    book.add_expense_invoice(&ExpenseContent {
        supplier,
        supplier_number: "A1".to_owned(),
        date: parse_date("2026-01-15").unwrap(),
        due: None,
        scan_path: None,
        lines: vec![ExpenseLine {
            description: "ציוד".to_owned(),
            target: ExpenseTarget::Account(600),
            amount: 20_000,
            vat_rate: 1800,
            vat: 3_600,
        }],
    })
    .unwrap();
    book.add_self_invoice(&SelfInvoice {
        supplier,
        date: parse_date("2026-01-20").unwrap(),
        amount: 10_000,
        account: 600,
    })
    .unwrap();

    use EntryStatus::{Draft, Open};
    entry(
        book,
        "2026-02-05",
        "FEB",
        Open,
        [(100, 50_000), (400, 50_000)],
    );
    entry(
        book,
        "2026-01-01",
        "LOAN",
        Open,
        [(900, 3_650_000), (100, 3_650_000)],
    );
    entry(
        book,
        "2026-01-11",
        "BACK",
        Open,
        [(100, 7_300_000), (900, 7_300_000)],
    );
    entry(
        book,
        "2026-01-25",
        "DRAFT",
        Draft,
        [(600, 1_234), (100, 1_234)],
    );
}

#[test]
fn every_management_report_prints_the_figures_of_a_small_book() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auden.db");
    let db = BusinessDb::open(&path).unwrap();
    let number: BusinessNumber = NUMBER.parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    small_book(&db.open_book(&number).unwrap());

    let report = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_auden"))
            .arg("--db")
            .arg(&path)
            .args(["--book", NUMBER, "report"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?} {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let has = |text: &str, line: &str| {
        assert!(text.lines().any(|found| found == line), "{line}\n{text}");
    };
    let january = ["--from", "2026-01-01", "--to", "2026-01-31"];

    let text = report(&["advances", "--year", "2026", "--month", "2", "--rate", "5"]);
    has(&text, "2026-01 | 3000.00 ₪ | 150.00 ₪");
    has(&text, "2026-02 | 500.00 ₪ | 25.00 ₪");
    has(&text, "סה\"כ | 3500.00 ₪ | 175.00 ₪");

    let text = report(&[&["purchases"][..], &january].concat());
    has(&text, "סה\"כ | | | 300.00 ₪ | 54.00 ₪ | 354.00 ₪");

    let text = report(&["collections", "--to", "2026-01-31"]);
    has(&text, "דנה | 3540.00 ₪ | -500.00 ₪ | 500.00 ₪ | 3540.00 ₪");

    let response = dir.path().join("response.csv");
    std::fs::write(
        &response,
        "514000009,5,2026-12-31\n514000009,10,2026-12-31\n514000009,5,2025-12-31\n\
         123456782,0,2026-12-31\nbad line\n",
    )
    .unwrap();
    let text = report(&[
        "system-1000",
        "--file",
        response.to_str().unwrap(),
        "--as-of",
        "2026-01-31",
    ]);
    for line in [
        "514000009 | ספק | 5.00% | 10.00% | 2026-12-31 | לעדכון",
        "תקינים: 1",
        "לעדכון: 1",
        "לא בתוקף: 1",
        "לא נמצאו: 1",
        "שורות שגויות: 1",
        "שורה 5",
    ] {
        has(&text, line);
    }

    let text = report(&["sort-code-index"]);
    has(&text, "7 | הוצאות | תשומות | 18.00% | 1");
    has(&text, "סה\"כ קודי מיון: 1");

    let text = report(&["account-index", "--to", "2026-01-31"]);
    has(&text, "600 | חשבון 600 | הוצאה | 7 | 300.00 ₪ חובה");
    has(&text, "900 | חשבון 900 | נכס |  | 36500.00 ₪ זכות");
    has(&text, "סה\"כ חשבונות: 8");

    let text = report(&["continuity", "--year", "2026"]);
    has(
        &text,
        &format!("{} | 1 | 5 | 3 | 3-4", DocumentKind::PadInvoice.label()),
    );
    has(&text, "קבלה | 1 | 1 | 1 | אין");

    let text = report(
        &[
            &[
                "interest",
                "--account",
                "900",
                "--rate",
                "10",
                "--credit-rate",
                "5",
            ][..],
            &january,
        ]
        .concat(),
    );
    has(&text, "2026-01-01 | 10 | 36500.00 ₪ חובה");
    has(&text, "2026-01-11 | 21 | 36500.00 ₪ זכות");
    has(&text, "ריבית חובה: 100.00 ₪");
    has(&text, "ריבית זכות: 105.00 ₪");

    let text = report(&[&["drafts"][..], &january].concat());
    has(&text, "2026-01-25 | DRAFT | 1 |  | 600 | 12.34 ₪ | ");
    has(&text, "סה\"כ פקודות: 1 | חובה 12.34 ₪ | זכות 12.34 ₪");
}
