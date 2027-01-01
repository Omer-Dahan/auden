//! The ledger mapping over synthetic database files built here, byte by byte.

use auden_core::account::{AccountType, Side};
use auden_core::business::{Business, BusinessType, VatStatus};
use auden_core::import::{Mapping, Section, Severity};
use auden_core::vat::VatClass;
use auden_import::ledger::{self, Reading};
use auden_import::sa12;
use auden_store::{BusinessDb, RowAction};
use chrono::NaiveDate;

const PAGE: usize = 4096;
const ROW_END: usize = 4090;

/// A stored value. Decimals carry two places.
#[derive(Clone, Copy)]
enum Cell {
    Int(i32),
    Dec(i64),
    Text(&'static str),
    /// Day of May 2023. A day past the 31st runs on into June.
    Day(u32),
}
use Cell::{Day, Dec, Int, Text};

impl Cell {
    fn domain(self) -> u16 {
        match self {
            Int(_) => 2,
            Dec(_) => 3,
            Text(_) => 9,
            Day(_) => 6,
        }
    }

    fn encode(self, out: &mut Vec<u8>) {
        match self {
            Int(number) => out.extend_from_slice(&number.to_le_bytes()),
            Text(text) => {
                out.push(u8::try_from(text.len()).unwrap());
                out.extend_from_slice(text.as_bytes());
            }
            Day(day) => {
                let epoch = NaiveDate::from_ymd_opt(1600, 2, 29).unwrap();
                let may = NaiveDate::from_ymd_opt(2023, 5, 1).unwrap();
                let date = may + chrono::Days::new(u64::from(day) - 1);
                let minutes = u32::try_from((date - epoch).num_minutes()).unwrap();
                out.extend_from_slice(&minutes.to_le_bytes());
            }
            Dec(hundredths) => {
                let mut rest = hundredths.unsigned_abs();
                let mut digits = Vec::new();
                while rest > 0 {
                    digits.push(u8::try_from(rest % 100).unwrap());
                    rest /= 100;
                }
                let exponent = if hundredths < 0 { 0x3F } else { 0xBF };
                out.push(u8::try_from(digits.len()).unwrap());
                out.push(exponent);
                out.extend(digits);
            }
        }
    }
}

struct Data {
    name: &'static str,
    rows: Vec<Vec<(&'static str, Cell)>>,
}

fn framed(body: &[u8]) -> Vec<u8> {
    let mut row = u16::try_from(body.len() + 2)
        .unwrap()
        .to_le_bytes()
        .to_vec();
    row.extend_from_slice(body);
    row
}

fn table_row(id: u32, name: &str, rows: usize) -> Vec<u8> {
    let mut body = vec![0; 52];
    body[2..6].copy_from_slice(&id.to_le_bytes());
    body[8..16].copy_from_slice(&(rows as u64).to_le_bytes());
    body.push(u8::try_from(name.len()).unwrap());
    body.extend_from_slice(name.as_bytes());
    framed(&body)
}

fn column_row(table: u32, id: u32, domain: u16, name: &str) -> Vec<u8> {
    let mut body = vec![0; 36];
    body[2..6].copy_from_slice(&table.to_le_bytes());
    body[6..10].copy_from_slice(&id.to_le_bytes());
    body[10..12].copy_from_slice(&domain.to_le_bytes());
    body[12] = 1;
    body[13] = b'Y';
    body.push(u8::try_from(name.len()).unwrap());
    body.extend_from_slice(name.as_bytes());
    framed(&body)
}

fn add_pages(file: &mut Vec<u8>, table: u32, rows: &[Vec<u8>]) {
    let mut rest = rows;
    while !rest.is_empty() {
        let mut page = vec![0; PAGE];
        let number = u32::try_from(file.len() / PAGE).unwrap();
        page[..4].copy_from_slice(&number.to_le_bytes());
        page[16] = 4;
        page[24..28].copy_from_slice(&table.to_le_bytes());
        let (mut end, mut slot) = (ROW_END, 0);
        while let Some(row) = rest.first().filter(|row| end - row.len() > 600) {
            end -= row.len();
            page[end..end + row.len()].copy_from_slice(row);
            let offset = u16::try_from(end - 28).unwrap();
            page[28 + 2 * slot..30 + 2 * slot].copy_from_slice(&offset.to_le_bytes());
            slot += 1;
            rest = &rest[1..];
        }
        page[22..24].copy_from_slice(&u16::try_from(slot).unwrap().to_le_bytes());
        page.copy_within(4080..4082, 18);
        page.copy_within(4082..4092, 6);
        file.extend(page);
    }
}

fn build(tables: &[Data]) -> sa12::Book {
    let mut table_rows = Vec::new();
    let mut column_rows = Vec::new();
    let mut data = Vec::new();
    for (index, table) in tables.iter().enumerate() {
        let id = 100 + u32::try_from(index).unwrap();
        let mut columns: Vec<(&str, u16)> = Vec::new();
        for &(name, cell) in table.rows.iter().flatten() {
            if !columns.iter().any(|&(known, _)| known == name) {
                columns.push((name, cell.domain()));
            }
        }
        for (number, &(name, domain)) in columns.iter().enumerate() {
            let number = u32::try_from(number).unwrap() + 1;
            column_rows.push(column_row(id, number, domain, name));
        }
        let rows: Vec<Vec<u8>> = table
            .rows
            .iter()
            .map(|row| {
                let mut bitmap = vec![0_u8; columns.len().div_ceil(8)];
                let mut values = Vec::new();
                for (bit, &(column, _)) in columns.iter().enumerate() {
                    if let Some(&(_, cell)) = row.iter().find(|(name, _)| *name == column) {
                        bitmap[bit / 8] |= 0x80 >> (bit % 8);
                        cell.encode(&mut values);
                    }
                }
                let mut body = vec![0];
                body.extend(bitmap);
                body.extend(values);
                framed(&body)
            })
            .collect();
        table_rows.push(table_row(id, table.name, rows.len()));
        data.push((id, rows));
    }
    table_rows.push(table_row(1, "ISYSTAB", tables.len() + 2));
    table_rows.push(table_row(2, "ISYSTABCOL", column_rows.len()));

    let mut file = vec![0; PAGE];
    add_pages(&mut file, 1, &table_rows);
    add_pages(&mut file, 2, &column_rows);
    for (id, rows) in data {
        add_pages(&mut file, id, &rows);
    }
    let pages = u32::try_from(file.len() / PAGE).unwrap();
    file[20..24].copy_from_slice(&0xDA7A_BA5E_u32.to_le_bytes());
    file[26..28].copy_from_slice(&12_u16.to_le_bytes());
    file[28..32].copy_from_slice(&pages.to_le_bytes());
    file[168..172].copy_from_slice(&0x121_u32.to_le_bytes());
    sa12::parse(&file).unwrap()
}

fn card(id: i32, name: &'static str, range: i32) -> Vec<(&'static str, Cell)> {
    vec![
        ("cust_id", Int(id)),
        ("cust_lname", Text(name)),
        ("cartis_code_id", Int(range)),
    ]
}

/// A ledger row. The amount is in agorot and goes to the column of its side.
fn acc(id: i32, side: i32, account: i32, amount: i64, day: u32) -> Vec<(&'static str, Cell)> {
    let (debit, credit) = if side == 1 { (amount, 0) } else { (0, amount) };
    vec![
        ("record_id", Int(id)),
        ("year", Int(2023)),
        ("month", Int(5)),
        ("line", Int(id + 40)),
        ("acc_code", Int(side)),
        ("asmchta_date", Day(day)),
        ("due_date", Day(day)),
        ("cust_id", Int(account)),
        ("schum_hova", Dec(debit)),
        ("schum_zchut", Dec(credit)),
    ]
}

fn mam(code: i32) -> Vec<(&'static str, Cell)> {
    vec![("mam_code", Int(code))]
}

fn sort(code: i32, mam_code: i32, share: i64) -> Vec<(&'static str, Cell)> {
    vec![
        ("sort_code", Int(code)),
        ("sort_code_name", Text("sort")),
        ("mam_code", Int(mam_code)),
        ("mam_rate", Dec(share)),
        ("dec4", Dec(1700)),
    ]
}

fn cards() -> Vec<Vec<(&'static str, Cell)>> {
    let mut customer = card(1001, "Customer", 1);
    customer.extend([
        ("cust_fname", Text("Dana")),
        ("id_number", Int(123_456_789)),
        ("nmb_rate", Dec(500)),
        ("pymnt_trm", Int(30)),
        ("street1", Text("Herzl 1")),
        ("city1", Text("Haifa")),
        ("contact1", Text("Noa")),
    ]);
    let mut supplier = card(2001, "Supplier", 20);
    supplier.push(("osek_num", Int(123_456_782)));
    vec![
        customer,
        supplier,
        card(4000, "Sales", 40),
        card(4100, "Expense", 42),
        card(9901, "Bank", 99),
        card(9902, "Owner", 99),
    ]
}

fn book(ledger: Vec<Vec<(&'static str, Cell)>>) -> sa12::Book {
    book_with(cards(), ledger)
}

fn book_with(
    cards: Vec<Vec<(&'static str, Cell)>>,
    ledger: Vec<Vec<(&'static str, Cell)>>,
) -> sa12::Book {
    build(&[
        Data {
            name: "t_acc",
            rows: ledger,
        },
        Data {
            name: "t_customers",
            rows: cards,
        },
        Data {
            name: "t_sort_code",
            rows: vec![sort(100, 2, 10_000), sort(208, 4, 6667)],
        },
        Data {
            name: "t_mamcode",
            rows: vec![mam(2), mam(4), mam(7)],
        },
        Data {
            name: "t_bank_account",
            rows: vec![vec![("cust_id", Int(9901))]],
        },
    ])
}

fn read(ledger: Vec<Vec<(&'static str, Cell)>>) -> Reading {
    ledger::map(&book(ledger))
}

fn blocking(reading: &Reading) -> Vec<String> {
    let mut issues = reading.issues.clone();
    issues.extend(reading.batch.validate());
    issues
        .into_iter()
        .filter(|issue| issue.severity == Severity::Blocking)
        .map(|issue| format!("{}:{}", issue.key, issue.message))
        .collect()
}

fn lines(reading: &Reading, entry: usize) -> Vec<(u32, Side, i64)> {
    reading.batch.entries[entry]
        .value
        .lines
        .iter()
        .map(|line| (line.account, line.side, line.amount))
        .collect()
}

#[test]
fn a_two_line_voucher_becomes_an_entry() {
    let mut first = acc(7, 1, 1001, 11_700, 3);
    first.extend([
        ("asmacta1", Text("A-15")),
        ("asmacta2", Text("99")),
        ("pratim", Text("sale")),
        ("sort_code", Int(100)),
    ]);
    let reading = read(vec![first, acc(8, 2, 4000, 11_700, 3)]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    let entry = &reading.batch.entries[0].value;
    let date = NaiveDate::from_ymd_opt(2023, 5, 3).unwrap();
    assert_eq!((entry.date, entry.number), (date, 7));
    assert_eq!(entry.reference, "A-15");
    assert_eq!(entry.description, "sale");
    assert_eq!(entry.lines[0].value_date, Some(date));
    assert_eq!(entry.lines[0].second_reference.as_deref(), Some("99"));
    assert_eq!(entry.lines[0].sort_code, Some(100));
    assert_eq!(
        lines(&reading, 0),
        [(1001, Side::Debit, 11_700), (4000, Side::Credit, 11_700)]
    );
    assert!(reading.batch.documents.is_empty() && reading.batch.receipts.is_empty());
}

#[test]
fn a_multi_line_voucher_with_no_reference_is_named_by_its_first_row() {
    // Stored out of order: the record number decides.
    let reading = read(vec![
        acc(3, 2, 2001, 300, 4),
        acc(1, 1, 4100, 100, 4),
        acc(2, 1, 9901, 200, 4),
    ]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    assert_eq!(reading.batch.entries.len(), 1);
    assert_eq!(reading.batch.entries[0].value.reference, "2023-05-41");
    assert_eq!(lines(&reading, 0).len(), 3);
}

#[test]
fn a_negative_reversal_moves_to_the_other_side() {
    let reading = read(vec![acc(1, 1, 4100, -550, 5), acc(2, 2, 9901, -550, 5)]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    assert_eq!(
        lines(&reading, 0),
        [(4100, Side::Credit, 550), (9901, Side::Debit, 550)]
    );
}

#[test]
fn a_zero_row_is_dropped_and_counted() {
    let reading = read(vec![
        acc(1, 1, 4100, 100, 5),
        acc(2, 1, 4100, 0, 5),
        acc(3, 2, 9901, 100, 5),
        acc(4, 2, 9901, 0, 6),
    ]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    assert_eq!(reading.zero_rows, 2);
    assert_eq!(lines(&reading, 0).len(), 2);
}

#[test]
fn the_running_balance_closes_each_voucher_and_the_batch_balances() {
    let reading = read(vec![
        acc(1, 1, 1001, 1_000, 6),
        acc(2, 2, 4000, 1_000, 6),
        acc(3, 1, 4100, 250, 7),
        acc(4, 2, 2001, 250, 7),
    ]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    let keys: Vec<_> = reading.batch.entries.iter().map(|row| &row.key).collect();
    assert_eq!(keys, ["1", "3"]);
    let total = |side| -> i64 {
        let entries = reading.batch.entries.iter();
        entries
            .flat_map(|row| &row.value.lines)
            .filter(|line| line.side == side)
            .map(|line| line.amount)
            .sum()
    };
    assert_eq!(total(Side::Debit), 1_250);
    assert_eq!(total(Side::Credit), 1_250);
}

#[test]
fn an_unbalanced_voucher_and_a_single_row_are_refused() {
    let unbalanced = read(vec![acc(1, 1, 4100, 100, 5), acc(2, 2, 9901, 90, 5)]);
    let single = read(vec![acc(1, 1, 4100, 100, 5)]);

    for reading in [unbalanced, single] {
        assert!(reading.batch.entries.is_empty());
        assert_eq!(reading.issues[0].section, Section::Entry);
        assert_eq!(reading.issues[0].severity, Severity::Blocking);
    }
}

#[test]
fn a_voucher_on_two_dates_in_one_month_takes_the_earlier_one_and_warns() {
    let reading = read(vec![acc(1, 1, 4100, 100, 20), acc(2, 2, 9901, 100, 6)]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    let entry = &reading.batch.entries[0].value;
    let day = |day| NaiveDate::from_ymd_opt(2023, 5, day);
    assert_eq!(Some(entry.date), day(6));
    let value_dates: Vec<_> = entry.lines.iter().map(|line| line.value_date).collect();
    assert_eq!(value_dates, [day(20), day(6)]);
    let warning = reading
        .issues
        .iter()
        .find(|issue| issue.section == Section::Entry)
        .unwrap();
    assert_eq!(
        (warning.key.as_str(), warning.severity),
        ("1", Severity::Warning)
    );
    assert!(warning.message.contains("06/05/2023, 20/05/2023"));
}

#[test]
fn one_accounting_month_with_value_dates_in_two_months_imports_with_a_warning() {
    let reading = read(vec![acc(1, 1, 4100, 100, 32), acc(2, 2, 9901, 100, 31)]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    let entry = &reading.batch.entries[0].value;
    assert_eq!(Some(entry.date), NaiveDate::from_ymd_opt(2023, 5, 31));
    let warning = reading
        .issues
        .iter()
        .find(|issue| issue.section == Section::Entry)
        .unwrap();
    assert_eq!(warning.severity, Severity::Warning);
    assert!(warning.message.contains("31/05/2023, 01/06/2023"));
}

#[test]
fn a_voucher_spanning_two_accounting_months_is_refused() {
    let mut second = acc(2, 2, 9901, 100, 5);
    for (name, cell) in &mut second {
        if *name == "month" {
            *cell = Int(6);
        }
    }
    let reading = read(vec![acc(1, 1, 4100, 100, 5), second]);

    assert!(reading.batch.entries.is_empty());
    assert_eq!(reading.issues[0].section, Section::Entry);
    assert_eq!(reading.issues[0].severity, Severity::Blocking);
}

#[test]
fn accounts_and_cards_follow_the_card_range() {
    let reading = read(vec![acc(1, 1, 1001, 0, 1)]);
    let kinds: Vec<_> = reading
        .batch
        .accounts
        .iter()
        .map(|row| (row.value.code, row.value.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            (1001, AccountType::Asset),
            (2001, AccountType::Liability),
            (4000, AccountType::Income),
            (4100, AccountType::Expense),
            (9901, AccountType::Asset),
            (9902, AccountType::Equity),
        ]
    );
    assert_eq!(reading.batch.customers.len(), 2);
    let customer = &reading.batch.customers[0].value;
    assert_eq!(customer.name, "Customer Dana");
    assert_eq!(customer.withholding.hundredths(), 500);
    assert_eq!(customer.payment_days, 30);
    assert_eq!(
        (customer.address.as_str(), customer.contact.as_str()),
        ("Herzl 1", "Noa")
    );
    let rates: Vec<_> = reading
        .batch
        .sort_codes
        .iter()
        .map(|row| (row.value.class, row.value.vat_rate))
        .collect();
    assert_eq!(
        rates,
        [(VatClass::TaxableSales, 1700), (VatClass::Input, 1133)]
    );
}

#[test]
fn a_supplier_card_gets_no_ledger_account_of_its_own() {
    let reading = read(vec![acc(1, 1, 4100, 250, 7), acc(2, 2, 2001, 250, 7)]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    let batch = &reading.batch;
    assert!(batch.accounts.iter().any(|row| row.value.code == 2001));
    assert!(batch.customers.iter().any(|row| row.key == "2001"));
    let linked: Vec<_> = batch
        .customer_accounts
        .iter()
        .map(|row| row.value.account)
        .collect();
    assert_eq!(linked, [1001]);
}

#[test]
fn a_card_with_a_bad_check_digit_is_kept_and_warned() {
    let reading = read(vec![acc(1, 1, 1001, 0, 1)]);

    assert_eq!(blocking(&reading), Vec::<String>::new());
    assert!(reading.batch.customers[0].value.tax_id.is_some());
    let warned: Vec<_> = reading
        .batch
        .validate()
        .into_iter()
        .filter(|issue| issue.section == Section::Customer)
        .map(|issue| (issue.key, issue.severity))
        .collect();
    assert_eq!(warned, [("1001".to_owned(), Severity::Warning)]);
}

#[test]
fn an_unknown_vat_code_is_an_issue() {
    let reading = ledger::map(&build(&[
        Data {
            name: "t_acc",
            rows: vec![acc(1, 1, 1, 0, 1)],
        },
        Data {
            name: "t_customers",
            rows: vec![card(1, "A", 40)],
        },
        Data {
            name: "t_sort_code",
            rows: vec![sort(5, 6, 0)],
        },
        Data {
            name: "t_mamcode",
            rows: vec![mam(6)],
        },
    ]));

    assert!(reading.batch.sort_codes.is_empty());
    assert_eq!(reading.issues[0].section, Section::SortCode);
    assert_eq!(reading.issues[0].severity, Severity::Blocking);
}

#[test]
fn two_cards_with_the_same_name_both_land_with_accounts() {
    let mut first = card(1001, "Twin", 1);
    first.push(("id_number", Int(123_456_782)));
    let second = card(1002, "Twin", 1);
    let reading = ledger::map(&book_with(
        vec![first, second, card(4000, "Sales", 40)],
        vec![acc(1, 1, 1001, 100, 5), acc(2, 2, 4000, 100, 5)],
    ));
    assert_eq!(blocking(&reading), Vec::<String>::new());

    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "Twins".to_owned(),
        number,
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let target = db.open_book(&"514000009".parse().unwrap()).unwrap();
    let run = || {
        let mapping = Mapping::default();
        let plan = target.preview_import(&reading.batch, &mapping).unwrap();
        target
            .run_import(&reading.batch, &mapping, &plan.token)
            .unwrap()
            .plan
    };

    let first_run = run();
    assert_eq!(first_run.count(RowAction::Duplicate), 0);
    let mut accounts: Vec<_> = target
        .list_customers()
        .unwrap()
        .iter()
        .map(|card| target.customer_account(card.id).unwrap())
        .collect();
    accounts.sort_unstable();
    assert_eq!(accounts, [Some(1001), Some(1002)]);

    let second_run = run();
    assert_eq!(second_run.count(RowAction::Create), 0);
    assert_eq!(target.list_customers().unwrap().len(), 2);
}

#[test]
fn the_empty_template_card_imports_when_the_ledger_uses_it() {
    let mut all = cards();
    all.push(card(0, "", 0));
    let reading = ledger::map(&book_with(
        all,
        vec![acc(1, 1, 4100, 100, 5), acc(2, 2, 0, 100, 5)],
    ));

    assert_eq!(blocking(&reading), Vec::<String>::new());
    assert_eq!(
        lines(&reading, 0),
        [(4100, Side::Debit, 100), (999_999_999, Side::Credit, 100)]
    );
    let account = reading.batch.accounts.iter().find(|row| row.key == "0");
    assert_eq!(account.unwrap().value.name, "חשבון 0");
    assert!(
        reading
            .issues
            .iter()
            .any(|issue| issue.key == "0" && issue.severity == Severity::Warning)
    );
}
