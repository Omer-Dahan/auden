use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

const BOOK: &str = "514000009";

fn auden(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_auden"))
        .arg("--db")
        .arg(dir.join("auden.db"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn settings_commands_reach_the_lists() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    auden(
        path,
        &[
            "business",
            "add",
            "--name",
            "בנייה",
            "--number",
            BOOK,
            "--type",
            "חברה",
        ],
    );
    let settings = |args: &[&str]| {
        let mut full = vec!["--book", BOOK, "settings"];
        full.extend_from_slice(args);
        auden(path, &full)
    };

    settings(&["code", "add", "vat-code", "1", "רגיל"]);
    settings(&["code", "update", "vat-code", "1", "מלא"]);
    assert!(settings(&["code", "list", "vat-code"]).contains("1 | מלא"));

    settings(&[
        "sort-code",
        "add",
        "--code",
        "7",
        "--name",
        "א",
        "--class",
        "חייבות",
    ]);
    settings(&[
        "sort-code",
        "update",
        "--code",
        "7",
        "--name",
        "ב",
        "--class",
        "חייבות",
    ]);
    assert!(settings(&["sort-code", "list"]).contains("7 | ב"));

    assert!(settings(&["doctype", "list"]).contains("invoice"));
    assert!(settings(&["print", "set", "copies=2"]).contains(": 2"));
    settings(&["israel-invoices", "set", "client-id=abc"]);
    settings(&["israel-invoices", "reset"]);
    assert!(!settings(&["israel-invoices", "show"]).contains("abc"));
}

#[test]
fn home_commands_save_a_preset_with_changes_and_refuse_unknown_ids() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    auden(
        path,
        &[
            "business",
            "add",
            "--name",
            "בנייה",
            "--number",
            BOOK,
            "--type",
            "חברה",
        ],
    );
    let home = |args: &[&str]| {
        let mut full = vec!["--book", BOOK, "settings", "home"];
        full.extend_from_slice(args);
        auden(path, &full)
    };

    assert!(home(&["show"]).contains("1 | open_collect | on"));
    let saved = home(&[
        "set",
        "--preset",
        "accountant",
        "--card",
        "cheques_due:on:1",
        "--action",
        "reports:off",
    ]);
    assert!(saved.contains("1 | cheques_due | on"));
    assert!(saved.contains("3 | reports | off"));

    for (value, message) in [
        ("nothing:on", "כרטיס לא מוכר: nothing"),
        ("overdue:maybe", "ערך לא תקין: overdue:maybe"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_auden"))
            .arg("--db")
            .arg(path.join("auden.db"))
            .args(["--book", BOOK, "settings", "home", "set"])
            .args(["--card", "overdue:on", "--card", value])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "{error}");
    }
    assert_eq!(home(&["show"]), saved);
}
