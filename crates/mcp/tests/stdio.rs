use std::io::{BufRead, BufReader, Lines, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Server {
    child: Child,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Server {
    fn start(db: &std::path::Path) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_auden-mcp"));
        command.env("AUDEN_DB", db);
        Self::spawn(command)
    }

    fn spawn(mut command: Command) -> Self {
        let mut child = command
            .env("PATH", "")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap()).lines();
        Server {
            child,
            input,
            output,
        }
    }

    fn send(&mut self, line: &str) {
        writeln!(self.input, "{line}").unwrap();
    }

    fn reply(&mut self) -> Value {
        serde_json::from_str(&self.output.next().unwrap().unwrap()).unwrap()
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        self.send(&message.to_string());
        let reply = self.reply();
        assert_eq!(reply["id"], 7, "{reply}");
        reply
    }

    /// The text of a tool call and whether it failed.
    fn call(&mut self, name: &str, arguments: Value) -> (String, bool) {
        let reply = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        let result = &reply["result"];
        (
            result["content"][0]["text"].as_str().unwrap().to_owned(),
            result["isError"].as_bool().unwrap(),
        )
    }

    fn ok(&mut self, name: &str, arguments: Value) -> String {
        let (text, failed) = self.call(name, arguments);
        assert!(!failed, "{name}: {text}");
        text
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn leaves(command: &clap::Command, prefix: &str, names: &mut Vec<String>) {
    for sub in command.get_subcommands() {
        let name = format!("{prefix}{}", sub.get_name());
        if sub.has_subcommands() {
            leaves(sub, &format!("{name}_"), names);
        } else {
            names.push(name);
        }
    }
}

fn assert_typed(schema: &Value, context: &str) {
    assert!(schema["type"].is_string(), "{context}: {schema}");
    if schema["type"] == "array" {
        assert_typed(&schema["items"], context);
    }
}

#[test]
fn lists_one_typed_tool_per_leaf_command() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(&dir.path().join("auden.db"));

    let init = server.request("initialize", json!({ "protocolVersion": "2025-03-26" }));
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    server.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!(server.request("ping", json!({}))["result"], json!({}));

    let list = server.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let mut expected = Vec::new();
    leaves(&auden_cli::command(), "", &mut expected);
    let excluded = [
        "ai_settings",
        "ai_key",
        "ai_log",
        "ai_actions",
        "ai_run",
        "period_close",
        "period_reopen",
        "journal_release",
        "journal_reverse",
        "journal_correct",
        "opening_close",
        "opening_reopen",
    ];
    for name in excluded {
        assert!(expected.iter().any(|leaf| leaf == name), "{name}");
    }
    expected.retain(|name| !excluded.contains(&name.as_str()));
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, expected);
    for name in [
        "doc_add",
        "report_vat",
        "customer_edit",
        "settings_code_list",
    ] {
        assert!(names.contains(&name), "{name}");
    }

    let command = auden_cli::command();
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        assert!(!tool["description"].as_str().unwrap().is_empty(), "{name}");
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object");
        let properties = schema["properties"].as_object().unwrap();
        for property in properties.values() {
            assert_typed(property, name);
        }
        let leaf = name
            .split('_')
            .fold(&command, |at, part| at.find_subcommand(part).unwrap());
        let arguments = leaf
            .get_arguments()
            .filter(|arg| !["help", "version", "db"].contains(&arg.get_id().as_str()));
        assert!(!properties.contains_key("db"), "{name}");
        assert_eq!(
            properties.len(),
            arguments.count(),
            "{name}: colliding names"
        );
    }

    let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap();
    let credit = &tool("doc_credit")["inputSchema"];
    assert_eq!(credit["properties"]["ref"]["minItems"], 2);
    assert_eq!(credit["properties"]["amount"]["type"], "integer");
    assert!(
        credit["required"]
            .as_array()
            .unwrap()
            .contains(&json!("ref"))
    );
}

/// `tools_list.json` is the reply of the server from before the registry moved to `auden-cli`.
/// A change to a command's help or arguments updates it on purpose.
#[test]
fn the_tool_list_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(&dir.path().join("auden.db"));

    let list = server.request("tools/list", json!({}));
    let expected: Value = serde_json::from_str(include_str!("tools_list.json")).unwrap();
    assert_eq!(list["result"], expected);
}

#[test]
fn tool_names_are_plain_identifiers() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(&dir.path().join("auden.db"));

    let list = server.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    assert!(!tools.is_empty());
    // ^[a-zA-Z0-9_-]{1,64}$
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        assert!(
            (1..=64).contains(&name.len())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte)),
            "{name}"
        );
    }
}

