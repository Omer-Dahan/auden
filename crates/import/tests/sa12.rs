//! The reader against a page file built here, and, when `SA12_SAMPLE_DIR` and
//! `SA12_PARITY_MANIFEST` are set, against the sample databases and the values an independent
//! prototype decoded from them.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use auden_import::sa12::{self, Book, Decimal, Sa12Error, Value};
use chrono::NaiveDate;

const PAGE: usize = 4096;
const PEOPLE: u32 = 700;
/// Where a row ends when it is placed last on a page, inside the bytes the engine overwrites.
const ROW_END: usize = 4090;

fn page(number: u32, table: u32, rows: &[Vec<u8>]) -> Vec<u8> {
    let mut page = vec![0; PAGE];
    page[..4].copy_from_slice(&number.to_le_bytes());
    page[16] = 4;
    page[22..24].copy_from_slice(&u16::try_from(rows.len()).unwrap().to_le_bytes());
    page[24..28].copy_from_slice(&table.to_le_bytes());
    let mut end = ROW_END;
    for (slot, row) in rows.iter().enumerate() {
        end -= row.len();
        page[end..end + row.len()].copy_from_slice(row);
        let offset = u16::try_from(end - 28).unwrap();
        page[28 + 2 * slot..30 + 2 * slot].copy_from_slice(&offset.to_le_bytes());
    }
    // Move the tail into the header the way the engine does, then overwrite it.
    page.copy_within(4080..4082, 18);
    page.copy_within(4082..4092, 6);
    page[4080..4092].fill(0xEE);
    page
}

fn row(body: &[u8]) -> Vec<u8> {
    let mut row = u16::try_from(body.len() + 2)
        .unwrap()
        .to_le_bytes()
        .to_vec();
    row.extend_from_slice(body);
    row
}

fn table_row(id: u32, name: &str, rows: u64) -> Vec<u8> {
    let mut body = vec![0; 52];
    body[2..6].copy_from_slice(&id.to_le_bytes());
    body[8..16].copy_from_slice(&rows.to_le_bytes());
    body.push(u8::try_from(name.len()).unwrap());
    body.extend_from_slice(name.as_bytes());
    row(&body)
}

fn column_row(table: u32, id: u32, domain: u16, nullable: bool, name: &str) -> Vec<u8> {
    let mut body = vec![0; 36];
    body[2..6].copy_from_slice(&table.to_le_bytes());
    body[6..10].copy_from_slice(&id.to_le_bytes());
    body[10..12].copy_from_slice(&domain.to_le_bytes());
    body[12] = 1;
    body[13] = if nullable { b'Y' } else { b'N' };
    body.push(u8::try_from(name.len()).unwrap());
    body.extend_from_slice(name.as_bytes());
    row(&body)
}

/// A person with every column, and one whose nullable columns are all NULL.
fn people() -> Vec<Vec<u8>> {
    let mut full = vec![0, 0b1110_0000];
    full.extend_from_slice(&7_i32.to_le_bytes());
    full.extend_from_slice(&[4, 0xF9, 0xEC, 0xE5, 0xED]);
    full.extend_from_slice(&[2, 0xBF, 50, 12]);
    full.extend_from_slice(&1500_u32.to_le_bytes());
    let mut empty = vec![0, 0];
    empty.extend_from_slice(&8_i32.to_le_bytes());
    vec![row(&full), row(&empty)]
}

fn file_with(declared: u64, people: &[Vec<u8>]) -> Vec<u8> {
    let columns = [
        column_row(PEOPLE, 1, 2, false, "id"),
        column_row(PEOPLE, 2, 9, true, "name"),
        column_row(PEOPLE, 3, 3, true, "balance"),
        column_row(PEOPLE, 4, 6, true, "opened"),
    ];
    let tables = [
        table_row(1, "ISYSTAB", 3),
        table_row(2, "ISYSTABCOL", columns.len() as u64),
        table_row(PEOPLE, "t_people", declared),
    ];
    let mut file = vec![0; PAGE];
    file[20..24].copy_from_slice(&0xDA7A_BA5E_u32.to_le_bytes());
    file[26..28].copy_from_slice(&12_u16.to_le_bytes());
    file[28..32].copy_from_slice(&4_u32.to_le_bytes());
    file[168..172].copy_from_slice(&0x121_u32.to_le_bytes());
    file.extend(page(1, 1, &tables));
    file.extend(page(2, 2, &columns));
    file.extend(page(3, PEOPLE, people));
    file
}

