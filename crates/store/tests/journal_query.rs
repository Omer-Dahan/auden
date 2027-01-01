use auden_core::account::{Account, AccountType, Side};
use auden_core::bank::StatementEntry;
use auden_core::bank_recon::BookLineId;
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::deposit::DepositKind;
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::import::{History, ImportBatch, ImportDocument, Mapping, Row, Source};
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine};
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    BankAccount, BookDb, BookSettings, BusinessDb, EditError, EntryEdit, EntryLock, JournalFilter,
    PaymentAccounts, Signature, SourceKind, StoreError,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;
const CASH: u32 = 110;
const BANK: u32 = 120;
const VAT: u32 = 240;
const INCOME: u32 = 800;
const EXPENSE: u32 = 600;
const CAPITAL: u32 = 900;
const BY: Signature<'static> = Signature {
    user: "דנה",
    reason: "תיקון",
};
const ACCOUNT: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 1234,
};

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn new_book() -> (TempDir, BookDb, i64) {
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
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for (code, kind) in [
        (RECEIVABLE, AccountType::Asset),
        (CASH, AccountType::Asset),
        (BANK, AccountType::Asset),
        (VAT, AccountType::Liability),
        (INCOME, AccountType::Income),
        (EXPENSE, AccountType::Expense),
        (CAPITAL, AccountType::Equity),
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
        vat_rate: 1800,
        receivable_account: Some(RECEIVABLE),
        vat_account: Some(VAT),
        income_account: Some(INCOME),
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(CASH),
        bank: Some(BANK),
        cheque: Some(CASH),
        card: Some(CASH),
    })
    .unwrap();
    book.add_bank_account(ACCOUNT, BANK).unwrap();
    let customer = book.add_customer(&customer()).unwrap();
    (dir, book, customer)
}

fn customer() -> Customer {
    Customer {
        name: "לקוח".to_owned(),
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
    }
}

fn entry(reference: &str, day: u32, debit: u32, amount: i64) -> JournalEntry {
    let line = |account, side| JournalLine {
        account,
        side,
        amount,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    JournalEntry {
        date: date(3, day),
        reference: reference.to_owned(),
        number: 1,
        description: format!("תשלום {reference}"),
        status: EntryStatus::Open,
        lines: vec![line(debit, Side::Debit), line(INCOME, Side::Credit)],
    }
}

fn line() -> DocumentLine {
    DocumentLine {
        description: "עבודה".to_owned(),
        quantity: 1_000,
        unit_price: 10_000,
        sort_code: None,
        item: None,
        project: None,
    }
}

fn content(kind: DocumentKind, customer: i64) -> DocumentContent {
    DocumentContent {
        kind,
        date: date(3, 5),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![line()],
    }
}

fn find(book: &BookDb, filter: JournalFilter) -> Vec<String> {
    let found = book.find_entries(&filter).unwrap();
    found.into_iter().map(|row| row.entry.reference).collect()
}

fn id_of(book: &BookDb, reference: &str) -> i64 {
    let filter = JournalFilter {
        text: Some(reference.to_owned()),
        ..JournalFilter::default()
    };
    let found = book.find_entries(&filter).unwrap();
    found
        .iter()
        .find(|row| row.entry.reference == reference)
        .unwrap()
        .id
}

fn rename() -> EntryEdit {
    EntryEdit {
        description: Some("אחר".to_owned()),
        ..EntryEdit::default()
    }
}

fn moved(day: u32) -> EntryEdit {
    EntryEdit {
        date: Some(date(3, day)),
        ..EntryEdit::default()
    }
}

fn cash_receipt(book: &BookDb, customer: i64) {
    let receipt = ReceiptContent {
        date: date(3, 6),
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount: 5_000,
        }],
    };
    book.add_receipt(&receipt, &[]).unwrap();
}

