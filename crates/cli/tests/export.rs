use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

const BOOK: &str = "514000009";

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_auden"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn book() -> TempDir {
    let dir = TempDir::new().unwrap();
    let args = [
        "business",
        "add",
        "--name",
        "בנייה",
        "--number",
        BOOK,
        "--type",
        "חברה",
    ];
    assert!(run(dir.path(), &args).status.success());
    dir
}

fn export(dir: &Path, target: &str, extra: &[&str]) -> Output {
    let mut args = vec!["--book", BOOK, "export", "customers", "--csv", target];
    args.extend_from_slice(extra);
    run(dir, &args)
}

fn stderr(output: Output) -> String {
    assert!(!output.status.success());
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn a_target_without_the_csv_extension_is_refused() {
    let dir = book();
    let registry = dir.path().join("auden.db");
    let before = std::fs::read(&registry).unwrap();

    assert!(stderr(export(dir.path(), "auden.db", &["--force"])).contains(".csv"));
    assert_eq!(std::fs::read(&registry).unwrap(), before);
}

#[test]
fn an_existing_file_is_kept_without_force() {
    let dir = book();
    let target = dir.path().join("cards.csv");
    std::fs::write(&target, "keep").unwrap();

    assert!(stderr(export(dir.path(), "cards.csv", &[])).contains("--force"));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
}

#[test]
fn force_replaces_an_existing_file() {
    let dir = book();
    let target = dir.path().join("cards.csv");
    std::fs::write(&target, "old").unwrap();

    assert!(
        export(dir.path(), "cards.csv", &["--force"])
            .status
            .success()
    );
    assert_ne!(std::fs::read_to_string(&target).unwrap(), "old");
}

#[cfg(unix)]
#[test]
fn exports_and_backups_are_private() {
    use std::os::unix::fs::PermissionsExt;

    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dir = book();
    assert!(export(dir.path(), "cards.csv", &[]).status.success());
    assert_eq!(mode(&dir.path().join("cards.csv")), 0o600);

    let backup = run(
        dir.path(),
        &["--book", BOOK, "backup", "create", "--to", "backups"],
    );
    assert!(backup.status.success());
    let written = String::from_utf8(backup.stdout).unwrap();
    let files: Vec<_> = written
        .lines()
        .filter(|line| line.ends_with(".auden-backup"))
        .collect();
    assert_eq!(files.len(), 1, "{written}");
    for file in files {
        assert_eq!(mode(&dir.path().join(file)), 0o600, "{file}");
    }
}
