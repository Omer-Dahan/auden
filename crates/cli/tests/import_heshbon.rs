//! `auden import` over a synthetic חשבשבת export folder, run through the built binary.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::report::Period;
use auden_store::BusinessDb;
use chrono::NaiveDate;
use tempfile::TempDir;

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

/// CP862 bytes of ASCII and Hebrew letters.
fn cp862(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match u32::from(c) {
            code @ 0x05D0..=0x05EA => u8::try_from(code - 0x05D0 + 0x80).unwrap(),
            code => u8::try_from(code).unwrap(),
        })
        .collect()
}

fn movements(detailed: bool) -> String {
    let nines = "9".repeat(12);
    if detailed {
        let movement = |debit: &str, credit: &str, amount: &str| {
            record(
                180,
                &[
                    (9, "050225"),
                    (20, "050225"),
                    (29, "מכירה"),
                    (51, debit),
                    (67, credit),
                    (83, amount),
                    (107, amount),
                ],
            )
        };
        let slots: Vec<_> = (0..8).map(|i| (83 + 12 * i, nines.as_str())).collect();
        record(180, &[(1, "0")])
            + &movement("1001", "4000", "+00000010000")
            + &movement("4000", "1001", "+00000001750")
            + &record(180, &slots)
    } else {
        let movement = |debit: &str, credit: &str, amount: &str| {
            record(
                90,
                &[
                    (1, debit),
                    (9, credit),
                    (22, "050225"),
                    (39, amount),
                    (54, "מכירה"),
                ],
            )
        };
        record(90, &[(1, "0")])
            + &movement("1001", "4000", "10000")
            + &movement("4000", "1001", "1750")
            + &record(90, &[(39, &nines), (76, &nines)])
    }
}

fn export(detailed: bool) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    let cards = record(49, &[(1, "1001"), (9, "קופה סודית")])
        + &record(49, &[(1, "4000"), (9, "הכנסות סודיות")]);
    let mut parameters = vec!["0 0"; 37];
    parameters[0] = "49";
    parameters[1] = "1 8";
    parameters[2] = "9 38";
    parameters[3] = "39 47";
    for (name, bytes) in [
        ("movein.dat", cp862(&movements(detailed))),
        ("heshin.dat", cp862(&cards)),
        ("heshin.prm", parameters.join("\r\n").into_bytes()),
    ] {
        fs::write(folder.path().join(name), bytes).unwrap();
    }
    folder
}

fn auden(data: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_auden"))
        .arg("--db")
        .arg(data.join("auden.db"))
        .args(args)
        .output()
        .unwrap()
}

