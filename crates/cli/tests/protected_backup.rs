use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

const BOOK: &str = "514000009";
const NAME: &str = "Hidden Trading Ltd";
const PASSWORD: &str = "correct horse";

fn run(dir: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_auden"))
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A command that fails before it reads has closed the pipe.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn book() -> TempDir {
    let dir = TempDir::new().unwrap();
    let args = [
        "business", "add", "--name", NAME, "--number", BOOK, "--type", "חברה",
    ];
    assert!(run(dir.path(), &args, "").status.success());
    assert!(
        run(dir.path(), &["--book", BOOK, "book", "init"], "")
            .status
            .success()
    );
    dir
}

fn create(dir: &Path, input: &str) -> Output {
    let args = [
        "--book",
        BOOK,
        "backup",
        "create",
        "--to",
        "out",
        "--protected",
    ];
    run(dir, &args, input)
}

fn protected(dir: &Path) -> String {
    let made = create(dir, &format!("{PASSWORD}\n{PASSWORD}\n"));
    assert!(made.status.success(), "{made:?}");
    let out = String::from_utf8(made.stdout).unwrap();
    out.lines().last().unwrap().to_owned()
}

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

#[test]
fn the_business_name_is_not_in_the_protected_file() {
    let dir = book();
    let file = protected(dir.path());

    let bytes = std::fs::read(dir.path().join(&file)).unwrap();
    assert!(!holds(&bytes, NAME));
    assert!(!file.contains(NAME));
    // Nothing unprotected is left beside it.
    assert_eq!(
        std::fs::read_dir(dir.path().join("out")).unwrap().count(),
        1
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(dir.path().join(&file)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn a_wrong_password_is_refused() {
    let dir = book();
    let file = protected(dir.path());

    let restore = ["backup", "restore", &file, "--to", "new/auden.db"];
    for args in [&["backup", "verify", &file][..], &restore[..]] {
        let refused = run(dir.path(), args, "wrong password\n");
        assert!(!refused.status.success());
        let error = String::from_utf8(refused.stderr).unwrap();
        assert!(error.contains("הסיסמה שגויה"), "{error}");
    }
    assert!(!dir.path().join("new").exists());
}

#[test]
fn the_right_password_verifies_and_restores() {
    let dir = book();
    let file = protected(dir.path());
    let input = format!("{PASSWORD}\n");

    let verified = run(dir.path(), &["backup", "verify", &file], &input);
    assert!(String::from_utf8(verified.stdout).unwrap().contains(NAME));
    std::fs::create_dir(dir.path().join("new")).unwrap();
    let restore = ["backup", "restore", &file, "--to", "new/auden.db"];
    let restored = run(dir.path(), &restore, &input);
    assert!(restored.status.success(), "{restored:?}");
}

#[test]
fn a_short_or_mistyped_password_makes_no_file() {
    let dir = book();
    for input in ["short\nshort\n", "long enough\nlong enougj\n"] {
        assert!(!create(dir.path(), input).status.success());
        assert!(!dir.path().join("out").exists());
    }
}