#[test]
fn calls_tools_on_a_temporary_book() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("auden.db");
    let mut server = Server::start(&db);

    let added = server.ok(
        "business_add",
        json!({ "name": "נגריית אלון", "number": "513456780", "type": "company" }),
    );
    assert_eq!(added, "העסק נוסף, מספר 513456780\n");

    // `book` is left out: there is a single business.
    server.ok(
        "customer_add",
        json!({ "name": "-דנה לוי", "type": "customer", "payment-days": 30 }),
    );
    let customers = server.ok("customer_list", json!({}));
    assert_eq!(customers, "1 | -דנה לוי | לקוח | פעיל\n");
    server.ok(
        "customer_edit",
        json!({ "cell": ["1|city|חיפה"], "user": "u", "reason": "r" }),
    );
    let card = server.ok("customer_show", json!({ "id": 1, "book": "513456780" }));
    assert!(card.contains("עיר: חיפה"), "{card}");

    let report = server.ok(
        "report_trial-balance",
        json!({ "from": "2026-01-01", "to": "2026-12-31" }),
    );
    assert!(report.starts_with("מאזן בוחן לתקופה"), "{report}");

    let (text, failed) = server.call("customer_show", json!({ "id": 99 }));
    assert!(failed && text.starts_with("שגיאה: "), "{text}");
    let (text, failed) = server.call("customer_add", json!({}));
    assert!(failed && text.contains("חסר שדה חובה"), "{text}");
    let (text, failed) = server.call("customer_list", json!({ "nope": 1 }));
    assert!(failed && text.contains("אפשרות לא מוכרת"), "{text}");

    for name in ["no_such", "journal_reverse"] {
        let reply = server.request("tools/call", json!({ "name": name }));
        assert_eq!(reply["error"]["code"], -32602, "{name}");
    }
    server.send("not json");
    assert_eq!(server.reply()["error"]["code"], -32700);
}

#[test]
fn a_call_cannot_reach_another_database() {
    let dir = tempfile::tempdir().unwrap();
    let pinned = dir.path().join("pinned.db");
    let other = dir.path().join("other.db");
    let business = json!({ "name": "אחר", "number": "513456780", "type": "company" });
    Server::start(&other).ok("business_add", business.clone());
    let before = std::fs::read(&other).unwrap();

    // `--db` wins over `AUDEN_DB`.
    let mut command = Command::new(env!("CARGO_BIN_EXE_auden-mcp"));
    command.arg("--db").arg(&pinned).env("AUDEN_DB", &other);
    let mut server = Server::spawn(command);

    let (text, failed) = server.call("business_list", json!({ "db": other }));
    assert!(failed && text.contains("נקבע בהפעלת השרת"), "{text}");
    let mut with_db = business;
    with_db["db"] = json!(other);
    let (text, failed) = server.call("business_add", with_db);
    assert!(failed && text.contains("נקבע בהפעלת השרת"), "{text}");

    // Nor through the value of another argument.
    let flag = format!("--db={}", other.display());
    let (text, failed) = server.call(
        "doc_credit",
        json!({ "book": "513456780", "ref": [flag, "1"] }),
    );
    assert!(failed && text.contains("ערך לא תקין (ref)"), "{text}");

    assert_eq!(server.ok("business_list", json!({})), "אין עסקים ברשימה\n");
    assert_eq!(std::fs::read(&other).unwrap(), before);
}

#[test]
fn cli_and_mcp_calls_record_the_os_user_and_their_channel() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("auden.db");
    // The command line binary belongs to another package, so it is run through cargo.
    let cli = |args: &[&str]| {
        let output = Command::new(env!("CARGO"))
            .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
            .arg(&db)
            .args(args)
            .env("USER", "operator")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    cli(&[
        "business",
        "add",
        "--name",
        "נגריית אלון",
        "--number",
        "513456780",
        "--type",
        "company",
    ]);
    cli(&[
        "--book",
        "513456780",
        "customer",
        "add",
        "--name",
        "דנה",
        "--type",
        "customer",
    ]);
    cli(&[
        "--book",
        "513456780",
        "customer",
        "edit",
        "--cell",
        "1|city|חיפה",
        "--user",
        "spoofed",
        "--reason",
        "r",
    ]);

    let mut command = Command::new(env!("CARGO_BIN_EXE_auden-mcp"));
    command.env("AUDEN_DB", &db).env("USER", "operator");
    let mut server = Server::spawn(command);
    server.ok(
        "customer_edit",
        json!({ "cell": ["1|city|עכו"], "user": "spoofed", "reason": "r" }),
    );

    let registry = auden_store::BusinessDb::open(&db).unwrap();
    let book = registry.open_book(&"513456780".parse().unwrap()).unwrap();
    let mut statement = book
        .connection()
        .prepare("SELECT user, os_user, channel FROM edit_audit ORDER BY id")
        .unwrap();
    let rows: Vec<(String, String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let row = |channel: &str| ("spoofed".into(), "operator".into(), channel.into());
    assert_eq!(rows, [row("cli"), row("mcp")]);

    let book = registry
        .open_book_as(&"513456780".parse().unwrap(), auden_store::Channel::Ai)
        .unwrap();
    let channel: String = book
        .connection()
        .query_row("SELECT channel FROM temp.acting", [], |row| row.get(0))
        .unwrap();
    assert_eq!(channel, "ai");
}
