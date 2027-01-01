use auden_core::account::{Account, AccountType, Side};
use auden_core::budget::{
    BudgetAmount, BudgetError, BudgetPeriod, Figures, budget_report, comparative_budget,
    monthly_budget, totals_by_type,
};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_store::{BookDb, BusinessDb, StoreError};
use tempfile::TempDir;

const SALES: u32 = 400;
const RENT: u32 = 600;
const CASH: u32 = 100;

fn new_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "סטודיו".to_owned(),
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
    for (code, name, kind) in [
        (CASH, "קופה", AccountType::Asset),
        (SALES, "מכירות", AccountType::Income),
        (RENT, "שכירות", AccountType::Expense),
    ] {
        book.add_account(&Account {
            code,
            name: name.to_owned(),
            side: kind.normal_side(),
            kind,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    (dir, book)
}

fn budget(account: u32, year: i32, month: u32, amount: i64) -> BudgetAmount {
    BudgetAmount {
        account,
        year,
        month,
        amount,
    }
}

fn post(book: &BookDb, date: &str, number: u32, debit: u32, credit: u32, amount: i64) {
    let line = |account, side| JournalLine {
        account,
        side,
        amount,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    book.post_entry(&JournalEntry {
        date: date.parse().unwrap(),
        reference: "T".to_owned(),
        number,
        description: "תנועה".to_owned(),
        status: EntryStatus::Open,
        lines: vec![line(debit, Side::Debit), line(credit, Side::Credit)],
    })
    .unwrap();
}

/// Budgets and movements in 2025 and 2026.
fn filled_book() -> (TempDir, BookDb) {
    let (dir, book) = new_book();
    for entry in [
        budget(SALES, 2025, 1, 500),
        budget(SALES, 2026, 1, 1_000),
        budget(SALES, 2026, 2, 2_000),
        budget(RENT, 2026, 1, 300),
    ] {
        book.set_budget(&entry).unwrap();
    }
    post(&book, "2025-01-10", 1, CASH, SALES, 400);
    post(&book, "2026-01-10", 2, CASH, SALES, 1_200);
    post(&book, "2026-01-20", 3, SALES, CASH, 100);
    post(&book, "2026-01-31", 4, RENT, CASH, 450);
    post(&book, "2026-03-01", 5, CASH, SALES, 9_999);
    (dir, book)
}

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    let from = "2025-01-01".parse().unwrap();
    book.list_entries(from, "2026-12-31".parse().unwrap())
        .unwrap()
}

fn figures(budget: i64, actual: i64) -> Figures {
    Figures { budget, actual }
}

#[test]
fn intake_replaces_the_month_and_checks_its_input() {
    let (_dir, book) = new_book();
    book.set_budget(&budget(RENT, 2026, 4, 100)).unwrap();
    book.set_budget(&budget(RENT, 2026, 4, 250)).unwrap();
    assert_eq!(
        book.list_budgets(2026, 2026).unwrap(),
        [budget(RENT, 2026, 4, 250)]
    );
    assert!(book.list_budgets(2025, 2025).unwrap().is_empty());

    assert!(matches!(
        book.set_budget(&budget(999, 2026, 4, 1)),
        Err(StoreError::AccountNotFound(999))
    ));
    for (bad, expected) in [
        (budget(RENT, 2026, 13, 1), BudgetError::Month(13)),
        (budget(RENT, 0, 1, 1), BudgetError::Year(0)),
        (budget(RENT, 2026, 1, -1), BudgetError::Negative),
    ] {
        let err = book.set_budget(&bad).unwrap_err();
        assert!(matches!(err, StoreError::Budget(found) if found == expected));
    }
}

#[test]
fn budget_report_sets_actual_against_budget() {
    let (_dir, book) = filled_book();
    let period = BudgetPeriod::new(2026, 1, 2).unwrap();
    let rows = budget_report(
        &book.list_accounts().unwrap(),
        &book.list_budgets(2026, 2026).unwrap(),
        &entries(&book),
        period,
    )
    .unwrap();

    let found: Vec<_> = rows.iter().map(|r| (r.code, r.figures)).collect();
    assert_eq!(
        found,
        [(SALES, figures(3_000, 1_100)), (RENT, figures(300, 450))]
    );
    assert_eq!(rows[0].figures.remaining().unwrap(), 1_900);
    assert_eq!(rows[1].figures.used(), Some(15_000));
    assert_eq!(figures(0, 5).used(), None);
    let totals = totals_by_type(rows.iter().map(|r| (r.kind, r.figures))).unwrap();
    assert_eq!(
        totals,
        [
            (AccountType::Income, figures(3_000, 1_100)),
            (AccountType::Expense, figures(300, 450)),
        ]
    );
}

#[test]
fn comparative_budget_shows_the_previous_year_too() {
    let (_dir, book) = filled_book();
    let rows = comparative_budget(
        &book.list_accounts().unwrap(),
        &book.list_budgets(2025, 2026).unwrap(),
        &entries(&book),
        BudgetPeriod::new(2026, 1, 2).unwrap(),
    )
    .unwrap();

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].figures.current, figures(3_000, 1_100));
    assert_eq!(rows[0].figures.previous, figures(500, 400));
    assert_eq!(rows[1].figures.previous, figures(0, 0));
}

#[test]
fn monthly_budget_lists_every_month_of_the_period() {
    let (_dir, book) = filled_book();
    let rows = monthly_budget(
        &book.list_accounts().unwrap(),
        &book.list_budgets(2026, 2026).unwrap(),
        &entries(&book),
        BudgetPeriod::new(2026, 1, 3).unwrap(),
    )
    .unwrap();

    assert_eq!(
        rows[0].figures.months,
        [
            (1, figures(1_000, 1_100)),
            (2, figures(2_000, 0)),
            (3, figures(0, 9_999)),
        ]
    );
    assert_eq!(rows[0].figures.total, figures(3_000, 11_099));
    assert_eq!(
        BudgetPeriod::new(2026, 3, 1),
        Err(BudgetError::Range { from: 3, to: 1 })
    );
}
