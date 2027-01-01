//! Every change leaves its audit row in the same transaction, and the input guards.

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentError, DocumentKind, DocumentLine};
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine};
use auden_core::money::MAX_AMOUNT;
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent, ReceiptError};
use auden_core::sales::{Sale, totals};
use auden_store::{
    AdminError, Allocation, BookDb, BookSettings, BusinessDb, CloseSource, CreditScope,
    OptionScreen, PaymentAccounts, StoreError, WithholdingAccounts,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn card(book: &BookDb, name: &str) -> i64 {
    book.add_customer(&Customer {
        name: name.to_owned(),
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
    .unwrap()
}

/// An exempt dealer, so a document total equals its line price.
fn new_book() -> (TempDir, BookDb, i64) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = BUSINESS.parse().unwrap();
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
    let customer = card(&book, "דנה");
    for (code, account_type) in [
        (100, AccountType::Asset),
        (110, AccountType::Asset),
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
        income_account: Some(300),
        ..book.settings().unwrap()
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(110),
        ..PaymentAccounts::default()
    })
    .unwrap();
    (dir, book, customer)
}

fn issue(book: &BookDb, customer: i64, kind: DocumentKind, price: i64) -> u32 {
    book.add_issued(&DocumentContent {
        kind,
        date: date(1),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            project: None,
            item: None,
            description: "ייעוץ".to_owned(),
            quantity: 1_000,
            unit_price: price,
            sort_code: None,
        }],
    })
    .unwrap()
    .number
    .unwrap()
}

fn receipt(book: &BookDb, customer: i64, amount: i64) -> u32 {
    let content = ReceiptContent {
        date: date(5),
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount,
        }],
    };
    book.add_receipt(&content, &[]).unwrap().number
}

fn invoice(number: u32, amount: i64) -> Allocation {
    Allocation {
        kind: DocumentKind::TaxInvoice,
        number,
        amount,
    }
}

/// The action and subject of the rows written after the first `seen`.
fn rows_after(book: &BookDb, seen: usize) -> Vec<(String, String)> {
    let log = book.security_audit_log().unwrap();
    assert!(log.iter().all(|row| !row.actor.is_empty()));
    log.into_iter()
        .skip(seen)
        .map(|row| (row.action, row.subject))
        .collect()
}

fn actions_after(book: &BookDb, seen: usize) -> Vec<String> {
    rows_after(book, seen)
        .into_iter()
        .map(|(action, _)| action)
        .collect()
}

fn seen(book: &BookDb) -> usize {
    book.security_audit_log().unwrap().len()
}

fn entry(number: u32, amount: i64) -> JournalEntry {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    JournalEntry {
        date: date(2),
        reference: "ידני".to_owned(),
        number,
        description: "=SUM(A1)".to_owned(),
        status: EntryStatus::Open,
        lines: vec![line(110, Side::Debit), line(300, Side::Credit)],
    }
}

#[test]
fn each_operation_leaves_its_audit_row() {
    let (_dir, book, customer) = new_book();
    let kind = DocumentKind::TaxInvoice;

    let start = seen(&book);
    book.post_entry(&entry(1, 100)).unwrap();
    book.post_entry(&entry(1, 100)).unwrap();
    assert_eq!(actions_after(&book, start), ["journal-post"]);

    let start = seen(&book);
    let number = issue(&book, customer, kind, 50_000);
    assert_eq!(actions_after(&book, start), ["document-issue"]);

    let start = seen(&book);
    let original = book.find_document(kind, number).unwrap();
    book.add_credit_note(&original, date(6), CreditScope::Amount(1_000))
        .unwrap();
    assert_eq!(actions_after(&book, start), ["credit-note"]);

    let start = seen(&book);
    let paid = receipt(&book, customer, 20_000);
    book.close_documents(paid, &[invoice(number, 20_000)])
        .unwrap();
    assert_eq!(
        actions_after(&book, start),
        ["receipt-add", "receipt-close"]
    );

    let start = seen(&book);
    book.save_options(OptionScreen::Print, &[("printer", "office")])
        .unwrap();
    book.reset_options(OptionScreen::Print).unwrap();
    let rows = rows_after(&book, start);
    assert_eq!(rows.len(), 2);
    assert!(rows[0].1.contains("printer: \"\" -> \"office\""));

    book.add_account(&Account {
        code: 500,
        name: "הון".to_owned(),
        side: AccountType::Equity.normal_side(),
        kind: AccountType::Equity,
        sort_code: None,
        vat_code: None,
        report_section: String::new(),
    })
    .unwrap();
    let start = seen(&book);
    book.close_year(2026, 500).unwrap();
    book.close_year(2026, 500).unwrap();
    assert_eq!(actions_after(&book, start), ["year-close"]);
}

#[test]
fn a_failed_audit_row_takes_the_change_back() {
    let (_dir, book, customer) = new_book();
    book.connection()
        .execute_batch(
            "CREATE TEMP TRIGGER no_audit BEFORE INSERT ON security_audit \
             BEGIN SELECT RAISE(ABORT, 'no audit'); END;",
        )
        .unwrap();

    assert!(book.post_entry(&entry(1, 100)).is_err());
    assert!(
        book.save_options(OptionScreen::Print, &[("printer", "office")])
            .is_err()
    );
    let content = ReceiptContent {
        date: date(5),
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount: 100,
        }],
    };
    assert!(book.add_receipt(&content, &[]).is_err());

    assert!(book.list_entries(date(1), date(31)).unwrap().is_empty());
    assert_eq!(book.option(OptionScreen::Print, "printer").unwrap(), None);
    assert!(book.receipt(1).is_err());
}

