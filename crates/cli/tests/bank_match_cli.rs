//! `auden ai run bank-match` on a temporary demo book, against a provider on this computer.
//! Run with `--nocapture` to see the token counts and the accuracy.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use auden_store::BusinessDb;
use serde_json::{Value, json};
use tempfile::TempDir;

const BOOK: &str = "514000009";
const ACCOUNT: &str = "12|600|123456";

fn run(dir: &Path, args: &[&str], input: &str) -> (bool, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_auden"))
        .current_dir(dir)
        .arg(format!("--db={}", dir.join("auden.db").display()))
        .args(args)
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("home/config"))
        .env("LOCALAPPDATA", dir.join("home/local"))
        .env_remove("AUDEN_AI_KEY")
        .env_remove("AUDEN_DATA_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A command that fails before it reads has closed the pipe.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

fn ok(dir: &Path, args: &[&str]) -> String {
    let (success, text) = run(dir, args, "");
    assert!(success, "{args:?}: {text}");
    text
}

/// Picks the first candidate of every row it is asked about.
fn provider() -> (String, Arc<Mutex<u32>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(0));
    let seen = Arc::clone(&requests);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            *seen.lock().unwrap() += 1;
            let sent: Value = serde_json::from_slice(&body).unwrap();
            let question: Value =
                serde_json::from_str(sent["messages"][1]["content"].as_str().unwrap()).unwrap();
            let picks: Vec<Value> = question
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    json!({ "row": row["row"],
                            "candidate": row["candidates"][0]["candidate"], "why": "" })
                })
                .collect();
            let reply = json!({
                "choices": [{ "message": { "content": json!(picks).to_string() },
                              "finish_reason": "stop" }],
                "usage": { "prompt_tokens": length / 4, "completion_tokens": 40 },
            })
            .to_string();
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    (address, requests)
}

/// A book with four answers known in advance.
fn demo() -> TempDir {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    ok(
        path,
        &[
            "business",
            "add",
            "--number",
            BOOK,
            "--name",
            "משרד הדגמה",
            "--type",
            "חברה",
        ],
    );
    let book = |args: &[&str]| {
        let mut all = vec!["--book", BOOK];
        all.extend_from_slice(args);
        ok(path, &all)
    };
    for (code, name, kind) in [
        ("120", "בנק", "נכס"),
        ("700", "מכירות", "הכנסה"),
        ("800", "עמלות", "הוצאה"),
    ] {
        book(&[
            "account", "add", "--code", code, "--name", name, "--type", kind,
        ]);
    }
    book(&["bank", "add", "--account", ACCOUNT, "--ledger", "120"]);
    book(&["customer", "add", "--name", "נגריית אלון", "--type", "לקוח"]);
    let mut number = 0;
    for (date, amount, description) in [
        ("2026-03-09", "100.00", "נגריית אלון"),
        ("2026-03-09", "200.00", "נגריית אלון"),
        ("2026-03-11", "555.00", "ראשון"),
        ("2026-03-01", "555.00", "שני"),
        ("2026-03-20", "1000.00", "נגריית אלון"),
    ] {
        number += 1;
        book(&[
            "journal",
            "post",
            "--date",
            date,
            "--ref",
            "תקבול",
            "--number",
            &number.to_string(),
            "--description",
            &format!("{description} {number}"),
            "--debit",
            &format!("120:{amount}"),
            "--credit",
            &format!("700:{amount}"),
        ]);
    }
    for (date, amount, description) in [
        ("2026-03-10", "300.00", "העברה נגריית אלון"),
        ("2026-03-12", "555.00", "העברה"),
        ("2026-03-21", "987.00", "סליקה נגריית אלון"),
    ] {
        book(&[
            "bank",
            "row",
            ACCOUNT,
            "--date",
            date,
            "--amount",
            amount,
            "--description",
            description,
        ]);
    }
    dir
}

const RUN: [&str; 7] = [
    "--book",
    BOOK,
    "ai",
    "run",
    "bank-match",
    "--fee-account",
    "800",
];

/// The rows and the descriptions of the lines of every saved match.
fn saved(dir: &Path) -> Vec<(i64, String)> {
    let db = BusinessDb::open(dir.join("auden.db")).unwrap();
    let book = db.open_book(&BOOK.parse().unwrap()).unwrap();
    let entry = |line: &auden_core::bank_recon::BookLineId| match line {
        auden_core::bank_recon::BookLineId::Journal { entry, .. } => *entry,
        auden_core::bank_recon::BookLineId::Cash(row) => *row,
    };
    let mut saved: Vec<(i64, String)> = book
        .bank_matches()
        .unwrap()
        .iter()
        .map(|found| (found.statement_row, entry(&found.book_line).to_string()))
        .collect();
    for group in book.bank_groups().unwrap() {
        let mut lines: Vec<i64> = group
            .book_lines
            .iter()
            .map(entry)
            .filter(|&id| Some(id) != group.fee_entry)
            .collect();
        lines.sort_unstable();
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        for row in group.statement_rows {
            saved.push((row, lines.join("+")));
        }
    }
    saved.sort();
    saved
}

#[test]
fn a_run_on_a_demo_book() {
    let dir = demo();
    let path = dir.path();
    let (server, requests) = provider();
    assert!(ok(path, &["ai", "actions"]).contains("bank-match"));
    ok(
        path,
        &["ai", "settings", "--server", &server, "--model", "demo"],
    );

    let mut dry = RUN.to_vec();
    dry.push("--dry-run");
    let shown = ok(path, &dry);
    assert!(shown.contains("\"messages\""), "{shown}");
    assert!(!shown.contains("אלון"), "{shown}");
    assert_eq!(*requests.lock().unwrap(), 0);

    // A wrong choice saves nothing.
    let (success, text) = run(path, &RUN, "9\n");
    assert!(!success, "{text}");
    assert_eq!(saved(path), []);

    let (success, text) = run(path, &RUN, "all\n");
    assert!(success, "{text}");
    println!("{text}");
    assert!(text.contains("טוקנים בריצה: "), "{text}");
    assert!(text.contains("בקשות: 1"), "{text}");

    // Row 2 has two lines of its amount; the truth is the nearer one, entry 3.
    let truth = [(1, "1+2"), (2, "3"), (3, "5")].map(|(row, lines)| (row, lines.to_owned()));
    let found = saved(path);
    let right = truth.iter().filter(|pair| found.contains(pair)).count();
    println!("accuracy on the demo book: {right}/{}", truth.len());
    assert_eq!(found, truth);
    assert!(ok(path, &["ai", "log"]).contains("bank-match"));
}

#[test]
fn a_remote_server_needs_consent() {
    let dir = demo();
    ok(
        dir.path(),
        &[
            "ai",
            "settings",
            "--server",
            "https://provider.example/v1",
            "--model",
            "m",
        ],
    );
    let (success, text) = run(dir.path(), &RUN, "");
    assert!(!success && text.contains("הסכמה"), "{text}");
    assert_eq!(saved(dir.path()), []);
}
