use std::path::PathBuf;

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::report::Period;
use auden_store::{BookDb, BusinessDb, pdf_report_lines};
use chrono::{Days, NaiveDate};
use tempfile::TempDir;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn book() -> (TempDir, BookDb) {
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
    for (code, name, account_type) in [
        (1020, "בנק", AccountType::Asset),
        (4000, "הכנסות ממכירות", AccountType::Income),
    ] {
        book.add_account(&Account {
            code,
            name: name.to_owned(),
            side: account_type.normal_side(),
            kind: account_type,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    (dir, book)
}

/// Deposits of 100 shekels each, on consecutive days.
fn deposits(book: &BookDb, count: u32) {
    for index in 0..count {
        let line = |account, side| JournalLine {
            project: None,
            account,
            side,
            amount: 10_000,
            value_date: None,
            second_reference: None,
            sort_code: None,
        };
        book.post_entry(&JournalEntry {
            number: index + 1,
            date: date(1, 1) + Days::new(u64::from(index)),
            reference: format!("הפ-{}", index + 1),
            description: format!("תקבול מלקוח על הזמנה {}", index + 1),
            status: EntryStatus::Open,
            lines: vec![line(1020, Side::Debit), line(4000, Side::Credit)],
        })
        .unwrap();
    }
}

#[test]
fn a_three_page_ledger_repeats_its_header_and_carries_the_balance() {
    let (_dir, book) = book();
    deposits(&book, 36);
    let period = Period::new(date(1, 1), date(12, 31)).unwrap();
    let sheet = book.ledger_sheet(1020, period).unwrap();
    let pages = sheet.pages();
    assert_eq!(pages.len(), 3);
    assert_eq!(pages.iter().map(|p| p.rows.len()).sum::<usize>(), 36);
    let carried = |rows: usize| format!("{},{:03}.00 חובה", rows / 10, rows % 10 * 100);
    let first = pages[0].rows.len();
    let second = first + pages[1].rows.len();
    assert_eq!(pages[1].balance, carried(first));
    assert_eq!(pages[2].balance, carried(second));

    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/print");
    let files = book.export_ledger_print(1020, period, &folder).unwrap();
    let html = std::fs::read_to_string(&files.html).unwrap();
    assert_eq!(html, sheet.to_html());
    assert!(std::fs::read(&files.pdf).unwrap().starts_with(b"%PDF-"));
    assert_eq!(html.matches("<section class=\"sheet\">").count(), 3);
    assert_eq!(html.matches("נגריית האלון</p>").count(), 3);
    assert_eq!(html.matches(">חשבון נגדי</th>").count(), 3);
    assert_eq!(html.matches("<td>יתרה מועברת</td>").count(), 2);
    for number in 1..=3 {
        assert!(html.contains(&format!("<p>עמוד {number} מתוך 3</p>")));
    }
    for expected in ["סה\"כ חובה", "יתרת סגירה (חובה)", "₪3,600.00"] {
        assert!(
            html.contains(&expected.replace('"', "&quot;")),
            "{expected}"
        );
    }

    let drawn = pdf_report_lines(&sheet).unwrap();
    assert_eq!(drawn.len(), 3);
    for (index, lines) in drawn.iter().enumerate() {
        let text = lines.join("|");
        // Runs are split by direction, so look for the words alone.
        for expected in ["נגריית", "כרטסת", "נגדי", "עמוד", "מתוך"] {
            assert!(
                text.contains(expected),
                "page {index} is missing {expected}"
            );
        }
        assert_eq!(text.contains("מועברת"), index > 0, "page {index}");
        assert_eq!(text.contains("סגירה"), index == 2, "page {index}");
    }
}

#[test]
fn an_idle_ledger_is_one_page_with_its_opening_balance() {
    let (_dir, book) = book();
    deposits(&book, 2);
    let period = Period::new(date(6, 1), date(6, 30)).unwrap();
    let sheet = book.ledger_sheet(1020, period).unwrap();
    let pages = sheet.pages();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].balance, "200.00 חובה");
    assert!(sheet.to_html().contains("עמוד 1 מתוך 1"));
    assert!(book.ledger_sheet(9999, period).is_err());
}