#[test]
fn rows_are_read_by_column_name() {
    let book = sa12::parse(&file_with(2, &people())).unwrap();
    let rows: Vec<_> = book.table("t_people").unwrap().rows().collect();

    assert_eq!(rows[0].get("id"), Some(&Value::Integer(7)));
    assert_eq!(rows[0].get("name"), Some(&Value::Text("שלום".to_owned())));
    let balance = Decimal {
        units: 1250,
        places: 2,
    };
    assert_eq!(rows[0].get("balance"), Some(&Value::Decimal(balance)));
    let opened = NaiveDate::from_ymd_opt(1600, 3, 1)
        .unwrap()
        .and_hms_opt(1, 0, 0)
        .unwrap();
    assert_eq!(rows[0].get("opened"), Some(&Value::Date(opened)));
    assert_eq!(rows[1].get("id"), Some(&Value::Integer(8)));
    assert_eq!(rows[1].get("name"), None);
}

#[test]
fn a_table_that_comes_up_short_is_refused_with_its_page() {
    let error = sa12::parse(&file_with(3, &people())).unwrap_err();

    assert!(matches!(
        &error,
        Sa12Error::RowCount { table, page: 3, read: 2, declared: 3 } if table == "t_people"
    ));
}

/// A file with one person whose balance is stored as `encoded`.
fn file_with_balance(encoded: &[u8]) -> Vec<u8> {
    let mut body = vec![0, 0b0100_0000];
    body.extend_from_slice(&7_i32.to_le_bytes());
    body.extend_from_slice(encoded);
    file_with(1, &[row(&body)])
}

fn assert_balance(encoded: &[u8], units: i128, places: u32) {
    let book = sa12::parse(&file_with_balance(encoded)).unwrap();
    let row = book.table("t_people").unwrap().rows().next().unwrap();
    let balance = Decimal { units, places };
    assert_eq!(row.get("balance"), Some(&Value::Decimal(balance)));
}

#[test]
fn a_negative_whole_number_is_read() {
    assert_balance(&[1, 0x40, 50], -50, 0);
}

#[test]
fn a_negative_amount_with_agorot_is_read() {
    assert_balance(&[2, 0x3F, 34, 12], -1234, 2);
}

#[test]
fn a_negative_amount_in_hundreds_is_read() {
    assert_balance(&[1, 0x41, 5], -500, 0);
}

#[test]
fn a_positive_amount_with_agorot_is_read() {
    assert_balance(&[2, 0xBF, 34, 12], 1234, 2);
}

#[test]
fn a_digit_above_99_is_refused() {
    let error = sa12::parse(&file_with_balance(&[1, 0x3F, 100])).unwrap_err();

    assert!(matches!(error, Sa12Error::Row { page: 3, .. }));
}

#[test]
fn truncated_foreign_and_unknown_files_are_refused() {
    let file = file_with(2, &people());
    for length in [0, 100, PAGE, 3 * PAGE, file.len() - 1] {
        assert!(sa12::parse(&file[..length]).is_err(), "length {length}");
    }

    let mut unknown = file.clone();
    unknown[168] = 0x55;
    assert!(matches!(
        sa12::parse(&unknown),
        Err(Sa12Error::Unsupported(_))
    ));

    let mut scrambled = file;
    scrambled[PAGE..].fill(0x5A);
    assert!(matches!(
        sa12::parse(&scrambled),
        Err(Sa12Error::Catalog(_))
    ));
}

#[test]
fn damaged_bytes_never_panic() {
    let file = file_with(2, &people());
    for at in PAGE..file.len() {
        let mut damaged = file.clone();
        damaged[at] ^= 0xFF;
        // Either outcome is fine; reaching the next byte is the assertion.
        let _ = sa12::parse(&damaged);
    }
}

/// One sample database under `SA12_SAMPLE_DIR` and what the prototype decoded from it.
struct Sample {
    database: String,
    expected: PathBuf,
    rows: u64,
}

