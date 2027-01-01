//! The tool registry: one tool per leaf command of the CLI, derived from its clap definition,
//! each with a permission class. The MCP server, the command line and the UI share it.

use std::any::TypeId;
use std::ffi::OsString;
use std::path::Path;

use auden_store::BusinessDb;
use clap::{Arg, ArgAction, Command};
use serde_json::{Map, Value, json};

/// The CLI's registry option, set by the server and never by a tool call.
const DB_ARG: &str = "db";
const PINNED_DB: &str = "מסד הנתונים נקבע בהפעלת השרת, אי אפשר לבחור אותו בקריאה (db)";

const UNKNOWN_ARGUMENT: &str = "אפשרות לא מוכרת";
const INVALID_VALUE: &str = "ערך לא תקין";

/// What the AI may do with a command. A command is classed by the strongest thing any of its
/// options lets it do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Permission {
    /// Changes nothing.
    Read,
    /// Suggests changes and writes nothing.
    Proposal,
    /// Writes only drafts.
    Draft,
    /// Writes to the books.
    Ledger,
    /// Not for the AI.
    #[default]
    Blocked,
}

/// Commands that change nothing and touch no file.
const READ: &str = "
    business_list business_show customer_list customer_show item_list item_show item_group_list
    project_list card_lines card_check account_list journal_list journal_show
    report_ledger report_trial-balance report_pnl report_budget report_budget-comparative
    report_budget-monthly report_balance-sheet report_bank-recon report_card-match
    report_customer-balance report_supplier-balance report_aging report_open-docs
    report_due-docs report_debt-aging report_vat report_vat-comparative report_vat-summary
    report_withholding report_sales report_profit report_project report_checks
    report_find-entries report_find-bank report_advances report_purchases report_collections
    report_sort-code-index report_account-index report_continuity report_interest report_drafts
    report_imported-docs report_imported-journal
    fx_rate_list fx_code_list cash_list cash_summary cashbook_list cashbook_find
    doc_report doc_list doc_open doc_show expense_list retainer_list
    receipt_list receipt_report receipt_donations
    allocation_list allocation_show allocation_thresholds bank_list bank_page
    deposit_list deposit_report deposit_show bank_group_list
";

/// No command is limited to suggesting: `card auto` writes with `--apply`.
const PROPOSAL: &str = "";

/// No command is limited to drafts: `journal post` posts unless `--draft` is given.
const DRAFT: &str = "";

const LEDGER: &str = "
    customer_add customer_edit item_add item_group_add project_add card_match card_auto
    account_add account_sort-code budget_set journal_post journal_edit opening_set
    fx_rate_set fx_code_add cash_add cashbook_edit check_due-date doc_note doc_close-manual
    expense_add expense_edit expense_allocation import-decl_add retainer_add allocation_set
    bank_add bank_row bank_match bank_group_create deposit_bank deposit_add
";

/// Issuing, cancelling, deleting, period and year close and reopen, settings, users, backup,
/// import and commands that read or write files.
const BLOCKED: &str = "
    business_add book_path book_init
    card_unmatch journal_delete journal_release journal_reverse journal_correct
    opening_close opening_reopen period_close period_reopen
    report_system-1000
    doc_add doc_convert doc_from-payment doc_batch doc_copy doc_issue doc_print doc_credit
    doc_reopen doc_cancel doc_settings doctype_list doctype_set expense_accounts
    self-invoice_add retainer_run
    receipt_add receipt_print receipt_cancel receipt_copy receipt_settings_set
    receipt_settings_remove receipt_settings_list receipt_settings_section46-until
    allocation_decide allocation_set-threshold
    bank_import bank_undo bank_unmatch bank_group_undo deposit_cancel deposit_copy
    settings_show settings_set settings_institution_show settings_institution_set
    settings_home_show settings_home_set settings_code_add settings_code_update
    settings_code_list settings_sort-code_add settings_sort-code_update settings_sort-code_list
    settings_doctype_list settings_doctype_set settings_cheques_add settings_cheques_update
    settings_cheques_list settings_print_set settings_print_show settings_mail_set
    settings_mail_show settings_israel-invoices_set settings_israel-invoices_show
    settings_israel-invoices_reset
    user_add user_list user_deactivate role_add role_list role_grant
    backup_create backup_restore backup_list backup_verify
    maintenance_foreign-export maintenance_foreign-import maintenance_pc-export
    maintenance_pc-import maintenance_transfer-cards maintenance_transfer-items
    maintenance_import-accounts maintenance_import-items maintenance_import-documents
    maintenance_import-receipts maintenance_printer_list maintenance_printer_set
    maintenance_printer_show maintenance_utility_check maintenance_utility_compact
    maintenance_year-transfer maintenance_ui-layout_show maintenance_ui-layout_set
    maintenance_ui-layout_reset
    import_scan import_preview import_map import_template_list import_template_show
    import_run import_list import_show import_undo
    export_ledger export_card-match export_trial-balance export_customers export_pnl export_vat
    export_donations export_aging
    ai_settings ai_key ai_log ai_actions ai_run
";

const CLASSES: [(Permission, &str); 5] = [
    (Permission::Read, READ),
    (Permission::Proposal, PROPOSAL),
    (Permission::Draft, DRAFT),
    (Permission::Ledger, LEDGER),
    (Permission::Blocked, BLOCKED),
];

/// The class written down for a tool, or `None` when nobody classed it.
fn classified(name: &str) -> Option<Permission> {
    CLASSES
        .into_iter()
        .find(|(_, names)| names.split_whitespace().any(|listed| listed == name))
        .map(|(class, _)| class)
}

pub struct Tool {
    path: Vec<String>,
    command: Command,
}

/// Every runnable command of the CLI, in the order of its help.
pub fn all() -> Vec<Tool> {
    let mut tools = Vec::new();
    collect(&crate::command(), &mut Vec::new(), &mut tools);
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

    /// Blocked unless the command is classed otherwise.
    pub fn permission(&self) -> Permission {
        classified(&self.name()).unwrap_or_default()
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

    /// The CLI command line equivalent to `arguments`, on the registry `db`.
    pub fn argv(&self, arguments: &Value, db: &Path) -> Result<Vec<OsString>, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_leaf_command_has_a_permission_class() {
        let names: Vec<String> = all().iter().map(Tool::name).collect();
        let unclassed: Vec<_> = names
            .iter()
            .filter(|name| classified(name).is_none())
            .collect();
        assert!(unclassed.is_empty(), "no permission class: {unclassed:?}");

        // And the lists name real commands, each once.
        let listed: Vec<_> = CLASSES
            .iter()
            .flat_map(|(_, list)| list.split_whitespace())
            .collect();
        for name in &listed {
            assert!(names.iter().any(|known| known == name), "{name}");
        }
        assert_eq!(listed.len(), names.len());
    }

    #[test]
    fn dangerous_commands_are_blocked() {
        for tool in all() {
            let name = tool.name();
            let group = name.split('_').next().unwrap_or_default();
            let groups = [
                "ai", "settings", "user", "role", "backup", "import", "export", "period",
            ];
            let verbs = [
                "issue", "cancel", "delete", "close", "reopen", "import", "export",
            ];
            let last = name.rsplit('_').next().unwrap_or_default();
            if groups.contains(&group) || verbs.contains(&last) {
                assert_eq!(tool.permission(), Permission::Blocked, "{name}");
            }
        }
        assert_eq!(classified("no_such"), None);
        assert_eq!(Permission::default(), Permission::Blocked);
    }
}
