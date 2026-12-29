//! The `auden customer` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::customer::Customer;
use auden_store::{BusinessDb, CustomerCard, StoreError};
use clap::{Args, Subcommand};

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const SHOW_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum CustomerCommand {
    /// הוספת כרטיס לקוח או ספק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> customer add --name <שם> --type <סוג> [אפשרויות]"
    )]
    Add(AddArgs),
    /// רשימת הלקוחות והספקים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> customer list [--search <טקסט>]"
    )]
    List {
        /// חיפוש לפי חלק משם, ת"ז או ח.פ, עיר, איש קשר, טלפון או דוא"ל
        #[arg(long, value_name = "טקסט")]
        search: Option<String>,
    },
    /// פרטי כרטיס
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> customer show <מספר כרטיס>"
    )]
    Show {
        /// מספר הכרטיס
        #[arg(value_name = "מספר כרטיס")]
        id: i64,
    },
}

#[derive(Args)]
pub struct AddArgs {
    /// שם הלקוח או הספק
    #[arg(long, value_name = "שם")]
    name: String,
    /// סוג: לקוח, ספק, שניהם
    #[arg(long = "type", value_name = "סוג")]
    kind: String,
    /// ת"ז או ח.פ
    #[arg(long = "id-number", value_name = "מספר")]
    tax_id: Option<String>,
    /// כתובת
    #[arg(
        long,
        value_name = "כתובת",
        default_value = "",
        hide_default_value = true
    )]
    address: String,
    /// עיר
    #[arg(
        long,
        value_name = "עיר",
        default_value = "",
        hide_default_value = true
    )]
    city: String,
    /// איש קשר
    #[arg(long, value_name = "שם", default_value = "", hide_default_value = true)]
    contact: String,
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
    /// תנאי תשלום בימים
    #[arg(
        long,
        value_name = "ימים",
        default_value_t = 0,
        hide_default_value = true
    )]
    payment_days: u16,
    /// אחוז ניכוי מס במקור
    #[arg(
        long,
        value_name = "אחוז",
        default_value = "0",
        hide_default_value = true
    )]
    withholding: String,
    /// הכרטיס אינו פעיל
    #[arg(long)]
    inactive: bool,
}

impl AddArgs {
    fn into_customer(self) -> Result<Customer, StoreError> {
        Ok(Customer {
            name: self.name,
            kind: self.kind.parse()?,
            tax_id: self.tax_id.map(|value| value.parse()).transpose()?,
            address: self.address,
            city: self.city,
            contact: self.contact,
            phone: self.phone,
            email: self.email,
            payment_days: self.payment_days,
            withholding: self.withholding.parse()?,
            active: !self.inactive,
        })
    }
}

pub fn run(command: CustomerCommand, db_path: &Path, business: &str) -> Result<(), StoreError> {
    let book = BusinessDb::open(db_path)?.open_book(&business.parse()?)?;
    match command {
        CustomerCommand::Add(args) => {
            let id = book.add_customer(&args.into_customer()?)?;
            println!("הכרטיס נוסף, מספר {id}");
        }
        CustomerCommand::List { search } => {
            let cards = book.search_customers(search.as_deref().unwrap_or_default())?;
            if cards.is_empty() {
                println!("לא נמצאו כרטיסים");
            }
            for CustomerCard { id, customer } in cards {
                println!(
                    "{id} | {} | {} | {}",
                    customer.name,
                    customer.kind.label(),
                    active_label(customer.active),
                );
            }
        }
        CustomerCommand::Show { id } => print_details(&book.find_customer(id)?),
    }
    Ok(())
}

fn active_label(active: bool) -> &'static str {
    if active { "פעיל" } else { "לא פעיל" }
}

fn print_details(card: &CustomerCard) {
    let customer = &card.customer;
    let id = card.id.to_string();
    let payment_days = customer.payment_days.to_string();
    let withholding = format!("{}%", customer.withholding);
    let fields = [
        ("מספר כרטיס", id.as_str()),
        ("שם", &customer.name),
        ("סוג", customer.kind.label()),
        (
            "ת\"ז או ח.פ",
            customer.tax_id.as_ref().map_or("", |id| id.as_str()),
        ),
        ("כתובת", &customer.address),
        ("עיר", &customer.city),
        ("איש קשר", &customer.contact),
        ("טלפון", &customer.phone),
        ("דוא\"ל", &customer.email),
        ("תנאי תשלום בימים", &payment_days),
        ("ניכוי מס במקור", &withholding),
        ("פעיל", if customer.active { "כן" } else { "לא" }),
    ];
    for (label, value) in fields {
        println!("{label}: {value}");
    }
}
