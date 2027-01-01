//! Synthetic חשבשבת files: both movement layouts, and account cards with their parameters.

use std::fs;
use std::path::PathBuf;

use auden_core::account::Side;
use auden_core::import::{Issue, Severity};
use auden_import::heshbon::{
    HeshbonError, Layout, Reading, add_missing_accounts, read_accounts, read_movements,
};
use auden_import::table::TextEncoding;
use chrono::NaiveDate;
use tempfile::TempDir;

/// Windows-1255 bytes of ASCII and Hebrew letters.
fn cp1255(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match u32::from(c) {
            code @ 0x05D0..=0x05EA => u8::try_from(code - 0x05D0 + 0xE0).unwrap(),
            code => u8::try_from(code).unwrap(),
        })
        .collect()
}

/// A record of `size` characters, CR+LF included.
fn record(size: usize, fields: &[(usize, &str)]) -> String {
    let mut chars = vec![' '; size - 2];
    for (start, value) in fields {
        for (offset, c) in value.chars().enumerate() {
            chars[start - 1 + offset] = c;
        }
    }
    chars.into_iter().collect::<String>() + "\r\n"
}

fn short(amount: &str) -> String {
    record(
        90,
        &[
            (1, "1001"),
            (9, "4000"),
            (17, "55"),
            (22, "050226"),
            (33, "060226"),
            (39, amount),
            (54, "מכירה במזומן"),
        ],
    )
}

fn detailed(debits: [&str; 2], credits: [&str; 2]) -> String {
    record(
        180,
        &[
            (4, "77"),
            (9, "050226"),
            (20, "050226"),
            (29, "קניה"),
            (51, "5000"),
            (59, "5001"),
            (67, "2000"),
            (83, debits[0]),
            (95, debits[1]),
            (107, credits[0]),
            (119, credits[1]),
        ],
    )
}

fn movements(size: usize, count: &str, records: &[String]) -> Vec<u8> {
    let opening = record(size, &[(1, &format!("{count:>3}"))]);
    cp1255(&(opening + &records.concat()))
}

fn folder(files: &[(&str, &[u8])]) -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        fs::write(folder.path().join(name), bytes).unwrap();
    }
    let first = folder.path().join(files[0].0);
    (folder, first)
}

fn read(bytes: &[u8]) -> Result<Reading, HeshbonError> {
    let (_folder, path) = folder(&[("MOVEIN.DAT", bytes)]);
    read_movements(&path, None)
}

fn blocking(reading: &Reading) -> Vec<&Issue> {
    reading
        .issues
        .iter()
        .filter(|issue| issue.severity == Severity::Blocking)
        .collect()
}

#[test]
fn short_layout_is_read() {
    let reading = read(&movements(90, "1", &[short("+00000011750")])).unwrap();
    assert_eq!(reading.summary.layout, Layout::ShortMovements);
    assert_eq!(reading.summary.encoding, TextEncoding::Windows1255);
    assert_eq!(reading.summary.records, 1);
    assert!(reading.issues.is_empty());
    assert!(reading.batch.validate().is_empty());
    let entry = &reading.batch.entries[0].value;
    assert_eq!(entry.date, NaiveDate::from_ymd_opt(2026, 2, 5).unwrap());
    assert_eq!(entry.reference, "55");
    assert_eq!(entry.description, "מכירה במזומן");
    let lines: Vec<_> = entry
        .lines
        .iter()
        .map(|line| (line.account, line.side, line.amount))
        .collect();
    assert_eq!(
        lines,
        [(1001, Side::Debit, 11_750), (4000, Side::Credit, 11_750)]
    );
}

#[test]
fn detailed_layout_is_read_and_a_zero_count_is_unknown() {
    let balanced = detailed(["10000", "1700"], ["11700", ""]);
    let reading = read(&movements(180, "0", &[balanced])).unwrap();
    assert_eq!(reading.summary.layout, Layout::DetailedMovements);
    assert!(blocking(&reading).is_empty());
    assert!(reading.batch.validate().is_empty());
    let entry = &reading.batch.entries[0].value;
    assert_eq!(entry.description, "קניה");
    assert_eq!(entry.lines.len(), 3);
}

