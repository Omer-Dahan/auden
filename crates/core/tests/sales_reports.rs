use std::process::Command;

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::item::Item;
use auden_core::report::Period;
use auden_core::sales::{
    CustomerSales, ItemSales, MonthSales, SalesTotals, by_customer, by_item, by_month,
};
use auden_store::{BookDb, BookSettings, BusinessDb, CreditScope};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "123456782";

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn period(from: NaiveDate, to: NaiveDate) -> Period {
    Period::new(from, to).unwrap()
}

fn line(item: Option<u32>, quantity: i64, unit_price: i64) -> DocumentLine {
    DocumentLine {
        project: None,
        item,
        description: "שורה".to_owned(),
        quantity,
        unit_price,
        sort_code: None,
    }
}

fn content(
    kind: DocumentKind,
    date: NaiveDate,
    customer: i64,
    lines: Vec<DocumentLine>,
) -> DocumentContent {
    DocumentContent {
        kind,
        date,
        due: None,
        customer,
        notes: String::new(),
        lines,
    }
}

/// Customers 1 and 2 and item 10. March: 1,000 and 200 to customer 1. April: 500 to
/// customer 2. A quote, an order, a delivery note and a draft that are not sales.
fn book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let kind = BusinessType::Licensed;
    let number = BusinessNumber::parse(BUSINESS, kind).unwrap();
    db.add_business(&Business {
        name: "עסק".to_owned(),
        number: number.clone(),
        kind,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: kind.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for name in ["אלף", "בית"] {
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
        .unwrap();
    }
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
    book.add_item(&Item {
        number: 10,
        name: "מוצר".to_owned(),
        part_number: String::new(),
        unit: String::new(),
        cost: 0,
        price: 10_000,
        vat_code: None,
        group: None,
        active: true,
    })
    .unwrap();

    use DocumentKind::{DeliveryNote, InvoiceReceipt, Order, Quote, TaxInvoice};
    for document in [
        content(
            TaxInvoice,
            date(3, 1),
            1,
            vec![line(Some(10), 8_000, 10_000), line(None, 1_000, 20_000)],
        ),
        content(
            InvoiceReceipt,
            date(3, 31),
            1,
            vec![line(Some(10), 2_000, 10_000)],
        ),
        content(
            TaxInvoice,
            date(4, 2),
            2,
            vec![line(Some(10), 5_000, 10_000)],
        ),
        content(Quote, date(3, 5), 2, vec![line(Some(10), 90_000, 10_000)]),
        content(Order, date(3, 6), 2, vec![line(Some(10), 70_000, 10_000)]),
        content(
            DeliveryNote,
            date(3, 7),
            2,
            vec![line(Some(10), 60_000, 10_000)],
        ),
    ] {
        book.add_issued(&document).unwrap();
    }
    book.add_draft(&content(
        TaxInvoice,
        date(3, 8),
        2,
        vec![line(Some(10), 50_000, 10_000)],
    ))
    .unwrap();
    (dir, book)
}

/// Credits the free text line of the first invoice (200) and then 118 of it by amount.
fn credit(book: &BookDb) {
    let original = book.find_document(DocumentKind::TaxInvoice, 1).unwrap();
    book.add_credit_note(&original, date(3, 20), CreditScope::Lines(&[2]))
        .unwrap();
    book.add_credit_note(&original, date(3, 21), CreditScope::Amount(11_800))
        .unwrap();
}

fn month(month: u32, documents: u32, net: i64) -> MonthSales {
    let vat = net * 18 / 100;
    MonthSales {
        year: 2026,
        month,
        totals: SalesTotals {
            documents,
            net,
            vat,
            total: net + vat,
        },
    }
}

#[test]
fn credit_notes_reduce_their_month_and_customer() {
    let (_dir, book) = book();
    let both = period(date(3, 1), date(4, 30));

    let before = book.sales(both).unwrap();
    assert_eq!(
        by_month(&before).unwrap(),
        [month(3, 2, 120_000), month(4, 1, 50_000)]
    );

    credit(&book);
    let after = book.sales(both).unwrap();
    assert_eq!(
        by_month(&after).unwrap(),
        [month(3, 2, 90_000), month(4, 1, 50_000)]
    );
    let customer = |customer, total, share| CustomerSales {
        customer,
        total,
        share: Some(share),
    };
    assert_eq!(
        by_customer(&after).unwrap(),
        [customer(1, 106_200, 6429), customer(2, 59_000, 3571)]
    );
}

#[test]
fn item_report_leaves_out_quotes_and_shows_unallocated_credit() {
    let (_dir, book) = book();
    credit(&book);
    let report = by_item(&book.sales(period(date(3, 1), date(3, 31))).unwrap()).unwrap();
    assert_eq!(
        report.rows,
        [
            ItemSales {
                item: Some(10),
                quantity: 10_000,
                amount: 100_000,
            },
            ItemSales {
                item: None,
                quantity: 0,
                amount: 0,
            },
        ]
    );
    assert_eq!(report.unallocated, -10_000);
    assert_eq!(report.total, 90_000);
}

#[test]
fn the_range_includes_both_ends_and_a_credit_counts_by_its_own_date() {
    let (_dir, book) = book();
    credit(&book);
    let sales = book.sales(period(date(3, 21), date(3, 31))).unwrap();
    assert_eq!(by_month(&sales).unwrap(), [month(3, 1, 10_000)]);
    let only_credit = book.sales(period(date(3, 21), date(3, 21))).unwrap();
    assert_eq!(by_month(&only_credit).unwrap(), [month(3, 0, -10_000)]);
    assert_eq!(by_customer(&only_credit).unwrap()[0].share, None);
}

#[test]
fn command_line_prints_each_report_with_its_period() {
    let (dir, book) = book();
    credit(&book);
    for (by, expected) in [
        ("month", "2026-03 | 2 | 900.00 ₪ | 162.00 ₪ | 1062.00 ₪"),
        ("customer", "אלף | 1062.00 ₪ | 64.29%"),
        ("item", "10 | מוצר | 15 | 1500.00 ₪"),
    ] {
        let output = Command::new(env!("CARGO"))
            .args(["run", "-q", "-p", "auden-cli", "--manifest-path"])
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
            .args(["--", "--db"])
            .arg(dir.path().join("auden.db"))
            .args(["--book", BUSINESS, "report", "sales", "--by", by])
            .args(["--from", "2026-03-01", "--to", "2026-04-30"])
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(
            printed.contains("לתקופה 2026-03-01 עד 2026-04-30") && printed.contains(expected),
            "{printed}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
