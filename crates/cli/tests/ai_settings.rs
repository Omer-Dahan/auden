use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use auden_store::{AiSend, BusinessDb, KeyStore};
use tempfile::TempDir;

const BOOK: &str = "514000009";
const KEY: &str = "sk-canary-0123456789-wxyz";
const SERVER: &str = "https://provider.example/v1";
const OTHER: &str = "https://other.example/v1";

/// A run with the user folder inside `dir`.
fn run(dir: &Path, args: &[&str], input: &str, key_env: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_auden"));
    command
        .current_dir(dir)
        .args(args)
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("home/config"))
        .env("LOCALAPPDATA", dir.join("home/local"))
        .env_remove("AUDEN_AI_KEY")
        .env_remove("AUDEN_DATA_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(key) = key_env {
        command.env("AUDEN_AI_KEY", key);
    }
    let mut child = command.spawn().unwrap();
    // A command that fails before it reads has closed the pipe.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn text(output: &Output) -> String {
    let mut all = String::from_utf8_lossy(&output.stdout).into_owned();
    all.push_str(&String::from_utf8_lossy(&output.stderr));
    all
}

fn ok(dir: &Path, args: &[&str]) -> String {
    let output = run(dir, args, "", None);
    assert!(output.status.success(), "{args:?}: {output:?}");
    text(&output)
}

fn key_file(dir: &Path) -> PathBuf {
    let folder = if cfg!(windows) {
        "home/local/Auden"
    } else {
        "home/config/auden"
    };
    KeyStore::at(dir.join(folder)).path()
}

fn setup() -> TempDir {
    let dir = TempDir::new().unwrap();
    ok(
        dir.path(),
        &[
            "business",
            "add",
            "--name",
            "Books Ltd",
            "--number",
            BOOK,
            "--type",
            "חברה",
        ],
    );
    ok(dir.path(), &["--book", BOOK, "book", "init"]);
    ok(
        dir.path(),
        &["ai", "settings", "--server", SERVER, "--model", "small"],
    );
    dir
}

fn save_key(dir: &Path) -> String {
    let saved = run(dir, &["ai", "key"], &format!("{KEY}\n"), None);
    assert!(saved.status.success(), "{saved:?}");
    text(&saved)
}

/// Every file under `dir` except the key file itself.
fn files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, found);
        } else {
            found.push(path);
        }
    }
}

#[test]
fn the_key_is_in_no_database_backup_log_or_message() {
    let dir = setup();
    let dir = dir.path();
    let mut said = save_key(dir);
    assert!(said.contains("wxyz"), "{said}");
    said += &ok(dir, &["--book", BOOK, "ai", "settings", "--cloud", "on"]);
    said += &ok(dir, &["--book", BOOK, "backup", "create", "--to", "out"]);

    let db = BusinessDb::open(dir.join("auden.db")).unwrap();
    db.record_ai_send(&AiSend {
        business: Some(&BOOK.parse().unwrap()),
        action: "bank-match",
        server: SERVER,
        model: "small",
        bytes: 12,
        tokens: 34,
        outcome: "ok",
        body: "{\"masked\":1}",
    })
    .unwrap();
    said += &ok(dir, &["ai", "log"]);
    said += &ok(dir, &["ai", "log", "--show", "1"]);

    // Refusals that had the key in hand, or were handed it in the wrong place.
    let address = format!("https://{KEY}@provider.example/v1");
    for (args, input) in [
        (vec!["ai", "key", KEY], String::new()),
        (vec!["ai", "key"], format!("{KEY} {KEY}\n")),
        (vec!["ai", "settings", "--server", &address], String::new()),
    ] {
        let refused = run(dir, &args, &input, None);
        assert!(!refused.status.success(), "{refused:?}");
        said += &text(&refused);
    }
    let store = KeyStore::at(key_file(dir).parent().unwrap());
    said += &format!("{:?}", store.stored().unwrap());
    assert!(!said.contains(KEY), "{said}");
    assert!(!said.contains("canary"), "{said}");

    let mut found = Vec::new();
    files(dir, &mut found);
    assert!(found.iter().any(|path| path.starts_with(dir.join("out"))));
    assert!(found.contains(&dir.join("auden.db")));
    for path in found.into_iter().filter(|path| *path != key_file(dir)) {
        let bytes = std::fs::read(&path).unwrap();
        let holds = bytes.windows(KEY.len()).any(|w| w == KEY.as_bytes());
        assert!(!holds, "{}", path.display());
    }
}

