//! The `auden item` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::item::Item;
use auden_core::money::{format_agorot, parse_agorot};
use auden_store::{BookDb, BusinessDb, StoreError};
use clap::{Args, Subcommand};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const SHOW_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";
const GROUP_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nפקודות:\n{subcommands}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum ItemCommand {
    /// הוספת כרטיס פריט
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> item add --number <מספר פריט> --name <שם> \
                          [אפשרויות]"
    )]
    Add(AddArgs),
    /// רשימת הפריטים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> item list [--search <טקסט>]"
    )]
    List {
        /// חיפוש לפי חלק ממספר הפריט, מהשם או מהמק"ט
        #[arg(long, value_name = "טקסט")]
        search: Option<String>,
    },
    /// פרטי פריט
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> item show <מספר פריט>"
    )]
    Show {
        /// מספר הפריט
        #[arg(value_name = "מספר פריט")]
        number: u32,
    },
    /// קבוצות פריטים
    #[command(
        subcommand,
        help_template = GROUP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> item group <פקודה>"
    )]
    Group(GroupCommand),
}

#[derive(Subcommand)]
pub enum GroupCommand {
    /// הוספת קבוצת פריטים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> item group add --name <שם>"
    )]
    Add {
        /// שם הקבוצה
        #[arg(long, value_name = "שם")]
        name: String,
    },
    /// רשימת קבוצות הפריטים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> item group list"
    )]
    List,
}

#[derive(Args)]
pub struct AddArgs {
    /// מספר הפריט
    #[arg(long, value_name = "מספר פריט")]
    number: u32,
    /// שם הפריט
    #[arg(long, value_name = "שם")]
    name: String,
    /// מק"ט
    #[arg(
        long,
        value_name = "מק\"ט",
        default_value = "",
        hide_default_value = true
    )]
    part_number: String,
    /// יחידת מידה
    #[arg(
        long,
        value_name = "יחידה",
        default_value = "",
        hide_default_value = true
    )]
    unit: String,
    /// עלות בשקלים
    #[arg(
        long,
        value_name = "סכום",
        default_value = "0",
        hide_default_value = true
    )]
    cost: String,
    /// מחיר מכירה בשקלים, לפני מע"מ
    #[arg(
        long,
        value_name = "סכום",
        default_value = "0",
        hide_default_value = true
    )]
    price: String,
    /// קוד מע"מ
    #[arg(long, value_name = "קוד")]
    vat_code: Option<u32>,
    /// מספר קבוצת הפריטים
    #[arg(long, value_name = "מספר קבוצה")]
    group: Option<u32>,
    /// הפריט אינו פעיל
    #[arg(long)]
    inactive: bool,
}

impl AddArgs {
    fn into_item(self) -> Result<Item, CliError> {
        Ok(Item {
            number: self.number,
            name: self.name,
            part_number: self.part_number,
            unit: self.unit,
            cost: parse_agorot(&self.cost)?,
            price: parse_agorot(&self.price)?,
            vat_code: self.vat_code,
            group: self.group,
            active: !self.inactive,
        })
    }
}

pub fn run(command: ItemCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        ItemCommand::Add(args) => {
            let item = args.into_item()?;
            book.add_item(&item)?;
            println!("הפריט נוסף, מספר {}", item.number);
        }
        ItemCommand::List { search } => {
            let items = book.search_items(search.as_deref().unwrap_or_default())?;
            if items.is_empty() {
                println!("לא נמצאו פריטים");
            }
            for item in items {
                println!(
                    "{} | {} | {} | {} | {} | {}",
                    item.number,
                    item.name,
                    item.part_number,
                    item.unit,
                    format_agorot(item.price),
                    if item.active {
                        "פעיל"
                    } else {
                        "לא פעיל"
                    },
                );
            }
        }
        ItemCommand::Show { number } => show(&book, number)?,
        ItemCommand::Group(GroupCommand::Add { name }) => {
            let id = book.add_item_group(&name)?;
            println!("הקבוצה נוספה, מספר {id}");
        }
        ItemCommand::Group(GroupCommand::List) => {
            let groups = book.list_item_groups()?;
            if groups.is_empty() {
                println!("לא נמצאו קבוצות פריטים");
            }
            for group in groups {
                println!("{} | {}", group.id, group.name);
            }
        }
    }
    Ok(())
}

fn show(book: &BookDb, number: u32) -> Result<(), CliError> {
    let item = book.find_item(number)?;
    let group = match item.group {
        Some(id) => book
            .list_item_groups()?
            .into_iter()
            .find(|group| group.id == id)
            .map_or_else(String::new, |group| format!("{id} {}", group.name)),
        None => String::new(),
    };
    let fields = [
        ("מספר פריט", item.number.to_string()),
        ("שם", item.name),
        ("מק\"ט", item.part_number),
        ("יחידה", item.unit),
        ("עלות", format_agorot(item.cost)),
        ("מחיר מכירה", format_agorot(item.price)),
        (
            "קוד מע\"מ",
            item.vat_code.map_or_else(String::new, |c| c.to_string()),
        ),
        ("קבוצה", group),
        ("פעיל", if item.active { "כן" } else { "לא" }.to_owned()),
    ];
    for (label, value) in fields {
        println!("{label}: {value}");
    }
    Ok(())
}
