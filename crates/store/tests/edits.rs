use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::expense::{ExpenseContent, ExpenseError, ExpenseLine, ExpenseTarget};
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine};
use auden_core::vat::{SortCode, VatClass};
use auden_store::{
    BookDb, BusinessDb, CellEdit, EditError, EntryEdit, ExpenseAccounts, ExpenseEdit, Signature,
    StoreError,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const PAYABLE: u32 = 200;
const INPUT_VAT: u32 = 210;
const OFFICE: u32 = 600;
const FUEL: u32 = 610;
const FUEL_SORT: u32 = 30;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn card(name: &str, kind: CardKind) -> Customer {
    Customer {
        name: name.to_owned(),
        kind,
        tax_id: None,
        address: String::new(),
        city: String::new(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 10,
        withholding: WithholdingRate::default(),
        active: true,
        vat_dealer: None,
    }
}

fn new_book(vat_status: VatStatus) -> (TempDir, BookDb, i64) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    book.add_sort_code(&SortCode {
        code: FUEL_SORT,
        name: "דלק".to_owned(),
        class: VatClass::Input,
        vat_rate: 1_800,
    })
    .unwrap();
    for (code, kind, sort_code) in [
        (PAYABLE, AccountType::Liability, None),
        (INPUT_VAT, AccountType::Asset, None),
        (OFFICE, AccountType::Expense, None),
        (FUEL, AccountType::Expense, Some(FUEL_SORT)),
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
    book.save_expense_accounts(&ExpenseAccounts {
        payable: Some(PAYABLE),
        input_vat: Some(INPUT_VAT),
    })
    .unwrap();
    let supplier = book
        .add_customer(&card("ספק א", CardKind::Supplier))
        .unwrap();
    (dir, book, supplier)
}

/// 100.00 of office supplies and 200.00 of fuel, both with 18% VAT.
fn invoice(supplier: i64, supplier_number: &str, day: u32) -> ExpenseContent {
    let line = |description: &str, target, amount, vat| ExpenseLine {
        description: description.to_owned(),
        target,
        amount,
        vat_rate: 1_800,
        vat,
    };
    ExpenseContent {
        supplier,
        supplier_number: supplier_number.to_owned(),
        date: date(day),
        due: None,
        scan_path: Some("scans/a.pdf".to_owned()),
        lines: vec![
            line("ציוד", ExpenseTarget::Account(OFFICE), 10_000, 1_800),
            line("דלק", ExpenseTarget::SortCode(FUEL_SORT), 20_000, 3_600),
        ],
    }
}

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(1), date(31)).unwrap()
}

fn line(account: u32, side: Side, amount: i64) -> JournalLine {
    JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    }
}

const BY: Signature<'static> = Signature {
    user: "דנה",
    reason: "תיקון טעות",
};

fn cell(card: i64, field: &str, value: &str) -> CellEdit {
    CellEdit {
        card,
        field: field.to_owned(),
        value: value.to_owned(),
    }
}

/// The audit rows as (entity, ID, field, old, new).
fn audit(book: &BookDb) -> Vec<(String, i64, String, String, String)> {
    book.edit_audit_log()
        .unwrap()
        .into_iter()
        .map(|row| {
            assert_eq!(
                (row.user.as_str(), row.reason.as_str()),
                (BY.user, BY.reason)
            );
            (row.entity, row.entity_id, row.field, row.old, row.new)
        })
        .collect()
}

fn row(
    entity: &str,
    id: i64,
    field: &str,
    old: &str,
    new: &str,
) -> (String, i64, String, String, String) {
    (entity.into(), id, field.into(), old.into(), new.into())
}

fn post_manual(book: &BookDb) -> i64 {
    post_manual_as(book, EntryStatus::Open)
}