#[test]
fn an_import_is_audited() {
    let (dir, book, _) = new_book();
    let file = dir.path().join("items.csv");
    std::fs::write(&file, "number,name\n7,'-10 degrees\n").unwrap();

    let start = seen(&book);
    book.import_items_file(&file).unwrap();
    book.import_items_file(&file).unwrap();

    assert_eq!(actions_after(&book, start), ["import"]);
    assert_eq!(book.find_item(7).unwrap().name, "-10 degrees");
}

#[test]
fn settings_are_saved_together_with_their_old_and_new_values() {
    let (_dir, book, _) = new_book();
    let mut setup = book.setup().unwrap();
    setup.settings.vat_rate = 1_700;
    setup.withholding = WithholdingAccounts {
        receivable: Some(9_999),
        payable: None,
    };
    let start = seen(&book);
    let stored = book.setup().unwrap();

    assert!(matches!(
        book.save_setup(&setup),
        Err(StoreError::AccountNotFound(9_999))
    ));
    assert_eq!(book.setup().unwrap(), stored);
    assert_eq!(seen(&book), start);

    setup.withholding.receivable = Some(110);
    book.save_setup(&setup).unwrap();

    let rows = rows_after(&book, start);
    assert_eq!(rows.len(), 1);
    let old = stored.settings.vat_rate;
    assert!(
        rows[0]
            .1
            .contains(&format!("vat_rate: \"{old}\" -> \"1700\""))
    );
    assert!(
        rows[0]
            .1
            .contains("withholding_receivable: \"-\" -> \"110\"")
    );
}

#[test]
fn closing_and_reopening_need_a_reason() {
    let (_dir, book, customer) = new_book();
    let kind = DocumentKind::TaxInvoice;
    let number = issue(&book, customer, kind, 500);
    let source = CloseSource::Receipt(receipt(&book, customer, 500));

    let closed = book.close_manual(invoice(number, 500), source, "omer", " ");
    assert!(matches!(
        closed,
        Err(StoreError::Admin(AdminError::EmptyReason))
    ));
    book.close_manual(invoice(number, 500), source, "omer", "טעות")
        .unwrap();
    let reopened = book.reopen_document(kind, number, source, "omer", "");
    assert!(matches!(
        reopened,
        Err(StoreError::Admin(AdminError::EmptyReason))
    ));
}

#[test]
fn exported_formula_cells_are_guarded_and_come_back_unchanged() {
    let (dir, book, _) = new_book();
    card(&book, "=HYPERLINK(1)");
    let items = dir.path().join("in.csv");
    std::fs::write(&items, "number,name\n1,@SUM(1)\n").unwrap();
    book.import_items_file(&items).unwrap();
    book.post_entry(&entry(1, 100)).unwrap();

    let out = dir.path().join("out");
    book.export_foreign(&out).unwrap();

    let text = |name: &str| std::fs::read_to_string(out.join(name)).unwrap();
    assert!(text("cards.csv").contains("'=HYPERLINK(1)"));
    assert!(text("items.csv").contains("'@SUM(1)"));
    assert!(text("journal.csv").contains("'=SUM(A1)"));

    let (_other_dir, other, _) = new_book();
    other.import_foreign(&out).unwrap();
    assert_eq!(other.find_item(1).unwrap().name, "@SUM(1)");
    let cards = other.list_customers().unwrap();
    assert!(cards.iter().any(|c| c.customer.name == "=HYPERLINK(1)"));
    let entries = other.list_entries(date(1), date(31)).unwrap();
    assert_eq!(entries[0].description, "=SUM(A1)");
}

#[test]
fn amounts_above_the_ceiling_are_refused() {
    let (_dir, book, customer) = new_book();
    assert!(matches!(
        book.post_entry(&entry(1, MAX_AMOUNT + 1)),
        Err(StoreError::Journal(JournalError::TooLarge))
    ));
    book.post_entry(&entry(1, MAX_AMOUNT)).unwrap();

    let mut content = DocumentContent {
        kind: DocumentKind::TaxInvoice,
        date: date(1),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            project: None,
            item: None,
            description: "ייעוץ".to_owned(),
            quantity: 2_000,
            unit_price: MAX_AMOUNT,
            sort_code: None,
        }],
    };
    assert!(matches!(
        book.add_issued(&content),
        Err(StoreError::Document(DocumentError::TooLarge))
    ));
    content.lines[0].quantity = 1_000;
    book.add_issued(&content).unwrap();

    let paid = ReceiptContent {
        date: date(5),
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount: MAX_AMOUNT + 1,
        }],
    };
    assert_eq!(paid.total(), Err(ReceiptError::TooLarge));
}

#[test]
fn sales_totals_report_an_overflow() {
    let sale = Sale {
        date: date(1),
        customer: 1,
        credit: false,
        net: i64::MAX,
        vat: 0,
        lines: Vec::new(),
    };
    assert_eq!(totals(&[sale.clone(), sale]), Err(DocumentError::Overflow));
}
