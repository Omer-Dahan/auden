//! `auden import` over a synthetic legacy database file, run through the built binary.

use std::fs;
use std::process::{Command, Output};

use chrono::NaiveDate;
use tempfile::TempDir;

const PAGE: usize = 4096;
const ROW_END: usize = 4090;

/// A stored value. Decimals carry two places.
#[derive(Clone, Copy)]
enum Cell {
    Int(i32),
    Dec(i64),
    Text(&'static str),
    /// First of May of the year.
    Day(i32),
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
                let date = NaiveDate::from_ymd_opt(day, 5, 1).unwrap();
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

fn build(tables: &[Data]) -> Vec<u8> {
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
    file
}

const CLIENT: &str = "SecretClient";
const DESCRIPTION: &str = "SecretCard";
const BUSINESS: &str = "SecretFirm";

fn card(id: i32, range: i32) -> Vec<(&'static str, Cell)> {
    vec![
        ("cust_id", Int(id)),
        ("cust_lname", Text(CLIENT)),
        ("cartis_code_id", Int(range)),
    ]
}

/// A ledger row. The amount is in agorot and goes to the column of its side.
fn acc(id: i32, side: i32, account: i32, amount: i64, year: i32) -> Vec<(&'static str, Cell)> {
    let (debit, credit) = if side == 1 { (amount, 0) } else { (0, amount) };
    vec![
        ("record_id", Int(id)),
        ("year", Int(year)),
        ("month", Int(5)),
        ("line", Int(id)),
        ("acc_code", Int(side)),
        ("asmchta_date", Day(year)),
        ("cust_id", Int(account)),
        ("schum_hova", Dec(debit)),
        ("schum_zchut", Dec(credit)),
        ("pratim", Text(DESCRIPTION)),
    ]
}

fn legacy_file() -> Vec<u8> {
    build(&[
        Data {
            name: "t_acc",
            rows: vec![
                acc(1, 1, 1001, 11_700, 2018),
                acc(2, 2, 4000, 11_700, 2018),
                acc(3, 1, 1001, 500, 2023),
                acc(4, 2, 4000, 500, 2023),
            ],
        },
        Data {
            name: "t_customers",
            rows: vec![card(1001, 1), card(4000, 40), card(4100, 42)],
        },
        Data {
            name: "t_sort_code",
            rows: vec![vec![
                ("sort_code", Int(100)),
                ("sort_code_name", Text(DESCRIPTION)),
                ("mam_code", Int(2)),
                ("mam_rate", Dec(10_000)),
                ("dec4", Dec(1700)),
            ]],
        },
        Data {
            name: "t_mamcode",
            rows: vec![vec![("mam_code", Int(2))]],
        },
        Data {
            name: "t_params",
            rows: vec![vec![
                ("comp_id", Int(18)),
                ("comp_name", Text(BUSINESS)),
                ("comp_street", Text("Herzl 1")),
                ("comp_city", Text("Haifa")),
            ]],
        },
        Data {
            name: "t_empty",
            rows: Vec::new(),
        },
    ])
}

fn run(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_auden"))
        .arg("--db")
        .arg(dir.path().join("auden.db"))
        .args(args)
        .current_dir(dir.path())
        .output()
        .unwrap()
}

fn ok(dir: &TempDir, args: &[&str]) -> String {
    let output = run(dir, args);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}\n{stdout}{stderr}");
    stdout
}

fn refused(dir: &TempDir, args: &[&str]) -> String {
    let output = run(dir, args);
    assert!(!output.status.success(), "{args:?}");
    String::from_utf8(output.stderr).unwrap()
}

fn assert_lines(text: &str, lines: &[&str]) {
    for line in lines {
        assert!(text.lines().any(|found| found == *line), "{line}\n{text}");
    }
    for secret in [CLIENT, DESCRIPTION, BUSINESS] {
        assert!(!text.contains(secret), "{text}");
    }
}

fn plan(preview: &str) -> String {
    preview
        .lines()
        .find_map(|line| line.strip_prefix("תוכנית: "))
        .unwrap()
        .to_owned()
}

#[test]
fn a_legacy_file_is_scanned_and_previewed_without_names() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("book.db"), legacy_file()).unwrap();

    let scan = ok(&dir, &["import", "scan", "book.db"]);
    assert_lines(
        &scan,
        &[
            "טבלאות עסקיות: 6",
            "t_acc: 4",
            "t_customers: 3",
            "2018: 2",
            "2023: 2",
            "פקודות יומן: 2",
            "סה\"כ חובה: 122.00",
            "סה\"כ זכות: 122.00",
            "חשבונות עם תנועה: 2",
        ],
    );
    assert!(!scan.contains("t_empty"));
    assert!(!dir.path().join("auden.db").exists());

    let preview = ok(&dir, &["import", "preview", "book.db"]);
    assert_lines(
        &preview,
        &["פקודות יומן | 2 | 2 | 0 | 0", "סה\"כ תנועות יומן: 122.00"],
    );
    let some = ok(
        &dir,
        &[
            "import",
            "preview",
            "book.db",
            "--years",
            "2019-2023",
            "--into",
            "new",
        ],
    );
    assert_lines(
        &some,
        &["פקודות יומן | 1 | 1 | 0 | 0", "סה\"כ תנועות יומן: 5.00"],
    );
    assert_ne!(plan(&preview), plan(&some));
    assert_eq!(ok(&dir, &["business", "list"]).trim(), "אין עסקים ברשימה");

    let none = refused(&dir, &["import", "preview", "book.db", "--years", "2001"]);
    assert!(none.contains("2018, 2023"), "{none}");
}