#[test]
fn an_amount_is_whole_agorot() {
    let reading = read(&movements(90, "1", &[short("+00000061500")])).unwrap();
    assert_eq!(reading.batch.entries[0].value.lines[0].amount, 61_500);
    let error = read(&movements(90, "1", &[short("615.00")])).unwrap_err();
    assert!(matches!(error, HeshbonError::Corrupt { record: 2, .. }));
}

/// A detailed record of one side.
fn one_side(account: usize, amount: usize, key: &str, value: &str) -> String {
    let fields = [
        (4, "88"),
        (9, "050226"),
        (20, "050226"),
        (account, key),
        (amount, value),
    ];
    record(180, &fields)
}

fn debit(value: &str) -> String {
    one_side(51, 83, "5000", value)
}

fn credit(value: &str) -> String {
    one_side(67, 107, "2000", value)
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
fn one_sided_records_close_into_one_voucher() {
    let records = [debit("+00000061500"), credit("+00000061500")];
    let reading = read(&movements(180, "2", &records)).unwrap();
    assert!(reading.issues.is_empty());
    assert!(reading.batch.validate().is_empty());
    assert_eq!(reading.summary.records, 2);
    assert_eq!(reading.batch.entries.len(), 1);
    assert_eq!(
        lines(&reading, 0),
        [(5000, Side::Debit, 61_500), (2000, Side::Credit, 61_500)]
    );
}

#[test]
fn one_sided_short_records_close_too() {
    let side = |at| record(90, &[(at, "1001"), (22, "050226"), (39, "500")]);
    let reading = read(&movements(90, "2", &[side(1), side(9)])).unwrap();
    assert!(reading.issues.is_empty());
    assert_eq!(reading.batch.entries.len(), 1);
    assert_eq!(
        lines(&reading, 0),
        [(1001, Side::Debit, 500), (1001, Side::Credit, 500)]
    );
}

#[test]
fn a_voucher_may_have_many_lines() {
    let records = [
        debit("10000"),
        credit("4000"),
        credit("6000"),
        debit("700"),
        credit("700"),
    ];
    let reading = read(&movements(180, "5", &records)).unwrap();
    assert!(reading.issues.is_empty());
    assert!(reading.batch.validate().is_empty());
    assert_eq!(reading.batch.entries.len(), 2);
    assert_eq!(lines(&reading, 0).len(), 3);
    assert_eq!(lines(&reading, 1).len(), 2);
    assert_ne!(reading.batch.entries[0].key, reading.batch.entries[1].key);
}

#[test]
fn an_unclosed_tail_blocks() {
    let records = [debit("500"), credit("500"), debit("10001"), credit("10000")];
    let reading = read(&movements(180, "4", &records)).unwrap();
    let issues = blocking(&reading);
    assert_eq!(issues.len(), 1);
    assert!(issues[0].message.contains("אינה מאוזנת"));
    assert!(issues[0].message.contains("רשומה 4"));
    assert_eq!(issues[0].key, reading.batch.entries[1].key);
}

#[test]
fn missing_account_and_amount_block() {
    let no_account = record(90, &[(22, "050226"), (39, "500")]);
    let no_amount = short("");
    let reading = read(&movements(90, "2", &[no_account, no_amount])).unwrap();
    let messages: Vec<_> = blocking(&reading).iter().map(|i| &i.message).collect();
    assert_eq!(messages.len(), 3);
    assert!(messages[0].contains("חובה בלי חשבון"));
    assert!(messages[1].contains("זכות בלי חשבון"));
    assert!(messages[2].contains("חסר סכום"));
}

#[test]
fn a_count_that_disagrees_is_refused() {
    let error = read(&movements(90, "2", &[short("100")])).unwrap_err();
    assert!(matches!(
        error,
        HeshbonError::Count {
            declared: 2,
            found: 1,
            ..
        }
    ));
    assert!(error.to_string().contains("ברשומה 1"));
}

#[test]
fn a_short_line_and_an_unknown_shape_are_refused() {
    let cut = record(89, &[(1, "1001")]);
    let error = read(&movements(90, "2", &[short("100"), cut])).unwrap_err();
    assert!(matches!(error, HeshbonError::Corrupt { record: 3, .. }));

    let error = read(&movements(100, "0", &[])).unwrap_err();
    assert!(matches!(error, HeshbonError::UnknownFormat { .. }));
    assert!(error.to_string().contains("ברשומה 1"));

    for damaged in [&b""[..], b"\x00\xFF\x81", b"abc\r\n"] {
        assert!(read(damaged).is_err());
    }
}

#[test]
fn the_caller_names_another_encoding() {
    let text = record(90, &[(1, "  0")]) + &short("100");
    let (_folder, path) = folder(&[("MOVEIN.DAT", text.as_bytes())]);
    let reading = read_movements(&path, Some(TextEncoding::Utf8)).unwrap();
    assert_eq!(reading.summary.encoding, TextEncoding::Utf8);
    assert_eq!(reading.batch.entries[0].value.description, "מכירה במזומן");
}

fn parameters() -> String {
    let mut lines = vec!["0"; 37];
    lines[0] = "80";
    lines[1] = "1 15";
    lines[2] = "16";
    lines[3] = "66 74";
    lines.join("\r\n") + "\r\n"
}

#[test]
fn accounts_are_read_by_their_parameter_file() {
    let cards = record(80, &[(1, "1001"), (16, "קופה ראשית"), (66, "810")]);
    let (_folder, path) = folder(&[
        ("HESHIN.DAT", &cp1255(&cards)),
        ("heshin.prm", parameters().as_bytes()),
    ]);
    let reading = read_accounts(&path, None).unwrap();
    assert_eq!(reading.summary.layout, Layout::Accounts);
    assert!(blocking(&reading).is_empty());
    assert!(reading.batch.validate().is_empty());
    let account = &reading.batch.accounts[0].value;
    assert_eq!(account.code, 1001);
    assert_eq!(account.name, "קופה ראשית");
    assert_eq!(account.report_section, "810");
}

#[test]
fn the_template_card_is_skipped_and_a_repeated_key_is_warned() {
    let card = |key, name| record(80, &[(1, key), (16, name)]);
    let cards = [
        card("0", "תבנית"),
        card("7056", "ראשון"),
        card("7056", "שני"),
        card("7056", "שלישי"),
    ]
    .concat();
    let (_folder, path) = folder(&[
        ("HESHIN.DAT", &cp1255(&cards)),
        ("heshin.prm", parameters().as_bytes()),
    ]);
    let reading = read_accounts(&path, None).unwrap();
    assert!(blocking(&reading).is_empty());
    assert_eq!(reading.batch.accounts.len(), 1);
    assert_eq!(reading.batch.accounts[0].value.name, "ראשון");
    assert!(reading.issues.iter().all(|issue| issue.key == "7056"));
    let repeated: Vec<_> = reading
        .issues
        .iter()
        .filter(|issue| issue.message.contains("כבר מופיע ברשומה 2"))
        .map(|issue| issue.message.split(':').next().unwrap())
        .collect();
    assert_eq!(repeated, ["רשומה 3", "רשומה 4"]);
}

#[test]
fn a_missing_parameter_file_is_refused() {
    let (_folder, path) = folder(&[("HESHIN.DAT", &cp1255(&record(80, &[(1, "1")])))]);
    let error = read_accounts(&path, None).unwrap_err();
    assert!(matches!(error, HeshbonError::MissingFile("HESHIN.PRM")));
    assert!(error.to_string().contains("HESHIN.PRM"));
}

#[test]
fn an_account_missing_from_the_cards_gets_a_placeholder() {
    let cards = record(80, &[(1, "1001"), (16, "קופה ראשית")]);
    let moved = movements(90, "1", &[short("500")]);
    let (_folder, path) = folder(&[
        ("HESHIN.DAT", &cp1255(&cards)),
        ("heshin.prm", parameters().as_bytes()),
        ("MOVEIN.DAT", &moved),
    ]);
    let mut batch = read_movements(&path.with_file_name("MOVEIN.DAT"), None)
        .unwrap()
        .batch;
    batch.accounts = read_accounts(&path, None).unwrap().batch.accounts;
    let issues = add_missing_accounts(&mut batch);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].severity, Severity::Warning);
    assert_eq!(issues[0].key, "4000");
    let names: Vec<_> = batch
        .accounts
        .iter()
        .map(|row| (row.value.code, row.value.name.as_str()))
        .collect();
    assert_eq!(names, [(1001, "קופה ראשית"), (4000, "חשבון 4000")]);
    assert!(batch.validate().is_empty());
}