#[test]
fn every_filter_narrows_the_journal() {
    let (_dir, book, customer) = new_book();
    book.post_entry(&entry("שכירות", 1, EXPENSE, 1_000))
        .unwrap();
    book.post_entry(&entry("ABC-7", 20, CASH, 2_500)).unwrap();
    let id = book
        .add_draft(&content(DocumentKind::TaxInvoice, customer))
        .unwrap();
    book.issue_document(id).unwrap();
    cash_receipt(&book, customer);

    let by = |change: fn(&mut JournalFilter)| {
        let mut filter = JournalFilter::default();
        change(&mut filter);
        find(&book, filter)
    };
    assert_eq!(by(|_| {}), ["שכירות", "חשבונית מס", "קבלה", "ABC-7"]);
    assert_eq!(by(|f| f.from = Some(date(3, 6))), ["קבלה", "ABC-7"]);
    assert_eq!(by(|f| f.to = Some(date(3, 5))), ["שכירות", "חשבונית מס"]);
    assert_eq!(by(|f| f.account = Some(EXPENSE)), ["שכירות"]);
    assert_eq!(by(|f| f.text = Some("abc".to_owned())), ["ABC-7"]);
    assert_eq!(by(|f| f.text = Some("תשלום שכ".to_owned())), ["שכירות"]);
    assert_eq!(by(|f| f.amount = Some(2_500)), ["ABC-7"]);
    // The total of the invoice, and its net line.
    assert_eq!(by(|f| f.amount = Some(11_800)), ["חשבונית מס"]);
    assert_eq!(by(|f| f.amount = Some(10_000)), ["חשבונית מס"]);
    assert_eq!(
        by(|f| f.source = Some(SourceKind::Manual)),
        ["שכירות", "ABC-7"]
    );
    assert_eq!(
        by(|f| f.source = Some(SourceKind::Document)),
        ["חשבונית מס"]
    );
    assert_eq!(by(|f| f.source = Some(SourceKind::Receipt)), ["קבלה"]);
    assert!(by(|f| f.source = Some(SourceKind::Bank)).is_empty());
    assert_eq!(
        by(|f| {
            f.from = Some(date(3, 2));
            f.account = Some(INCOME);
            f.source = Some(SourceKind::Manual);
        }),
        ["ABC-7"]
    );

    book.add_deposit(
        DepositKind::Cash,
        date(3, 8),
        ACCOUNT,
        &[auden_store::ReceiptLineRef {
            receipt: 1,
            line: 1,
        }],
    )
    .unwrap();
    assert_eq!(by(|f| f.source = Some(SourceKind::Bank)), ["הפקדת מזומן"]);

    let backwards = JournalFilter {
        from: Some(date(3, 2)),
        to: Some(date(3, 1)),
        ..JournalFilter::default()
    };
    assert!(matches!(
        book.find_entries(&backwards),
        Err(StoreError::Journal(JournalError::InvalidPeriod { .. }))
    ));
}

fn assert_owned(book: &BookDb, reference: &str, number: u32, source: &str) {
    let err = book
        .edit_entry(reference, number, &rename(), BY)
        .unwrap_err();
    assert!(
        matches!(err, StoreError::Edit(EditError::GeneratedEntry(_))),
        "{err}"
    );
    assert!(err.to_string().contains(source), "{err}");
}

#[test]
fn a_document_and_a_receipt_own_their_entries() {
    let (_dir, book, customer) = new_book();
    let id = book
        .add_draft(&content(DocumentKind::TaxInvoice, customer))
        .unwrap();
    book.issue_document(id).unwrap();
    cash_receipt(&book, customer);

    assert_owned(&book, "חשבונית מס", 1, "חשבונית מס 1");
    assert_owned(&book, "קבלה", 1, "קבלה 1");
    let detail = book.entry_detail(id_of(&book, "קבלה")).unwrap();
    assert_eq!(detail.source.kind, SourceKind::Receipt);
    assert_eq!(detail.entry.lines.len(), 2);
    assert_eq!(detail.locks, [EntryLock::Source("קבלה 1".to_owned())]);
}

#[test]
fn a_historical_document_owns_its_entry() {
    let (_dir, book, _) = new_book();
    let row = |key: &str| key.to_owned();
    let batch = ImportBatch {
        source: Source {
            system: "test".to_owned(),
            fingerprint: "v1".to_owned(),
        },
        customers: vec![Row {
            key: row("c1"),
            value: Customer {
                name: "לקוח ישן".to_owned(),
                ..customer()
            },
        }],
        entries: vec![Row {
            key: row("e1"),
            value: entry("יבוא", 5, RECEIVABLE, 11_700),
        }],
        documents: vec![Row {
            key: row("d1"),
            value: ImportDocument {
                kind: DocumentKind::TaxInvoice,
                number: 1,
                date: date(3, 5),
                due: None,
                customer: row("c1"),
                notes: String::new(),
                lines: vec![line()],
                total: 11_700,
                history: Some(History {
                    reference: "יבוא".to_owned(),
                    number: 1,
                    vat_rate: 1_700,
                    vat: 1_700,
                }),
            },
        }],
        ..ImportBatch::default()
    };
    let plan = book.preview_import(&batch, &Mapping::default()).unwrap();
    book.run_import(&batch, &Mapping::default(), &plan.token)
        .unwrap();

    assert_owned(&book, "יבוא", 1, "חשבונית מס 1 (מסמך היסטורי שיובא)");
    let detail = book.entry_detail(id_of(&book, "יבוא")).unwrap();
    assert_eq!(detail.source.kind, SourceKind::Document);
}

