//! A synthetic export: one invoice, one receipt, two journal entries and three accounts.

use std::fs;

use auden_core::account::{Account, AccountType, Side};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::{DocumentKind, DocumentLine};
use auden_core::import::{
    History, ImportBatch, ImportCustomerAccount, ImportDocument, ImportOpening, ImportReceipt, Row,
    Severity,
};
use auden_core::item::Item;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::receipt::{Payment, PaymentMethod};
use auden_import::uniform::{Reading, UniformError, read};
use chrono::NaiveDate;

const VAT_NUMBER: &str = "514000009";
const PRIMARY_ID: &str = "000000000012345";
const CUSTOMER: &str = "לקוח א";

#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Iso,
    Cp862,
    Utf8,
}

fn record(length: usize, code: &str, fields: &[(usize, &str)]) -> String {
    let mut chars = vec![' '; length];
    for (start, value) in [(1, code)].iter().chain(fields) {
        for (offset, c) in value.chars().enumerate() {
            chars[start - 1 + offset] = c;
        }
    }
    chars.into_iter().collect()
}

fn amount(agorot: i64) -> String {
    let sign = if agorot < 0 { '-' } else { '+' };
    format!("{sign}{:014}", agorot.abs())
}

fn account(key: &str, name: &str, tax: &str, sums: [i64; 3]) -> String {
    let [opening, debit, credit] = sums.map(amount);
    record(
        376,
        "B110",
        &[
            (23, key),
            (38, name),
            (278, &opening),
            (293, &debit),
            (308, &credit),
            (327, tax),
        ],
    )
}

fn movement(transaction: &str, account: &str, side: &str, agorot: i64, doc: &str) -> String {
    let reference = if doc == "305" { "7" } else { "3" };
    record(
        317,
        "B100",
        &[
            (23, transaction),
            (61, reference),
            (81, doc),
            (107, "מכירה"),
            (157, "20260205"),
            (173, account),
            (203, side),
            (207, &amount(agorot)),
        ],
    )
}

fn document(kind: &str, number: &str, net: i64, vat: i64, total: i64) -> String {
    record(
        444,
        "C100",
        &[
            (23, kind),
            (26, number),
            (46, "20260205"),
            (318, &amount(net)),
            (333, &amount(vat)),
            (348, &amount(total)),
            (375, "1100"),
            (401, "20260205"),
        ],
    )
}

fn data_records() -> Vec<String> {
    vec![
        account("1100", CUSTOMER, "514000009", [5_000, 11_800, 11_800]),
        account("2400", "מע\"מ", "", [0, 0, 1_800]),
        account("8000", "הכנסות", "", [-5_000, 11_800, 10_000]),
        record(298, "M100", &[(63, "5"), (83, "שעת עבודה"), (173, "שעה")]),
        document("305", "7", 10_000, 1_800, 11_800),
        record(
            339,
            "D110",
            &[
                (23, "305"),
                (26, "7"),
                (46, "1"),
                (74, "5"),
                (94, "שעת עבודה"),
                (224, "+0000000000020000"),
                (241, &amount(5_000)),
                (271, &amount(10_000)),
                (286, "1800"),
            ],
        ),
        document("400", "3", 0, 0, 11_800),
        record(
            222,
            "D120",
            &[
                (23, "400"),
                (26, "3"),
                (46, "1"),
                (50, "1"),
                (104, &amount(11_800)),
            ],
        ),
        movement("1", "1100", "1", 11_800, "305"),
        movement("1", "8000", "2", 10_000, "305"),
        movement("1", "2400", "2", 1_800, "305"),
        movement("2", "8000", "1", 11_800, "400"),
        movement("2", "1100", "2", 11_800, "400"),
    ]
}

