use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::vat::{SortCode, VatClass};
use auden_store::{
    BankAccount, BookDb, BusinessDb, ChequeSeries, CodeList, OptionScreen, SettingCode,
    SettingList, StoreError,
};
use tempfile::TempDir;

fn new_book() -> (TempDir, BookDb) {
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
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    (dir, book)
}

fn row(code: u32, name: &str, group: Option<u32>) -> SettingCode {
    SettingCode {
        code,
        name: name.to_owned(),
        group,
    }
}

/// Adds, updates and lists one code, and rejects a taken and a missing number.
fn exercise(book: &BookDb, list: SettingList, group: Option<u32>) {
    let code = 900;
    book.add_setting_code(list, &row(code, "ראשון", group))
        .unwrap();
    assert!(matches!(
        book.add_setting_code(list, &row(code, "כפול", group)),
        Err(StoreError::DuplicateCode(..))
    ));
    book.update_setting_code(list, &row(code, "שני", None))
        .unwrap();
    assert!(matches!(
        book.update_setting_code(list, &row(901, "חסר", None)),
        Err(StoreError::CodeNotFound(..))
    ));
    let rows = book.setting_codes(list).unwrap();
    assert!(rows.contains(&row(code, "שני", group)), "{rows:?}");
}

#[test]
fn vat_codes() {
    exercise(&new_book().1, SettingList::VatCode, None);
}

#[test]
fn business_status_codes() {
    exercise(&new_book().1, SettingList::BusinessStatus, None);
}

#[test]
fn card_type_codes() {
    exercise(&new_book().1, SettingList::CardType, None);
}

#[test]
fn report_groups() {
    exercise(&new_book().1, SettingList::ReportGroup, None);
}

#[test]
fn report_sections_belong_to_a_group() {
    let (_dir, book) = new_book();
    let list = SettingList::ReportSection;
    assert!(matches!(
        book.add_setting_code(list, &row(1, "מזומנים", None)),
        Err(StoreError::SectionGroup)
    ));
    assert!(matches!(
        book.add_setting_code(list, &row(1, "מזומנים", Some(1))),
        Err(StoreError::CodeNotFound(..))
    ));
    book.add_setting_code(SettingList::ReportGroup, &row(1, "נכסים", None))
        .unwrap();
    exercise(&book, list, Some(1));
}

#[test]
fn balance_classes() {
    exercise(&new_book().1, SettingList::BalanceClass, None);
}

#[test]
fn receipt_types() {
    exercise(
        &new_book().1,
        SettingList::Register(CodeList::ReceiptType),
        None,
    );
}

#[test]
fn deposit_types() {
    exercise(
        &new_book().1,
        SettingList::Register(CodeList::DepositType),
        None,
    );
}

#[test]
fn bank_codes() {
    exercise(&new_book().1, SettingList::Register(CodeList::Bank), None);
}

#[test]
fn payment_types() {
    exercise(
        &new_book().1,
        SettingList::Register(CodeList::PaymentType),
        None,
    );
}

#[test]
fn sort_codes() {
    let (_dir, book) = new_book();
    let mut code = SortCode {
        code: 10,
        name: "הכנסות".to_owned(),
        class: VatClass::TaxableSales,
        vat_rate: 1_800,
    };
    assert!(matches!(
        book.update_sort_code(&code),
        Err(StoreError::SortCodeNotFound(10))
    ));
    book.add_sort_code(&code).unwrap();
    code.class = VatClass::ExemptSales;
    code.vat_rate = 0;
    book.update_sort_code(&code).unwrap();
    assert_eq!(book.list_sort_codes().unwrap(), [code]);
}

#[test]
fn cheque_numbers() {
    let (_dir, book) = new_book();
    let account = BankAccount {
        bank: 12,
        branch: 600,
        number: 12345,
    };
    let series = ChequeSeries { account, next: 100 };
    assert!(book.add_cheque_series(series).is_err());
    book.connection()
        .execute_batch(
            "INSERT INTO account (code, name, side, type, report_section) \
             VALUES (120, 'בנק', 'debit', 'asset', '1')",
        )
        .unwrap();
    book.open_bank_account(account, 120, "").unwrap();
    assert!(matches!(
        book.update_cheque_series(series),
        Err(StoreError::ChequeSeriesNotFound)
    ));
    book.add_cheque_series(series).unwrap();
    assert!(matches!(
        book.add_cheque_series(series),
        Err(StoreError::DuplicateChequeSeries)
    ));
    let next = ChequeSeries { account, next: 200 };
    book.update_cheque_series(next).unwrap();
    assert_eq!(book.cheque_series().unwrap(), [next]);
}

#[test]
fn option_screens_keep_valid_values_and_reset() {
    let (_dir, book) = new_book();
    let print = OptionScreen::Print;
    assert!(
        book.save_options(print, &[("paper", "A4"), ("copies", "0")])
            .is_err()
    );
    assert_eq!(book.option(print, "paper").unwrap(), None);
    book.save_options(print, &[("copies", "2")]).unwrap();
    book.save_options(print, &[("copies", "3")]).unwrap();
    assert_eq!(book.option(print, "copies").unwrap().as_deref(), Some("3"));

    let mail = OptionScreen::Mail;
    assert!(book.save_options(mail, &[("password", "x")]).is_err());
    book.save_options(mail, &[("sender", "a@example.com")])
        .unwrap();

    let invoices = OptionScreen::IsraelInvoices;
    book.save_options(invoices, &[("client-id", "abc")])
        .unwrap();
    book.reset_options(invoices).unwrap();
    assert_eq!(book.option(invoices, "client-id").unwrap(), None);
    assert!(book.option(mail, "sender").unwrap().is_some());
}