fn post_manual_as(book: &BookDb, status: EntryStatus) -> i64 {
    let entry = JournalEntry {
        date: date(2),
        reference: "ידני".to_owned(),
        number: 1,
        description: "שכירות".to_owned(),
        status,
        lines: vec![
            line(OFFICE, Side::Debit, 5_000),
            line(PAYABLE, Side::Credit, 5_000),
        ],
    };
    book.post_entry(&entry).unwrap().id
}

#[test]
fn a_table_of_cards_is_saved_with_a_row_per_changed_field() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    let second = book.add_customer(&card("ספק ב", CardKind::Both)).unwrap();

    let changed = book
        .edit_customers(
            &[
                cell(supplier, "city", "חיפה"),
                cell(second, "payment-days", "30"),
                cell(second, "name", "ספק ב"),
            ],
            BY,
        )
        .unwrap();

    assert_eq!(changed, 2);
    assert_eq!(book.find_customer(supplier).unwrap().customer.city, "חיפה");
    assert_eq!(
        book.find_customer(second).unwrap().customer.payment_days,
        30
    );
    assert_eq!(
        audit(&book),
        [
            row("customer", supplier, "city", "", "חיפה"),
            row("customer", second, "payment-days", "10", "30"),
        ]
    );
}

#[test]
fn a_bad_cell_or_a_missing_signature_saves_no_card() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    let good = cell(supplier, "city", "חיפה");

    for bad in [
        cell(supplier, "name", " "),
        cell(supplier, "id-number", "123456789"),
        cell(supplier, "color", "red"),
        cell(supplier, "active", "maybe"),
        cell(999, "city", "חיפה"),
    ] {
        assert!(book.edit_customers(&[good.clone(), bad], BY).is_err());
    }
    let unsigned = Signature { user: " ", ..BY };
    assert!(book.edit_customers(&[good], unsigned).is_err());

    assert_eq!(book.find_customer(supplier).unwrap().customer.city, "");
    assert!(audit(&book).is_empty());
}

#[test]
fn a_card_keeps_a_kind_that_fits_its_invoices() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    book.add_expense_invoice(&invoice(supplier, "1", 5))
        .unwrap();

    let err = book
        .edit_customers(&[cell(supplier, "type", "customer")], BY)
        .unwrap_err();

    assert!(matches!(
        err,
        StoreError::Edit(EditError::HasPurchases(id)) if id == supplier
    ));
    book.edit_customers(&[cell(supplier, "type", "both")], BY)
        .unwrap();
}

#[test]
fn a_hand_posted_draft_is_edited_with_an_audit_trail() {
    let (_dir, book, _) = new_book(VatStatus::Liable);
    let id = post_manual_as(&book, EntryStatus::Draft);
    let edit = EntryEdit {
        date: Some(date(4)),
        description: None,
        lines: Some(vec![
            line(FUEL, Side::Debit, 7_000),
            line(PAYABLE, Side::Credit, 7_000),
        ]),
    };

    assert_eq!(book.edit_entry("ידני", 1, &edit, BY).unwrap(), 2);
    assert_eq!(book.edit_entry("ידני", 1, &edit, BY).unwrap(), 0);

    let entry = &entries(&book)[0];
    assert_eq!(entry.date, date(4));
    assert_eq!(entry.lines, edit.lines.unwrap());
    assert_eq!(
        audit(&book),
        [
            row("journal", id, "date", "2026-03-02", "2026-03-04"),
            row(
                "journal",
                id,
                "lines",
                "חובה 600 50.00; זכות 200 50.00",
                "חובה 610 70.00; זכות 200 70.00"
            ),
        ]
    );
}