#[test]
fn a_scanned_document_owns_its_entry() {
    let (_dir, book, _) = new_book();
    book.post_entry(&entry("A1", 1, EXPENSE, 8_000)).unwrap();
    book.attach_imported_document("A1", 1, EXPENSE, "scan-17.pdf")
        .unwrap();

    assert_owned(&book, "A1", 1, "מסמך סרוק scan-17.pdf");
}

#[test]
fn a_manual_invoice_entry_is_editable_until_the_invoice_is_cancelled() {
    let (_dir, book, customer) = new_book();
    book.add_pad_invoice(&content(DocumentKind::PadInvoice, customer), 40)
        .unwrap();
    let reference = DocumentKind::PadInvoice.label();

    assert_eq!(book.edit_entry(reference, 40, &rename(), BY).unwrap(), 1);
    let id = id_of(&book, reference);
    let detail = book.entry_detail(id).unwrap();
    assert_eq!(detail.source.kind, SourceKind::Document);
    assert!(detail.locks.is_empty());

    book.cancel_document(DocumentKind::PadInvoice, 40, date(3, 9), "דנה", "טעות")
        .unwrap();
    assert!(matches!(
        book.edit_entry(reference, 40, &moved(7), BY),
        Err(StoreError::Edit(EditError::ReversedInvoice(40)))
    ));
    assert_eq!(
        book.entry_detail(id).unwrap().locks,
        [EntryLock::Reversed(40)]
    );
}

#[test]
fn a_hand_posted_entry_that_resembles_a_generated_one_is_manual() {
    let (_dir, book, _) = new_book();
    for reference in ["invoice", "order", "ביטול עסקה"] {
        book.post_entry(&entry(reference, 1, CASH, 100)).unwrap();
        assert_eq!(book.edit_entry(reference, 1, &rename(), BY).unwrap(), 1);
    }
    let manual = JournalFilter {
        source: Some(SourceKind::Manual),
        ..JournalFilter::default()
    };
    assert_eq!(find(&book, manual).len(), 3);
    // Only the references of the two kinds of deposit are the system's.
    book.post_entry(&entry("הפקדת בעלים", 2, BANK, 100))
        .unwrap();
}

#[test]
fn a_bank_linked_entry_keeps_its_date_and_lines() {
    let (_dir, book, _) = new_book();
    book.post_entry(&entry("העברה", 10, BANK, 3_000)).unwrap();
    let id = id_of(&book, "העברה");
    let statement = book
        .add_statement_row(
            ACCOUNT,
            &StatementEntry {
                value_date: date(3, 11),
                amount: 3_000,
                reference: String::new(),
                description: String::new(),
            },
        )
        .unwrap();
    let line = BookLineId::Journal { entry: id, line: 1 };
    book.match_bank_line(ACCOUNT, line, statement, 5, "דנה")
        .unwrap();

    let err = book.edit_entry("העברה", 1, &moved(12), BY).unwrap_err();
    assert!(
        matches!(err, StoreError::Edit(EditError::FinalEntry(refused)) if refused == id),
        "{err}"
    );
    let detail = book.entry_detail(id).unwrap();
    assert_eq!(detail.source.kind, SourceKind::Manual);
    assert_eq!(
        detail.locks,
        [EntryLock::BankMatched("2026-03-11".to_owned())]
    );
    assert!(
        detail.locks[0]
            .message()
            .contains("בדף הבנק מתאריך 2026-03-11")
    );
    assert_eq!(book.edit_entry("העברה", 1, &rename(), BY).unwrap(), 1);
}

#[test]
fn a_closed_year_is_a_lock_and_an_unknown_id_is_refused() {
    let (_dir, book, _) = new_book();
    book.post_entry(&entry("A1", 1, EXPENSE, 100)).unwrap();
    let id = id_of(&book, "A1");
    book.close_year(2026, CAPITAL).unwrap();

    assert_eq!(
        book.entry_detail(id).unwrap().locks,
        [EntryLock::ClosedYear]
    );
    assert!(matches!(
        book.entry_detail(999),
        Err(StoreError::Edit(EditError::EntryIdNotFound(999)))
    ));
}