/// The two files of a consistent export around the given data records.
fn files(mut body: Vec<String>, charset: &str) -> (Vec<String>, Vec<String>) {
    let total = body.len() + 2;
    let total_text = format!("{total:015}");
    let mut ini = vec![record(
        466,
        "A000",
        &[
            (10, &total_text),
            (25, VAT_NUMBER),
            (34, PRIMARY_ID),
            (49, "&OF1.31&"),
            (215, "בנייה"),
            (363, "2026"),
            (395, charset),
        ],
    )];
    for code in ["C100", "D110", "D120", "B100", "B110", "M100"] {
        let count = body.iter().filter(|line| line.starts_with(code)).count();
        ini.push(record(19, code, &[(5, &format!("{count:015}"))]));
    }
    let frame = [(14, VAT_NUMBER), (23, PRIMARY_ID), (38, "&OF1.31&")];
    body.insert(0, record(95, "A100", &frame));
    let mut closing = frame.to_vec();
    closing.push((46, &total_text));
    body.push(record(110, "Z900", &closing));
    for (index, line) in body.iter_mut().enumerate() {
        let mut chars: Vec<char> = line.chars().collect();
        let number: Vec<char> = format!("{:09}", index + 1).chars().collect();
        chars.splice(4..13, number);
        if index > 0 && index < total - 1 {
            chars.splice(13..22, VAT_NUMBER.chars());
        }
        *line = chars.into_iter().collect();
    }
    (ini, body)
}

fn encode(lines: &[String], encoding: Encoding) -> Vec<u8> {
    let text: String = lines.iter().map(|line| format!("{line}\r\n")).collect();
    if encoding == Encoding::Utf8 {
        return text.into_bytes();
    }
    let first_letter = if encoding == Encoding::Iso {
        0xE0
    } else {
        0x80
    };
    text.chars()
        .map(|c| match c {
            'א'..='ת' => first_letter + (u32::from(c) - u32::from('א')) as u8,
            _ => u8::try_from(c).unwrap(),
        })
        .collect()
}

fn read_bytes(ini: &[u8], data: &[u8]) -> Result<Reading, UniformError> {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("INI.TXT"), ini).unwrap();
    fs::write(folder.path().join("BKMVDATA.TXT"), data).unwrap();
    read(folder.path())
}

fn read_files(ini: &[String], data: &[String], encoding: Encoding) -> Reading {
    read_bytes(&encode(ini, encoding), &encode(data, encoding)).unwrap()
}

fn blocking(reading: &Reading) -> usize {
    let of_batch = reading.batch.validate();
    reading
        .issues
        .iter()
        .chain(&of_batch)
        .filter(|issue| issue.severity == Severity::Blocking)
        .count()
}

fn row<T>(key: &str, value: T) -> Row<T> {
    Row {
        key: key.to_owned(),
        value,
    }
}