#[cfg(unix)]
#[test]
fn the_key_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = setup();
    save_key(dir.path());
    let mode = std::fs::metadata(key_file(dir.path()))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_new_server_cancels_consent_and_the_key() {
    let dir = setup();
    let dir = dir.path();
    save_key(dir);
    let on = ok(
        dir,
        &[
            "--book",
            BOOK,
            "ai",
            "settings",
            "--cloud",
            "on",
            "--approval",
            "auto",
            "--auto-action",
            "bank-match",
        ],
    );
    assert!(on.contains("שליחה לענן: פעיל"), "{on}");
    assert!(on.contains("bank-match"), "{on}");
    // The same address written differently is the same server.
    let same = format!("{SERVER}/");
    let kept = ok(dir, &["--book", BOOK, "ai", "settings", "--server", &same]);
    assert!(kept.contains("שליחה לענן: פעיל"), "{kept}");
    assert!(kept.contains("wxyz"), "{kept}");

    let moved = ok(dir, &["--book", BOOK, "ai", "settings", "--server", OTHER]);
    assert!(moved.contains("שליחה לענן: כבוי"), "{moved}");
    assert!(moved.contains("פעולות אוטומטיות: אין"), "{moved}");
    assert!(moved.contains("מפתח: לא נשמר"), "{moved}");
    assert!(!key_file(dir).exists());
    // Going back does not bring either back.
    let back = ok(dir, &["--book", BOOK, "ai", "settings", "--server", SERVER]);
    assert!(back.contains("שליחה לענן: כבוי"), "{back}");
    assert!(back.contains("מפתח: לא נשמר"), "{back}");
}

#[test]
fn a_key_is_handed_out_only_for_its_server() {
    let dir = TempDir::new().unwrap();
    let keys = KeyStore::at(dir.path());
    keys.save(SERVER, KEY).unwrap();
    assert!(keys.key_for(OTHER).unwrap().is_none());
    let key = keys.key_for(SERVER).unwrap().unwrap();
    assert_eq!((key.reveal(), key.last_four()), (KEY, "wxyz"));
}

#[test]
fn settings_key_and_log_round_trip() {
    let dir = setup();
    let dir = dir.path();
    let from_env = run(dir, &["ai", "key"], "", Some(KEY));
    assert!(from_env.status.success(), "{from_env:?}");
    let shown = ok(
        dir,
        &[
            "ai",
            "settings",
            "--run-tokens",
            "900",
            "--month-tokens",
            "7000",
        ],
    );
    for part in [SERVER, "small", "900", "7000", "wxyz"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(ok(dir, &["ai", "log"]).contains("אין שליחות"));

    let db = BusinessDb::open(dir.join("auden.db")).unwrap();
    let send = AiSend {
        business: None,
        action: "bank-match",
        server: SERVER,
        model: "small",
        bytes: 12,
        tokens: 34,
        outcome: "ok",
        body: "masked body",
    };
    db.record_ai_send(&send).unwrap();
    let listed = ok(dir, &["ai", "log"]);
    for part in ["bank-match", SERVER, "12", "34", "ok"] {
        assert!(listed.contains(part), "{part}: {listed}");
    }
    assert!(ok(dir, &["ai", "log", "--show", "1"]).contains("masked body"));
    assert!(ok(dir, &["ai", "settings"]).contains("החודש: 34"));

    // After 30 days the body goes and the row stays.
    db.connection()
        .execute("UPDATE ai_log SET at = '2000-01-01T00:00:00+02:00'", [])
        .unwrap();
    assert!(!ok(dir, &["ai", "log", "--show", "1"]).contains("masked body"));
    assert!(ok(dir, &["ai", "log"]).contains("bank-match"));

    ok(dir, &["ai", "key", "--delete"]);
    assert!(!key_file(dir).exists());
}
