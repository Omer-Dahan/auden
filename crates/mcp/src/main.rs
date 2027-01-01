//! `auden-mcp`: the CLI as MCP tools over stdio, one JSON-RPC 2.0 message per line.
//! The registry is fixed at startup (`--db`, else `AUDEN_DB`, else `auden.db` in
//! `AUDEN_DATA_DIR` or the working directory).

mod tools;

use std::ffi::OsString;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use auden_cli::tools::Tool;
use serde_json::{Value, json};

/// Newest first; the first entry is offered to clients that ask for an unknown one.
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// First argument of the child process that runs a single CLI command.
const CLI_FLAG: &str = "--cli";

/// Environment variable naming the registry when `--db` is not given.
const DB_ENV: &str = "AUDEN_DB";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.next_if(|arg| arg == CLI_FLAG).is_some() {
        auden_store::set_channel(auden_store::Channel::Mcp);
        return auden_cli::run(std::iter::once("auden".into()).chain(args));
    }
    let Some(db) = startup_db(args) else {
        eprintln!("auden-mcp: שימוש: auden-mcp [--db קובץ]");
        return ExitCode::from(2);
    };
    match serve(&db) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("auden-mcp: {err}");
            ExitCode::FAILURE
        }
    }
}

/// `None` when the command line is anything but an optional `--db PATH`.
fn startup_db(mut args: impl Iterator<Item = OsString>) -> Option<PathBuf> {
    let db = match args.next() {
        None => std::env::var_os(DB_ENV)
            .filter(|db| !db.is_empty())
            .unwrap_or_else(|| auden_store::default_registry().into()),
        Some(flag) if flag == "--db" => args.next()?,
        Some(flag) => flag.to_str()?.strip_prefix("--db=")?.into(),
    };
    (!db.is_empty() && args.next().is_none()).then(|| db.into())
}

fn serve(db: &Path) -> io::Result<()> {
    let tools = tools::all();
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().split(b'\n') {
        let line = line?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        if let Some(reply) = handle(&line, &tools, db) {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// Returns `None` for notifications and for responses sent by the client.
fn handle(line: &[u8], tools: &[Tool], db: &Path) -> Option<Value> {
    let Ok(message) = serde_json::from_slice::<Value>(line) else {
        return Some(failure(&Value::Null, PARSE_ERROR, "Parse error"));
    };
    let method = message.get("method").and_then(Value::as_str);
    let Some(id) = message.get("id") else {
        return method
            .is_none()
            .then(|| failure(&Value::Null, INVALID_REQUEST, "Invalid request"));
    };
    let Some(method) = method else {
        let is_response = message.get("result").is_some() || message.get("error").is_some();
        return (!is_response).then(|| failure(id, INVALID_REQUEST, "Invalid request"));
    };
    let params = &message["params"];
    let result = match method {
        "initialize" => initialize(params),
        "ping" => json!({}),
        "tools/list" => {
            json!({ "tools": tools.iter().map(Tool::describe).collect::<Vec<_>>() })
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            let Some(tool) = tools.iter().find(|tool| tool.name() == name) else {
                return Some(failure(id, INVALID_PARAMS, "Unknown tool"));
            };
            tools::call(tool, &params["arguments"], db)
        }
        _ => return Some(failure(id, METHOD_NOT_FOUND, "Method not found")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn initialize(params: &Value) -> Value {
    let requested = params["protocolVersion"].as_str();
    let version = PROTOCOL_VERSIONS
        .into_iter()
        .find(|version| Some(*version) == requested)
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "auden-mcp", "version": env!("CARGO_PKG_VERSION") },
    })
}

fn failure(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