fn expected() -> ImportBatch {
    let date = NaiveDate::from_ymd_opt(2026, 2, 5).unwrap();
    let card = |key: &str, code, name: &str, kind: AccountType| {
        row(
            key,
            Account {
                code,
                name: name.to_owned(),
                side: kind.normal_side(),
                kind,
                sort_code: None,
                vat_code: None,
                report_section: String::new(),
            },
        )
    };
    let opening = |key: &str, account, side| {
        row(
            key,
            ImportOpening {
                year: 2026,
                account,
                side,
                amount: 5_000,
            },
        )
    };
    let line = |account, side, amount| JournalLine {
        account,
        side,
        amount,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    let entry = |key: &str, number, reference: &str, lines| {
        row(
            key,
            JournalEntry {
                date,
                reference: reference.to_owned(),
                number,
                description: "מכירה".to_owned(),
                status: EntryStatus::Open,
                lines,
            },
        )
    };
    ImportBatch {
        accounts: vec![
            card("1100", 1100, CUSTOMER, AccountType::Asset),
            card("2400", 2400, "מע\"מ", AccountType::Liability),
            card("8000", 8000, "הכנסות", AccountType::Liability),
        ],
        customers: vec![row(
            "1100",
            Customer {
                name: CUSTOMER.to_owned(),
                kind: CardKind::Customer,
                tax_id: Some(TaxId::from_source(VAT_NUMBER).unwrap()),
                address: String::new(),
                city: String::new(),
                contact: String::new(),
                phone: String::new(),
                email: String::new(),
                payment_days: 0,
                withholding: WithholdingRate::default(),
                active: true,
                vat_dealer: None,
            },
        )],
        customer_accounts: vec![row(
            "1100",
            ImportCustomerAccount {
                customer: "1100".to_owned(),
                account: 1100,
            },
        )],
        items: vec![row(
            "5",
            Item {
                number: 5,
                name: "שעת עבודה".to_owned(),
                part_number: String::new(),
                unit: "שעה".to_owned(),
                cost: 0,
                price: 0,
                vat_code: None,
                group: None,
                active: true,
            },
        )],
        openings: vec![
            opening("2026:1100", 1100, Side::Debit),
            opening("2026:8000", 8000, Side::Credit),
        ],
        entries: vec![
            entry(
                "2026:1",
                1,
                "7",
                vec![
                    line(1100, Side::Debit, 11_800),
                    line(8000, Side::Credit, 10_000),
                    line(2400, Side::Credit, 1_800),
                ],
            ),
            entry(
                "2026:2",
                2,
                "3",
                vec![
                    line(8000, Side::Debit, 11_800),
                    line(1100, Side::Credit, 11_800),
                ],
            ),
        ],
        documents: vec![row(
            "305:7",
            ImportDocument {
                kind: DocumentKind::TaxInvoice,
                number: 7,
                date,
                due: None,
                customer: "1100".to_owned(),
                notes: String::new(),
                lines: vec![DocumentLine {
                    item: Some(5),
                    description: "שעת עבודה".to_owned(),
                    quantity: 2_000,
                    unit_price: 5_000,
                    sort_code: None,
                    project: None,
                }],
                total: 11_800,
                history: Some(History {
                    reference: "7".to_owned(),
                    number: 1,
                    vat_rate: 1_800,
                    vat: 1_800,
                }),
            },
        )],
        receipts: vec![row(
            "400:3",
            ImportReceipt {
                number: 3,
                date,
                customer: "1100".to_owned(),
                notes: String::new(),
                payments: vec![Payment {
                    method: PaymentMethod::Cash,
                    amount: 11_800,
                }],
            },
        )],
        ..ImportBatch::default()
    }
}

#[test]
fn every_encoding_reads_into_the_expected_batch() {
    for (encoding, code) in [
        (Encoding::Iso, "1"),
        (Encoding::Cp862, "2"),
        (Encoding::Utf8, "1"),
    ] {
        let (ini, data) = files(data_records(), code);
        let reading = read_files(&ini, &data, encoding);
        assert_eq!(blocking(&reading), 0, "{:?}", reading.issues);
        assert_eq!(reading.batch.source.system, "uniform-514000009");
        let batch = ImportBatch {
            source: Default::default(),
            ..reading.batch
        };
        assert_eq!(batch, expected());
    }
}

#[test]
fn one_agora_changed_in_any_amount_blocks() {
    let (ini, data) = files(data_records(), "1");
    let mut changed = 0;
    for (index, line) in data.iter().enumerate() {
        for value in [11_800, 10_000, 5_000, 1_800] {
            for (at, _) in line.match_indices(&amount(value)) {
                let mut other = data.clone();
                // The amounts are ASCII, but the text before them need not be.
                let start = line[..at].chars().count();
                let mut chars: Vec<char> = line.chars().collect();
                chars.splice(start..start + 15, amount(value + 1).chars());
                other[index] = chars.into_iter().collect();
                let reading = read_files(&ini, &other, Encoding::Iso);
                assert!(blocking(&reading) > 0, "record {index}: {value}");
                changed += 1;
            }
        }
    }
    assert!(changed > 15);
}

#[test]
fn any_deleted_record_is_detected() {
    let (ini, data) = files(data_records(), "1");
    for index in 0..data.len() {
        let mut other = data.clone();
        other.remove(index);
        let result = read_bytes(&encode(&ini, Encoding::Iso), &encode(&other, Encoding::Iso));
        match result {
            Ok(reading) => assert!(blocking(&reading) > 0, "record {index}"),
            Err(err) => assert!(matches!(err, UniformError::NotUniform(_)), "{err}"),
        }
    }
}

#[test]
fn unknown_record_type_blocks() {
    let mut body = data_records();
    body.push(record(100, "X999", &[]));
    let (ini, data) = files(body, "1");
    let reading = read_files(&ini, &data, Encoding::Iso);
    assert!(
        reading
            .issues
            .iter()
            .any(|i| i.key.starts_with("X999") && i.severity == Severity::Blocking)
    );
}

#[test]
fn truncated_and_foreign_files_are_refused_in_hebrew() {
    let (ini, data) = files(data_records(), "1");
    let ini = encode(&ini, Encoding::Iso);
    let data = encode(&data, Encoding::Iso);
    for length in [0, 50, data.len() / 2, data.len() - 40] {
        let err = read_bytes(&ini, &data[..length]).unwrap_err();
        assert!(err.to_string().chars().any(|c| ('א'..='ת').contains(&c)));
    }
    assert!(read_bytes(&ini[..200], &data).is_err());
    assert!(read_bytes(b"name,amount\n", &data).is_err());
    assert!(read_bytes(&ini, &[0xC1; 200]).is_err());
}
