//! The shared tool registry as MCP tools: the commands left to a person are not offered, and
//! a call runs in a child copy of this binary.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command as Process, Stdio};

use auden_cli::tools::Tool;
use serde_json::{Value, json};

use crate::CLI_FLAG;

/// Commands a person runs, not an agent: they decide what enters the books, or reopen what was
/// closed.
const EXCLUDED: [&str; 12] = [
    // The key, the consent and the automatic mode: an outside agent may not set them for itself.
    "ai_settings",
    "ai_key",
    "ai_log",
    "ai_actions",
    // Approves its own proposals from the input, and sends the book to the provider.
    "ai_run",
    "period_close",
    "period_reopen",
    "journal_release",
    "journal_reverse",
    "journal_correct",
    "opening_close",
    "opening_reopen",
];

/// Every tool of the registry but the excluded ones.
pub fn all() -> Vec<Tool> {
    let mut tools = auden_cli::tools::all();
    tools.retain(|tool| !EXCLUDED.contains(&tool.name().as_str()));
    tools
}

pub fn call(tool: &Tool, arguments: &Value, db: &Path) -> Value {
    match tool.argv(arguments, db).and_then(|argv| execute(&argv)) {
        Ok(output) => content(&output, false),
        Err(message) => content(&message, true),
    }
}

/// Runs the command in a child copy of this binary and collects what it printed.
fn execute(argv: &[OsString]) -> Result<String, String> {
    let output = std::env::current_exe()
        .and_then(|exe| {
            Process::new(exe)
                .arg(CLI_FLAG)
                .args(argv)
                .stdin(Stdio::null())
                .output()
        })
        .map_err(|err| format!("שגיאה: {err}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

fn content(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}