fn out(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn err(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn preview(data: &Path, folder: &Path) -> Output {
    let folder = folder.to_str().unwrap();
    let args = [
        "import",
        "preview",
        folder,
        "--into",
        "new",
        "--number",
        "000000018",
        "--name",
        "עסק",
    ];
    auden(data, &args)
}

#[test]
fn both_layouts_are_scanned_and_previewed_without_the_trailer_or_names() {
    for (detailed, layout) in [(false, "קצר"), (true, "מפורט")] {
        let (data, folder) = (tempfile::tempdir().unwrap(), export(detailed));
        let scan = auden(
            data.path(),
            &["import", "scan", folder.path().to_str().unwrap()],
        );
        assert!(scan.status.success(), "{}", err(&scan));
        let plan = preview(data.path(), folder.path());
        assert!(plan.status.success(), "{}{}", out(&plan), err(&plan));
        for text in [out(&scan), out(&plan)] {
            for expected in [
                format!("תנועות במבנה {layout}"),
                "קידוד: CP862".to_owned(),
                "כרטיסים: 2".to_owned(),
                // The trailer record is not a movement.
                "תנועות: 2\n".to_owned(),
                "2025: 2".to_owned(),
                "סה\"כ חובה: 117.50".to_owned(),
                "סה\"כ זכות: 117.50".to_owned(),
            ] {
                assert!(text.contains(&expected), "{expected}: {text}");
            }
            assert!(!text.contains("סודי"), "{text}");
        }
        let text = out(&plan);
        let token = text
            .lines()
            .find_map(|line| line.strip_prefix("תוכנית: "))
            .unwrap();
        // Preview writes no book, and the same folder gives the same plan.
        assert!(out(&preview(data.path(), folder.path())).contains(token));
    }
}

const NUMBER: &str = "000000018";

fn planned(data: &Path, folder: &Path) -> String {
    let plan = preview(data, folder);
    assert!(plan.status.success(), "{}{}", out(&plan), err(&plan));
    out(&plan)
        .lines()
        .find_map(|line| line.strip_prefix("תוכנית: "))
        .unwrap()
        .to_owned()
}

#[test]
fn a_run_creates_the_business_and_undo_takes_it_back() {
    let (data, folder) = (tempfile::tempdir().unwrap(), export(true));
    let token = planned(data.path(), folder.path());
    let run = auden(data.path(), &["import", "run", &token]);
    assert!(run.status.success(), "{}{}", out(&run), err(&run));
    let report = out(&run);
    for expected in [
        "2025 | 117.50 | 117.50 | 117.50 | 117.50",
        "סה\"כ התנועות תואם למקור",
        "כל 2 החשבונות תואמים למקור",
        "מקור ניסיוני",
    ] {
        assert!(report.contains(expected), "{expected}: {report}");
    }
    assert!(!report.contains("סודי"), "{report}");

    let number = BusinessNumber::parse(NUMBER, BusinessType::Licensed).unwrap();
    let db = BusinessDb::open(data.path().join("auden.db")).unwrap();
    assert_eq!(db.find_business(&number).unwrap().name, "עסק");
    let day = |month, day| NaiveDate::from_ymd_opt(2025, month, day).unwrap();
    let year = Period::new(day(1, 1), day(12, 31)).unwrap();
    let book = db.open_book(&number).unwrap();
    let totals = book.opened_trial_balance(year).unwrap().totals;
    assert_eq!((totals.debit, totals.credit), (11_750, 11_750));
    drop((book, db));

    for args in [["list", ""], ["show", "1"], ["undo", "1"]] {
        let mut full = vec!["--book", NUMBER, "import"];
        full.extend(args.into_iter().filter(|arg| !arg.is_empty()));
        let output = auden(data.path(), &full);
        assert!(output.status.success(), "{args:?}: {}", err(&output));
    }
    let db = BusinessDb::open(data.path().join("auden.db")).unwrap();
    assert!(db.list_businesses().unwrap().is_empty());
}

#[test]
fn a_failure_mid_run_leaves_no_business() {
    let (data, folder) = (tempfile::tempdir().unwrap(), export(false));
    let token = planned(data.path(), folder.path());
    // A book waiting where the new one goes, which fails at the first movement, after the
    // accounts were already written.
    let scratch = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(scratch.path().join("auden.db")).unwrap();
    let number = BusinessNumber::parse(NUMBER, BusinessType::Licensed).unwrap();
    db.add_business(&Business {
        number: number.clone(),
        name: "עסק".to_owned(),
        kind: BusinessType::Licensed,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Licensed.default_vat_status(),
    })
    .unwrap();
    drop(db.open_book(&number).unwrap());
    let made = db.book_path(&number).unwrap();
    rusqlite::Connection::open(&made)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER broken BEFORE INSERT ON journal_entry \
             BEGIN SELECT RAISE(ABORT, 'broken on purpose'); END",
        )
        .unwrap();
    let books = data.path().join("books");
    fs::create_dir_all(&books).unwrap();
    let target = books.join(made.file_name().unwrap());
    fs::copy(&made, &target).unwrap();

    let run = auden(data.path(), &["import", "run", &token]);
    assert!(!run.status.success(), "{}", out(&run));
    assert!(err(&run).contains("broken on purpose"), "{}", err(&run));
    let db = BusinessDb::open(data.path().join("auden.db")).unwrap();
    assert!(db.list_businesses().unwrap().is_empty());
    assert!(!target.exists());
}

#[test]
fn a_missing_parameter_file_is_refused() {
    let (data, folder) = (tempfile::tempdir().unwrap(), export(true));
    fs::remove_file(folder.path().join("heshin.prm")).unwrap();
    let scan = auden(
        data.path(),
        &["import", "scan", folder.path().to_str().unwrap()],
    );
    for output in [scan, preview(data.path(), folder.path())] {
        assert!(!output.status.success());
        assert!(err(&output).contains("HESHIN.PRM"), "{}", err(&output));
    }
}