/// The manifest is kept outside the repository, next to the prototype output:
/// `{"samples": [{"database": "...", "expected": "...", "rows": 0}]}`, where `database` is
/// relative to the sample folder and `expected` to the manifest's folder.
fn read_manifest() -> Result<Vec<Sample>, String> {
    let path = env::var_os("SA12_PARITY_MANIFEST")
        .map(PathBuf::from)
        .ok_or("SA12_PARITY_MANIFEST is not set")?;
    let text = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let manifest: serde_json::Value =
        serde_json::from_slice(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    let folder = path.parent().unwrap_or(Path::new(""));
    let sample = |entry: &serde_json::Value| {
        Some(Sample {
            database: entry["database"].as_str()?.to_owned(),
            expected: folder.join(entry["expected"].as_str()?),
            rows: entry["rows"].as_u64()?,
        })
    };
    manifest["samples"]
        .as_array()
        .filter(|entries| !entries.is_empty())
        .and_then(|entries| entries.iter().map(sample).collect())
        .ok_or_else(|| format!("{}: malformed manifest", path.display()))
}

/// A value in the shape the prototype wrote it.
fn as_prototype(value: &Value) -> serde_json::Value {
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    match value {
        Value::Integer(number) => (*number).into(),
        Value::Text(text) => text.as_str().into(),
        Value::Binary(bytes) => hex(bytes).into(),
        Value::Raw(bytes) => hex(bytes).into(),
        Value::Date(date) => {
            let epoch = NaiveDate::from_ymd_opt(1600, 2, 29).unwrap();
            let minutes = (*date - epoch.and_hms_opt(0, 0, 0).unwrap()).num_minutes();
            serde_json::json!(["date", minutes])
        }
        Value::Decimal(decimal) => unreachable!("compared numerically: {decimal:?}"),
    }
}

/// The prototype kept the digits and the raw exponent byte: `["e40"]` is a negative whole
/// number, `"ebf"` is hundredths, and so on.
fn same_decimal(decimal: Decimal, expected: &serde_json::Value) -> bool {
    let digits = i128::from(expected[0].as_i64().unwrap());
    let tag = expected[1].as_str().unwrap();
    let units_at_scale = |power: i32| {
        if power >= 0 {
            (digits * 100_i128.pow(power.unsigned_abs()), 0)
        } else {
            (digits, 2 * power.unsigned_abs())
        }
    };
    let (units, places) = match tag {
        "zero81" => (0, 0),
        "e40" => (-digits, 0),
        _ => units_at_scale(i32::from_str_radix(&tag[1..], 16).unwrap() - 0xC0),
    };
    decimal == Decimal { units, places }
}

/// Returns the number of rows compared.
fn assert_parity(book: &Book, expected: &serde_json::Value, sample: &str) -> usize {
    let expected = expected.as_object().unwrap();
    let filled: Vec<_> = book
        .tables()
        .filter(|(_, table)| !table.is_empty())
        .map(|(name, _)| name)
        .collect();
    let mut listed: Vec<_> = expected.keys().map(String::as_str).collect();
    listed.sort_unstable();
    assert_eq!(filled, listed, "{sample}: tables with rows");

    let mut compared = 0;
    for (name, rows) in expected {
        let table = book.table(name).unwrap();
        let rows = rows.as_array().unwrap();
        assert_eq!(table.len(), rows.len(), "{sample}: {name}");
        for (row, expected) in table.rows().zip(rows) {
            let expected = expected.as_object().unwrap();
            assert_eq!(row.values().count(), expected.len(), "{sample}: {name}");
            for (column, value) in row.values() {
                let wanted = &expected[column];
                let same = match value {
                    Value::Decimal(decimal) => same_decimal(*decimal, wanted),
                    other => as_prototype(other) == *wanted,
                };
                assert!(same, "{sample}: {name}.{column}: {value:?} != {wanted}");
            }
            compared += 1;
        }
    }
    compared
}

/// Written to the stream itself, so the reason shows without `--nocapture`.
#[allow(clippy::explicit_write)] // `eprintln!` is captured by the test harness.
fn skip(reason: &str) {
    writeln!(io::stderr(), "SA12 parity not compared: {reason}").unwrap();
}

#[test]
fn samples_match_the_prototype_and_truncated_copies_are_refused() {
    let Some(folder) = env::var_os("SA12_SAMPLE_DIR").map(PathBuf::from) else {
        return skip("SA12_SAMPLE_DIR is not set");
    };
    let samples = match read_manifest() {
        Ok(samples) => samples,
        Err(reason) => return skip(&reason),
    };
    let scratch = tempfile::tempdir().unwrap();
    let copy = scratch.path().join("copy.db");

    for Sample {
        database,
        expected,
        rows,
    } in samples
    {
        fs::copy(folder.join(&database), &copy).unwrap();
        let book = sa12::read(&copy).unwrap_or_else(|error| panic!("{database}: {error}"));
        let expected = fs::read(expected).unwrap();
        let expected = serde_json::from_slice(&expected).unwrap();
        let compared = assert_parity(&book, &expected, &database);
        assert_eq!(compared as u64, rows, "{database}: rows compared");

        let whole = fs::read(&copy).unwrap();
        for length in [whole.len() - 1, whole.len() / 2, 2 * PAGE, 10] {
            assert!(
                sa12::parse(&whole[..length]).is_err(),
                "{database} cut to {length} bytes was accepted"
            );
        }
    }
}
