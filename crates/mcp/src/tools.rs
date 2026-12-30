//! One tool per leaf command of the CLI, derived from its clap definition.

use std::any::TypeId;
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command as Process, Stdio};

use auden_store::BusinessDb;
use clap::{Arg, ArgAction, Command};
use serde_json::{Map, Value, json};

use crate::CLI_FLAG;

/// The CLI's registry option, set by the server and never by a tool call.
const DB_ARG: &str = "db";
const PINNED_DB: &str = "מסד הנתונים נקבע בהפעלת השרת, אי אפשר לבחור אותו בקריאה (db)";

const UNKNOWN_ARGUMENT: &str = "אפשרות לא מוכרת";
const INVALID_VALUE: &str = "ערך לא תקין";

/// Commands a person runs, not an agent: they decide what enters the books, or reopen what was
/// closed.
const EXCLUDED: [&str; 7] = [
    "period_close",
    "period_reopen",
    "journal_release",
    "journal_reverse",
    "journal_correct",
    "opening_close",
    "opening_reopen",
];

pub struct Tool {
    path: Vec<String>,
    command: Command,
}

/// Every runnable command of the CLI but the excluded ones, in the order of its help.
pub fn all() -> Vec<Tool> {
    let mut tools = Vec::new();
    collect(&auden_cli::command(), &mut Vec::new(), &mut tools);
    tools.retain(|tool| !EXCLUDED.contains(&tool.name().as_str()));
    tools
}

fn collect(command: &Command, path: &mut Vec<String>, tools: &mut Vec<Tool>) {
    for sub in command.get_subcommands() {
        path.push(sub.get_name().to_owned());
        if sub.has_subcommands() {
            collect(sub, path, tools);
        } else {
            tools.push(Tool {
                path: path.clone(),
                command: sub.clone(),
            });
        }
        path.pop();
    }
}

impl Tool {
    pub fn name(&self) -> String {
        self.path.join("_")
    }

    /// The arguments a tool call may set.
    fn arguments(&self) -> impl Iterator<Item = &Arg> {
        self.command.get_arguments().filter(|arg| {
            arg.get_id() != DB_ARG
                && !matches!(
                    arg.get_action(),
                    ArgAction::Help
                        | ArgAction::HelpShort
                        | ArgAction::HelpLong
                        | ArgAction::Version
                )
        })
    }