#[test]
fn an_entry_must_stay_balanced_and_generated_entries_are_refused() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    post_manual(&book);
    book.add_expense_invoice(&invoice(supplier, "1", 5))
        .unwrap();
    let before = entries(&book);
    let unbalanced = EntryEdit {
        lines: Some(vec![
            line(OFFICE, Side::Debit, 1),
            line(PAYABLE, Side::Credit, 2),
        ]),
        ..EntryEdit::default()
    };
    let renamed = EntryEdit {
        description: Some("אחר".to_owned()),
        ..EntryEdit::default()
    };

    let err = book.edit_entry("ידני", 1, &unbalanced, BY).unwrap_err();
    assert!(matches!(
        err,
        StoreError::Journal(JournalError::Unbalanced { .. })
    ));
    let err = book
        .edit_entry("חשבונית הוצאה", 1, &renamed, BY)
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Edit(EditError::GeneratedEntry(_))
    ));
    let err = book.edit_entry("ידני", 9, &renamed, BY).unwrap_err();
    assert!(matches!(
        err,
        StoreError::Edit(EditError::EntryNotFound(..))
    ));

    assert_eq!(entries(&book), before);
    assert!(audit(&book).is_empty());
}

#[test]
fn an_edited_invoice_updates_its_entry_and_the_log() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    let second = book
        .add_customer(&card("ספק ב", CardKind::Supplier))
        .unwrap();
    book.add_expense_invoice(&invoice(supplier, "A-1", 5))
        .unwrap();
    let mut lines = invoice(supplier, "A-1", 5).lines;
    lines.truncate(1);

    let saved = book
        .edit_expense_invoice(
            1,
            &ExpenseEdit {
                supplier: Some(second),
                supplier_number: Some("A-2".to_owned()),
                date: Some(date(8)),
                due: None,
                lines: Some(lines),
            },
            BY,
        )
        .unwrap();

    assert_eq!(saved.totals.total, 11_800);
    assert_eq!(saved.content.due, Some(date(18)));
    assert_eq!(saved.content.scan_path.as_deref(), Some("scans/a.pdf"));
    let entry = &entries(&book)[0];
    assert_eq!(entry.date, date(8));
    assert_eq!(
        entry.lines,
        [
            line(OFFICE, Side::Debit, 10_000),
            line(INPUT_VAT, Side::Debit, 1_800),
            line(PAYABLE, Side::Credit, 11_800),
        ]
    );
    let rows = audit(&book);
    let fields: Vec<&str> = rows.iter().map(|row| row.2.as_str()).collect();
    assert_eq!(
        fields,
        ["supplier", "supplier_number", "date", "due", "lines"]
    );
    assert_eq!(rows[1], row("expense", 1, "supplier_number", "A-1", "A-2"));
}

#[test]
fn an_invoice_edit_follows_the_rules_of_a_new_invoice() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    for number in ["1", "2"] {
        book.add_expense_invoice(&invoice(supplier, number, 5))
            .unwrap();
    }
    let edit = ExpenseEdit {
        supplier_number: Some("1".to_owned()),
        ..ExpenseEdit::default()
    };

    let err = book.edit_expense_invoice(2, &edit, BY).unwrap_err();

    assert!(matches!(
        err,
        StoreError::Expense(ExpenseError::Duplicate { existing: 1, .. })
    ));
    assert!(matches!(
        book.edit_expense_invoice(9, &edit, BY).unwrap_err(),
        StoreError::Expense(ExpenseError::NotFound(9))
    ));
    assert!(audit(&book).is_empty());
}

#[test]
fn an_invoice_closed_by_a_payment_cannot_be_edited() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    book.add_expense_invoice(&invoice(supplier, "1", 5))
        .unwrap();
    book.connection()
        .execute(
            "INSERT INTO expense_closing (invoice, amount) VALUES (1, 100)",
            [],
        )
        .unwrap();
    let edit = ExpenseEdit {
        date: Some(date(8)),
        ..ExpenseEdit::default()
    };

    let err = book.edit_expense_invoice(1, &edit, BY).unwrap_err();

    assert!(matches!(err, StoreError::Expense(ExpenseError::Closed(1))));
    assert_eq!(entries(&book)[0].date, date(5));
    assert!(audit(&book).is_empty());
}
