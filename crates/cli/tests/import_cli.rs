//! `auden import` over a synthetic uniform export, run through the built binary.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

const NUMBER: &str = "514000009";
const PRIMARY_ID: &str = "000000000012345";
const CUSTOMER: &str = "לקוח סודי";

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

fn movement(account: &str, side: &str, agorot: i64) -> String {
    record(
        317,
        "B100",
        &[
            (23, "1"),
            (61, "7"),
            (81, "305"),
            (107, "מכירה"),
            (157, "20260205"),
            (173, account),
            (203, side),
            (207, &amount(agorot)),
        ],
    )
}

/// One invoice with its journal entry, and three accounts with opening balances.
fn data_records() -> Vec<String> {
    vec![
        account("1100", CUSTOMER, NUMBER, [5_000, 11_800, 0]),
        account("2400", "מע\"מ", "", [0, 0, 1_800]),
        account("8000", "הכנסות", "", [-5_000, 0, 10_000]),
        record(298, "M100", &[(63, "5"), (83, "שעת עבודה"), (173, "שעה")]),
        record(
            444,
            "C100",
            &[
                (23, "305"),
                (26, "7"),
                (46, "20260205"),
                (318, &amount(10_000)),
                (333, &amount(1_800)),
                (348, &amount(11_800)),
                (375, "1100"),
                (401, "20260205"),
            ],
        ),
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
        movement("1100", "1", 11_800),
        movement("8000", "2", 10_000),
        movement("2400", "2", 1_800),
    ]
}

fn write_export(folder: &Path) {
    let mut body = data_records();
    let total = format!("{:015}", body.len() + 2);
    let mut ini = vec![record(
        466,
        "A000",
        &[
            (10, &total),
            (25, NUMBER),
            (34, PRIMARY_ID),
            (49, "&OF1.31&"),
            (215, "בנייה"),
            (363, "2026"),
            (395, "1"),
        ],
    )];
    for code in ["C100", "D110", "D120", "B100", "B110", "M100"] {
        let count = body.iter().filter(|line| line.starts_with(code)).count();
        ini.push(record(19, code, &[(5, &format!("{count:015}"))]));
    }
    let frame = [(14, NUMBER), (23, PRIMARY_ID), (38, "&OF1.31&")];
    body.insert(0, record(95, "A100", &frame));
    let mut closing = frame.to_vec();
    closing.push((46, &total));
    body.push(record(110, "Z900", &closing));
    for (index, line) in body.iter_mut().enumerate() {
        let mut chars: Vec<char> = line.chars().collect();
        let number = format!("{:09}", index + 1);
        chars.splice(4..13, number.chars());
        chars.splice(13..22, NUMBER.chars());
        *line = chars.into_iter().collect();
    }
    fs::create_dir_all(folder).unwrap();
    for (name, lines) in [("INI.TXT", ini), ("BKMVDATA.TXT", body)] {
        fs::write(folder.join(name), lines.join("\r\n") + "\r\n").unwrap();
    }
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

fn plan(preview: &str) -> String {
    preview
        .lines()
        .find_map(|line| line.strip_prefix("תוכנית: "))
        .unwrap()
        .to_owned()
}

#[test]
fn previews_imports_checks_the_balance_and_adds_nothing_twice() {
    let dir = tempfile::tempdir().unwrap();
    write_export(&dir.path().join("export"));

    let scan = ok(&dir, &["import", "scan", "export"]);
    assert!(scan.contains(NUMBER) && scan.contains("2026") && scan.contains("B100: 3"));
    assert!(!scan.contains(CUSTOMER));

    let preview = ok(&dir, &["import", "preview", "export", "--into", "new"]);
    assert!(preview.contains("חשבונות | 3 | 3 | 0 | 0"), "{preview}");
    assert!(!preview.contains(CUSTOMER));
    assert_eq!(ok(&dir, &["business", "list"]).trim(), "אין עסקים ברשימה");

    let unknown = "0".repeat(32);
    assert!(refused(&dir, &["import", "run", &unknown]).contains("אין תוכנית ייבוא"));
    assert!(refused(&dir, &["import", "run", "../auden.db"]).contains("אין תוכנית ייבוא"));

    let report = ok(&dir, &["import", "run", &plan(&preview)]);
    for line in [
        "1100 | 168.00 | 168.00 | כן",
        "2400 | -18.00 | -18.00 | כן",
        "8000 | -150.00 | -150.00 | כן",
        "כל 3 החשבונות תואמים למקור",
        "מסמכים | 1 | 1 | 0 | 0",
        "לא נדחו שורות",
    ] {
        assert!(report.contains(line), "{line}\n{report}");
    }

    let book = ["--book", NUMBER];
    let again = ok(
        &dir,
        &[&book[..], &["import", "preview", "export"]].concat(),
    );
    let second = ok(&dir, &["import", "run", &plan(&again)]);
    for line in [
        "חשבונות | 3 | 0 | 3 | 0",
        "פקודות יומן | 1 | 0 | 1 | 0",
        "מסמכים | 1 | 0 | 1 | 0",
        "כל 3 החשבונות תואמים למקור",
    ] {
        assert!(second.contains(line), "{line}\n{second}");
    }

    let list = ok(&dir, &[&book[..], &["import", "list"]].concat());
    assert!(list.lines().nth(1).unwrap().ends_with("נוספו 0"), "{list}");
    let shown = ok(&dir, &[&book[..], &["import", "show", "1"]].concat());
    assert!(shown.contains("טביעת אצבע") && shown.contains("תואמים למקור"));
    ok(&dir, &[&book[..], &["import", "undo", "2"]].concat());
    ok(&dir, &[&book[..], &["import", "undo", "1"]].concat());
}