    pub fn describe(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for arg in self.arguments() {
            if arg.is_required_set() {
                required.push(key(arg));
            }
            properties.insert(key(arg).to_owned(), schema(arg));
        }
        let about = self.command.get_about().map(ToString::to_string);
        json!({
            "name": self.name(),
            "description": about.unwrap_or_default(),
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            },
        })
    }

    pub fn call(&self, arguments: &Value, db: &Path) -> Value {
        match self.argv(arguments, db).and_then(|argv| execute(&argv)) {
            Ok(output) => content(&output, false),
            Err(message) => content(&message, true),
        }
    }

    /// The CLI command line equivalent to `arguments`.
    fn argv(&self, arguments: &Value, db: &Path) -> Result<Vec<OsString>, String> {
        let mut given = match arguments {
            Value::Null => Map::new(),
            Value::Object(map) => map.clone(),
            _ => return Err(usage_error(INVALID_VALUE)),
        };
        given.retain(|_, value| !value.is_null());
        if given.contains_key(DB_ARG) {
            return Err(usage_error(PINNED_DB));
        }
        if let Some(unknown) = given
            .keys()
            .find(|name| self.arguments().all(|arg| key(arg) != name.as_str()))
        {
            return Err(usage_error(&format!("{UNKNOWN_ARGUMENT} ({unknown})")));
        }
        self.fill_book(&mut given, db);

        let mut options = Vec::new();
        let mut positionals = Vec::new();
        for arg in self.arguments() {
            let Some(value) = given.get(key(arg)) else {
                continue;
            };
            let invalid = || usage_error(&format!("{INVALID_VALUE} ({})", key(arg)));
            if let Some(index) = arg.get_index() {
                positionals.push((index, scalar(value).ok_or_else(invalid)?));
                continue;
            }
            let flag = match (arg.get_long(), arg.get_short()) {
                (Some(long), _) => format!("--{long}"),
                (None, Some(short)) => format!("-{short}"),
                (None, None) => return Err(invalid()),
            };
            match arg.get_action() {
                ArgAction::SetTrue | ArgAction::SetFalse => {
                    if value.as_bool().ok_or_else(invalid)? {
                        options.push(flag);
                    }
                }
                _ if values_per_use(arg) > 1 => {
                    let items = value.as_array().ok_or_else(invalid)?;
                    if items.len() != values_per_use(arg) {
                        return Err(invalid());
                    }
                    options.push(flag);
                    for item in items {
                        // Passed as a separate word, so it must not read as an option.
                        let item = scalar(item).filter(|item| !item.starts_with("--"));
                        options.push(item.ok_or_else(invalid)?);
                    }
                }
                ArgAction::Append => {
                    for item in value.as_array().ok_or_else(invalid)? {
                        options.push(format!("{flag}={}", scalar(item).ok_or_else(invalid)?));
                    }
                }
                _ => options.push(format!("{flag}={}", scalar(value).ok_or_else(invalid)?)),
            }
        }
        positionals.sort_by_key(|(index, _)| *index);

        let mut argv: Vec<OsString> = self.path.iter().map(OsString::from).collect();
        let mut pinned = OsString::from("--db=");
        pinned.push(db);
        argv.push(pinned);
        argv.extend(options.into_iter().map(OsString::from));
        if !positionals.is_empty() {
            argv.push("--".into());
            argv.extend(positionals.into_iter().map(|(_, value)| value.into()));
        }
        Ok(argv)
    }

    /// Takes `book` from the registry when it holds one business.
    fn fill_book(&self, given: &mut Map<String, Value>, db: &Path) {
        if !given.contains_key("book")
            && self.path[0] != "business"
            && let Some(number) = only_business(db)
        {
            given.insert("book".to_owned(), number.into());
        }
    }
}

/// A registry that is missing or unreadable is left for the command itself to report.
fn only_business(db: &Path) -> Option<String> {
    if !db.is_file() {
        return None;
    }
    match BusinessDb::open(db)
        .ok()?
        .list_businesses()
        .ok()?
        .as_slice()
    {
        [business] => Some(business.number.to_string()),
        _ => None,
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

fn usage_error(message: &str) -> String {
    format!("שגיאה: {message}")
}

/// The property name of an argument: its long flag, or its id when positional.
fn key(arg: &Arg) -> &str {
    arg.get_long().unwrap_or(arg.get_id().as_str())
}

fn values_per_use(arg: &Arg) -> usize {
    arg.get_num_args()
        .map_or(1, |range| range.max_values().max(1))
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn value_type(arg: &Arg) -> &'static str {
    let id = arg.get_value_parser().type_id();
    let integers = [
        TypeId::of::<i32>(),
        TypeId::of::<i64>(),
        TypeId::of::<u8>(),
        TypeId::of::<u16>(),
        TypeId::of::<u32>(),
        TypeId::of::<u64>(),
        TypeId::of::<usize>(),
    ];
    if integers.iter().any(|integer| id == *integer) {
        "integer"
    } else {
        "string"
    }
}

fn schema(arg: &Arg) -> Value {
    let mut item = json!({ "type": value_type(arg) });
    let choices: Vec<String> = arg
        .get_possible_values()
        .iter()
        .map(|choice| choice.get_name().to_owned())
        .collect();
    let mut schema = match arg.get_action() {
        ArgAction::SetTrue | ArgAction::SetFalse => json!({ "type": "boolean" }),
        action => {
            if !choices.is_empty() {
                item["enum"] = choices.into();
            }
            let size = values_per_use(arg);
            if size > 1 {
                json!({ "type": "array", "items": item, "minItems": size, "maxItems": size })
            } else if matches!(action, ArgAction::Append) {
                json!({ "type": "array", "items": item })
            } else {
                item
            }
        }
    };
    if let Some(help) = arg.get_help() {
        schema["description"] = help.to_string().into();
    }
    schema
}
