//! The `auden business` subcommands.

use std::path::Path;

use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_store::{BusinessDb, StoreError};
use clap::{Args, Subcommand};

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const SHOW_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum BusinessCommand {
    /// הוספת עסק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden business add --name <שם> --number <מספר> --type <סוג> [אפשרויות]"
    )]
    Add(AddArgs),
    /// רשימת העוסקים
    #[command(help_template = OPTIONS_TEMPLATE, override_usage = "auden business list")]
    List,
    /// פרטי עסק
    #[command(help_template = SHOW_TEMPLATE, override_usage = "auden business show <מספר>")]
    Show {
        /// מס' עוסק או ח.פ
        #[arg(value_name = "מספר")]
        number: String,
    },
}

#[derive(Args)]
pub struct AddArgs {
    /// שם העסק
    #[arg(long, value_name = "שם")]
    name: String,
    /// מס' עוסק או ח.פ
    #[arg(long, value_name = "מספר")]
    number: String,
    /// סוג עוסק: מורשה, פטור, חברה
    #[arg(long = "type", value_name = "סוג")]
    kind: String,
    /// כתובת
    #[arg(
        long,
        value_name = "כתובת",
        default_value = "",
        hide_default_value = true
    )]
    address: String,
    /// טלפון
    #[arg(
        long,
        value_name = "טלפון",
        default_value = "",
        hide_default_value = true
    )]
    phone: String,
    /// דוא"ל
    #[arg(
        long,
        value_name = "דוא\"ל",
        default_value = "",
        hide_default_value = true
    )]
    email: String,
    /// שנת התחלה
    #[arg(long, value_name = "שנה")]
    year: Option<u16>,
    /// העסק אינו פעיל
    #[arg(long)]
    inactive: bool,
    /// מצב מע"מ: חייב, פטור (ברירת המחדל לפי סוג העוסק)
    #[arg(long, value_name = "מצב")]
    vat: Option<String>,
}

impl AddArgs {
    fn into_business(self) -> Result<Business, StoreError> {
        let kind: BusinessType = self.kind.parse()?;
        let vat_status = match self.vat {
            Some(value) => value.parse::<VatStatus>()?,
            None => kind.default_vat_status(),
        };
        Ok(Business {
            number: BusinessNumber::parse(&self.number, kind)?,
            name: self.name,
            kind,
            address: self.address,
            phone: self.phone,
            email: self.email,
            start_year: self.year,
            active: !self.inactive,
            vat_status,
        })
    }
}

pub fn run(command: BusinessCommand, db_path: &Path) -> Result<(), StoreError> {
    let db = BusinessDb::open(db_path)?;
    match command {
        BusinessCommand::Add(args) => {
            let business = args.into_business()?;
            db.add_business(&business)?;
            println!("העסק נוסף, מספר {}", business.number);
        }
        BusinessCommand::List => {
            let businesses = db.list_businesses()?;
            if businesses.is_empty() {
                println!("אין עסקים ברשימה");
            }
            for business in businesses {
                println!(
                    "{} | {} | {} | {}",
                    business.number,
                    business.name,
                    business.kind.label(),
                    if business.active {
                        "פעיל"
                    } else {
                        "לא פעיל"
                    },
                );
            }
        }
        BusinessCommand::Show { number } => print_details(&db.find_business(&number.parse()?)?),
    }
    Ok(())
}

fn print_details(business: &Business) {
    let start_year = business
        .start_year
        .map(|year| year.to_string())
        .unwrap_or_default();
    let active = if business.active { "כן" } else { "לא" };
    let fields = [
        ("שם העסק", business.name.as_str()),
        ("מס' עוסק או ח.פ", business.number.as_str()),
        ("סוג עוסק", business.kind.label()),
        ("כתובת", &business.address),
        ("טלפון", &business.phone),
        ("דוא\"ל", &business.email),
        ("שנת התחלה", &start_year),
        ("פעיל", active),
        ("מצב מע\"מ", business.vat_status.label()),
    ];
    for (label, value) in fields {
        println!("{label}: {value}");
    }
}