/// Previews the synthetic file with `args` and returns the plan number.
fn planned(dir: &TempDir, args: &[&str]) -> String {
    fs::write(dir.path().join("book.db"), legacy_file()).unwrap();
    let mut command = vec!["import", "preview", "book.db"];
    command.extend(args);
    plan(&ok(dir, &command))
}

const NUMBER: &str = "000000018";

#[test]
fn a_legacy_plan_runs_into_a_new_business_with_the_source_totals() {
    let dir = tempfile::tempdir().unwrap();
    let token = planned(&dir, &[]);

    let run = ok(&dir, &["import", "run", &token]);
    assert_lines(
        &run,
        &[
            "פקודות יומן | 2 | 2 | 0 | 0",
            "סה\"כ תנועות יומן: 122.00",
            "מקור | 122.00 | 122.00",
            "ספר | 122.00 | 122.00",
            "סה\"כ התנועות תואם למקור",
        ],
    );
    assert!(run.contains("מקור ניסיוני"), "{run}");
    let businesses = ok(&dir, &["business", "list"]);
    for part in [NUMBER, BUSINESS] {
        assert!(businesses.contains(part), "{businesses}");
    }
    let book = ["--book", NUMBER, "import"];
    let list = ok(&dir, &[&book[..], &["list"]].concat());
    assert!(list.contains("sa12-18"), "{list}");
    let shown = ok(&dir, &[&book[..], &["show", "1"]].concat());
    assert!(shown.contains("מקור ניסיוני"), "{shown}");
}

#[test]
fn a_later_start_year_gets_openings_that_sum_to_zero() {
    let dir = tempfile::tempdir().unwrap();
    let token = planned(&dir, &["--years", "2023"]);

    let run = ok(&dir, &["import", "run", &token]);
    assert_lines(
        &run,
        &[
            "יתרות פתיחה | 2 | 2 | 0 | 0",
            "סה\"כ יתרות פתיחה: חובה 117.00, זכות 117.00",
            "מקור | 5.00 | 5.00",
            "ספר | 5.00 | 5.00",
            "כל 3 החשבונות תואמים למקור",
        ],
    );
}

#[test]
fn a_failure_mid_run_leaves_no_business() {
    let dir = tempfile::tempdir().unwrap();
    let token = planned(&dir, &[]);
    // The business is registered, and then its book cannot be created.
    fs::write(dir.path().join("books"), "").unwrap();

    refused(&dir, &["import", "run", &token]);
    assert_eq!(ok(&dir, &["business", "list"]).trim(), "אין עסקים ברשימה");
}

#[test]
fn undo_removes_the_business_and_its_entries() {
    let dir = tempfile::tempdir().unwrap();
    let token = planned(&dir, &[]);
    ok(&dir, &["import", "run", &token]);

    ok(&dir, &["--book", NUMBER, "import", "undo", "1"]);
    assert_eq!(ok(&dir, &["business", "list"]).trim(), "אין עסקים ברשימה");
    let book = dir.path().join("books").join(format!("{NUMBER}.auden.db"));
    assert!(!book.exists());
}

#[test]
fn a_legacy_preview_into_the_current_business_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("book.db"), legacy_file()).unwrap();

    let message = refused(&dir, &["import", "preview", "book.db", "--into", "current"]);
    assert!(message.contains("רק לעסק חדש"), "{message}");
}

#[test]
fn foreign_files_are_refused_in_hebrew() {
    let dir = tempfile::tempdir().unwrap();
    let random: Vec<u8> = (0..8192_u32).map(|at| (at * 31 % 251) as u8).collect();
    fs::write(dir.path().join("random.bin"), random).unwrap();
    let mut server = vec![0; 8192];
    server[..2].copy_from_slice(&[0x01, 0x0F]);
    fs::write(dir.path().join("server.mdf"), server).unwrap();

    let message = refused(&dir, &["import", "scan", "random.bin"]);
    assert!(message.contains("אינו מקור נתמך"), "{message}");
    for command in ["scan", "preview"] {
        let message = refused(&dir, &["import", command, "server.mdf"]);
        assert!(message.contains("SQL Server"), "{message}");
    }
}
