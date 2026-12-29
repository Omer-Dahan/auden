use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::user::{Permission, UserError, verify_password};
use auden_store::{BookDb, BusinessDb, NewUser, StoreError};
use tempfile::TempDir;

const BUSINESS: &str = "514000009";
const PASSWORD: &str = "correct-horse-battery";

fn number() -> BusinessNumber {
    BUSINESS.parse().unwrap()
}

fn new_book() -> (TempDir, BusinessDb, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number()).unwrap();
    (dir, db, book)
}

fn add(book: &BookDb, username: &str, roles: &[&str]) -> Result<(), StoreError> {
    let roles: Vec<String> = roles.iter().map(|&role| role.to_owned()).collect();
    let user = NewUser {
        username,
        name: "דנה כהן",
        password: PASSWORD,
        roles: &roles,
    };
    book.add_user("tester", user)
}

fn stored_hash(book: &BookDb, username: &str) -> String {
    book.connection()
        .query_row(
            "SELECT password_hash FROM app_user WHERE username = ?1",
            [username],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_new_book_has_one_default_administrator() {
    let (_dir, _db, book) = new_book();

    let users = book.list_users().unwrap();

    assert_eq!(users.len(), 1);
    assert_eq!(users[0].username, "admin");
    assert!(users[0].active);
    for permission in Permission::ALL {
        assert!(book.has_permission("admin", permission).unwrap());
    }
    assert!(!verify_password("", &stored_hash(&book, "admin")));
    assert!(!verify_password("admin", &stored_hash(&book, "admin")));
}

#[test]
fn the_password_is_not_stored_in_clear() {
    let (_dir, _db, book) = new_book();

    add(&book, "dana", &["מנהל"]).unwrap();
    add(&book, "noa", &["מנהל"]).unwrap();

    let hash = stored_hash(&book, "dana");
    assert!(!hash.contains(PASSWORD), "{hash}");
    assert!(verify_password(PASSWORD, &hash));
    assert!(!verify_password("wrong", &hash));
    // Salted, so the same password does not look the same twice.
    assert_ne!(hash, stored_hash(&book, "noa"));
}

#[test]
fn a_permission_check_allows_and_denies() {
    let (_dir, _db, book) = new_book();
    book.add_role("tester", "קופאי", &[Permission::IssueDocuments])
        .unwrap();
    add(&book, "dana", &["קופאי"]).unwrap();

    let can = |permission| book.has_permission("dana", permission).unwrap();
    assert!(can(Permission::IssueDocuments));
    assert!(!can(Permission::VoidDocuments));

    book.grant_permission("tester", "קופאי", Permission::VoidDocuments)
        .unwrap();
    assert!(can(Permission::VoidDocuments));

    book.deactivate_user("tester", "dana").unwrap();
    assert!(!can(Permission::IssueDocuments));
}

#[test]
fn a_user_without_a_role_is_rejected() {
    let (_dir, _db, book) = new_book();

    let none = add(&book, "dana", &[]).unwrap_err();
    let unknown = add(&book, "dana", &["מנהל", "אין כזה"]).unwrap_err();

    assert!(matches!(none, StoreError::User(UserError::NoRole)));
    assert!(matches!(
        unknown,
        StoreError::User(UserError::RoleNotFound(_))
    ));
    assert_eq!(book.list_users().unwrap().len(), 1);
}

#[test]
fn the_last_user_manager_stays_active() {
    let (_dir, _db, book) = new_book();

    let err = book.deactivate_user("tester", "admin").unwrap_err();
    assert!(matches!(
        err,
        StoreError::User(UserError::LastUserManager(_))
    ));

    add(&book, "dana", &["מנהל"]).unwrap();
    book.deactivate_user("tester", "admin").unwrap();
}

#[test]
fn a_changed_user_list_keeps_the_book_from_being_deleted() {
    let (_dir, db, book) = new_book();
    db.check_deletable(&number()).unwrap();
    book.record_settings_change("tester", "settings set")
        .unwrap();
    db.check_deletable(&number()).unwrap();

    add(&book, "dana", &["מנהל"]).unwrap();

    let err = db.check_deletable(&number()).unwrap_err();
    assert!(matches!(err, StoreError::BookNotEmpty));
}

/// The binary belongs to another package, so it is run through cargo.
fn auden(dir: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.join("auden.db"))
        .args(["--book", BUSINESS])
        .args(args)
        .env("USER", "operator")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A command that reads no input may exit before the write, which is not a failure.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

#[test]
fn command_line_manages_users_and_logs_the_acting_user() {
    let (dir, _db, book) = new_book();
    let ok = |args: &[&str], input: &str| {
        let output = auden(dir.path(), args, input);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };

    ok(&["role", "add", "צופה", "--permission", "view-reports"], "");
    ok(&["role", "grant", "צופה", "issue-documents"], "");
    ok(
        &[
            "user",
            "add",
            "--username",
            "dana",
            "--name",
            "דנה",
            "--role",
            "צופה",
        ],
        "s3cret-pass\n",
    );
    ok(&["user", "deactivate", "dana"], "");
    assert!(ok(&["user", "list"], "").contains("dana | דנה | צופה | לא פעיל"));
    assert!(ok(&["role", "list"], "").contains("view-reports"));

    assert!(verify_password("s3cret-pass", &stored_hash(&book, "dana")));
    let log = book.security_audit_log().unwrap();
    assert!(log.iter().all(|row| row.actor == "operator"));
    let actions: Vec<&str> = log.iter().map(|row| row.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            "role-add",
            "role-grant",
            "role-grant",
            "user-add",
            "user-deactivate"
        ]
    );
}
