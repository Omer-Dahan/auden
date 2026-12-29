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
