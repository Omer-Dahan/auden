use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine, parse_date};
use auden_store::{BookDb, BusinessDb, StoreError};
use tempfile::TempDir;

fn book(dir: &TempDir) -> BookDb {
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה".to_owned(),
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
    let book = db.open_book(&number).unwrap();
    for (code, kind) in [(100, AccountType::Asset), (400, AccountType::Income)] {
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
    book
}

fn entry(reference: &str) -> JournalEntry {
    let line = |account, side| JournalLine {
        account,
        side,
        amount: 100,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    JournalEntry {
        date: parse_date("2026-03-01").unwrap(),
        reference: reference.to_owned(),
        number: 1,
        description: "מכירה".to_owned(),
        status: EntryStatus::Open,
        lines: vec![line(100, Side::Debit), line(400, Side::Credit)],
    }
}

const RESERVED: [&str; 5] = [
    "חשבונית מס",
    " חשבונית מס/קבלה ",
    "קבלה",
    "ביטול חשבונית מס",
    "ביטול קבלה",
];

#[test]
fn manual_post_refuses_generated_references() {
    let dir = TempDir::new().unwrap();
    let book = book(&dir);
    for reference in RESERVED {
        let err = book.post_entry(&entry(reference)).unwrap_err();
        assert!(matches!(err, StoreError::ReservedReference(_)), "{err}");
        assert!(err.to_string().contains("doc add"));
    }
    let day = parse_date("2026-03-01").unwrap();
    assert!(book.list_entries(day, day).unwrap().is_empty());
    for reference in ["חשבונית", "invoice", "ביטול עסקה"] {
        book.post_entry(&entry(reference)).unwrap();
    }
}

#[test]
fn journal_import_refuses_generated_references() {
    let dir = TempDir::new().unwrap();
    let book = book(&dir);
    for (index, reference) in RESERVED.into_iter().enumerate() {
        let source = dir.path().join(format!("in{index}"));
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source.join("journal.csv"),
            format!(
                "reference,number,date,description,status,account,side,amount,project\n\
                 {reference},1,2026-03-01,מכירה,open,100,debit,1.00,\n\
                 {reference},1,2026-03-01,מכירה,open,400,credit,1.00,\n"
            ),
        )
        .unwrap();
        let err = book.import_foreign(&source).unwrap_err();
        assert!(err.to_string().contains("doc add"), "{err}");
    }
    let day = parse_date("2026-03-01").unwrap();
    assert!(book.list_entries(day, day).unwrap().is_empty());
}
