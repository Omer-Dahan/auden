//! The Hebrew and English column names of each entity, in the form [`super::normalize`] gives.
//! Within a field the order is the priority: the first name found wins.

use super::{Entity, Field};

type Words = &'static [(Field, &'static [&'static str])];

const DATE: &[&str] = &["תאריך", "תאריך ערך", "date", "תאריך תנועה", "value date"];
const AMOUNT: &[&str] = &["סכום", "amount", "סהכ"];
const DEBIT: &[&str] = &["חובה", "debit"];
const CREDIT: &[&str] = &["זכות", "credit"];
const REFERENCE: &[&str] = &["אסמכתא", "אסמכתא 1", "reference", "ref", "אסמכתה"];
const DESCRIPTION: &[&str] = &["תיאור", "פרטים", "description", "תאור"];
const CUSTOMER: &[&str] = &["cust id", "מספר לקוח", "מס לקוח", "customer id"];
const CUSTOMER_NAME: &[&str] = &[
    "cust lname",
    "שם לקוח",
    "שם הלקוח",
    "customer name",
    "customer",
];
const ACCOUNT: &[&str] = &["חשבון", "מספר חשבון", "קוד חשבון", "account", "כרטיס"];

const ACCOUNTS: Words = &[
    (
        Field::AccountCode,
        &[
            "קוד חשבון",
            "מספר חשבון",
            "מס חשבון",
            "account code",
            "account number",
            "account",
        ],
    ),
    (
        Field::AccountName,
        &["שם חשבון", "שם החשבון", "account name", "שם"],
    ),
    (
        Field::AccountKind,
        &["סוג חשבון", "סוג", "account type", "type"],
    ),
    (Field::SortCode, &["קוד מיון", "sort code"]),
];

const CARDS: Words = &[
    (
        Field::Code,
        &[
            "cust id",
            "מספר כרטיס",
            "מס כרטיס",
            "מספר לקוח",
            "מס לקוח",
            "מספר ספק",
            "customer id",
            "code",
        ],
    ),
    (
        Field::Name,
        &[
            "cust lname",
            "שם",
            "שם לקוח",
            "שם ספק",
            "שם משפחה /עסק",
            "שם משפחה",
            "שם עסק",
            "name",
            "customer name",
        ],
    ),
    (Field::FirstName, &["cust fname", "שם פרטי", "first name"]),
    (Field::CardKind, &["סוג כרטיס", "לקוח/ספק", "card type"]),
    (
        Field::TaxId,
        &[
            "id number",
            "תז",
            "ת.ז",
            "ח.פ",
            "חפ",
            "מס תז",
            "עמ / תז",
            "ע.מ / ת.ז",
            "tax id",
        ],
    ),
    (
        Field::VatNumber,
        &[
            "osek num",
            "מס עוסק",
            "מספר עוסק",
            "עוסק מורשה",
            "vat number",
        ],
    ),
    (
        Field::Address,
        &[
            "street1",
            "street",
            "כתובת",
            "רחוב",
            "רחוב ומספר",
            "address",
        ],
    ),
    (Field::City, &["city1", "city", "עיר", "ישוב"]),
    (Field::Contact, &["contact1", "איש קשר", "contact"]),
    (
        Field::PhonePrefix,
        &["pre1 phone", "קידומת טלפון", "קידומת"],
    ),
    (Field::Phone, &["phone1", "טלפון", "phone", "נייד"]),
    (Field::Email, &["email", "e-mail", "דואל", "אימייל", "מייל"]),
    (
        Field::PaymentDays,
        &["pymnt trm", "תנאי אשראי", "ימי אשראי", "payment days"],
    ),
    (
        Field::Withholding,
        &[
            "nmb rate",
            "% נכוי מס במקור",
            "ניכוי מס במקור",
            "ניכוי במקור",
            "withholding",
        ],
    ),
    (
        Field::VatDealer,
        &["עוסק מורשה", "vat dealer", "vat-dealer"],
    ),
];

const OPENINGS: Words = &[
    (Field::Account, ACCOUNT),
    (
        Field::Amount,
        &["יתרת פתיחה", "opening balance", "יתרה", "סכום", "amount"],
    ),
    (Field::Debit, DEBIT),
    (Field::Credit, CREDIT),
    (Field::Year, &["שנה", "שנת מס", "year"]),
];

const JOURNAL: Words = &[
    (
        Field::Date,
        &[
            "תאריך אסמכתא",
            "תאריך",
            "date",
            "תאריך תנועה",
            "תאריך ערך",
            "value date",
        ],
    ),
    (Field::Amount, &["₪ כולל מעמ", "סכום", "amount", "סהכ"]),
    (Field::Debit, DEBIT),
    (Field::Credit, CREDIT),
    (Field::DebitAccount, &["חשבון חובה", "debit account"]),
    (Field::CreditAccount, &["חשבון זכות", "credit account"]),
    (Field::Account, ACCOUNT),
    (Field::Reference, REFERENCE),
    (Field::Description, DESCRIPTION),
    (
        Field::Project,
        &["קוד פרוייקט", "קוד פרויקט", "פרויקט", "project"],
    ),
    (Field::SortCode, &["קוד מיון", "sort code"]),
];

const DOCUMENTS: Words = &[
    (Field::RecordType, &["hen kabala type"]),
    (Field::DocType, &["hen type", "סוג מסמך", "document type"]),
    (
        Field::Number,
        &[
            "inernal num",
            "מספר מסמך",
            "מס מסמך",
            "מספר חשבונית",
            "document number",
            "invoice number",
        ],
    ),
    (
        Field::Date,
        &["issu date", "תאריך מסמך", "תאריך", "date", "trnsfr date"],
    ),
    (Field::DueDate, &["due date", "תאריך פרעון", "תאריך פירעון"]),
    (Field::Customer, CUSTOMER),
    (Field::Name, CUSTOMER_NAME),
    (Field::FirstName, &["cust fname", "שם פרטי"]),
    (Field::Address, &["street", "כתובת", "רחוב"]),
    (Field::City, &["city", "עיר"]),
    (Field::TaxId, &["id number", "ע.מ. / ת.ז", "תז", "ח.פ"]),
    (
        Field::ItemName,
        &["item name", "שם פריט", "תיאור", "פרטים", "description"],
    ),
    (Field::PartNumber, &["item part num", "מקט", "part number"]),
    (Field::Quantity, &["item qtt", "כמות", "quantity"]),
    (
        Field::UnitPrice,
        &["item price", "מחיר ליחידה", "מחיר", "unit price"],
    ),
    (
        Field::LineTotal,
        &["ttl line", "סכום שורה", "סהכ שורה", "line total"],
    ),
    (Field::Total, &["סהכ כולל מעמ", "סכום כולל מעמ", "total"]),
    (Field::SortCode, &["sort code", "קוד מיון"]),
    (Field::Project, &["project id", "קוד פרוייקט", "project"]),
    (
        Field::PaymentMethod,
        &["pmnt type", "סוג תשלום", "אמצעי תשלום", "payment method"],
    ),
    (
        Field::ChequeNumber,
        &["check num", "מס שיק", "מספר צק", "cheque number"],
    ),
    (Field::Bank, &["bank code", "קוד בנק"]),
    (Field::Branch, &["snif num", "מס סניף", "סניף", "branch"]),
];

const RECEIPTS: Words = &[
    (Field::Number, &["מספר קבלה", "מס קבלה", "receipt number"]),
    (Field::Date, DATE),
    (Field::Customer, CUSTOMER),
    (Field::Name, CUSTOMER_NAME),
    (Field::Amount, AMOUNT),
    (
        Field::PaymentMethod,
        &["סוג תשלום", "אמצעי תשלום", "payment method"],
    ),
    (Field::ChequeNumber, &["מספר צק", "מס שיק", "cheque number"]),
    (Field::Bank, &["קוד בנק", "bank code"]),
    (Field::Branch, &["מספר סניף", "סניף", "branch"]),
    (Field::DueDate, &["תאריך פרעון", "תאריך פירעון", "due date"]),
    (Field::Description, DESCRIPTION),
];

const ITEMS: Words = &[
    (
        Field::ItemNumber,
        &["item num", "מספר פריט", "מס פריט", "item number"],
    ),
    (
        Field::ItemName,
        &["item name", "שם פריט", "תאור פריט", "תיאור פריט"],
    ),
    (
        Field::PartNumber,
        &["item part num", "מקט", "מס קטלוגי", "part number"],
    ),
    (Field::Unit, &["יחידה", "יחידת מידה", "unit"]),
    (
        Field::Cost,
        &["item cost nis", "מחיר עלות ₪", "מחיר עלות", "עלות", "cost"],
    ),
    (
        Field::Price,
        &[
            "item sale nis",
            "מחיר מכירה ₪",
            "מחיר מכירה",
            "מחיר",
            "price",
        ],
    ),
];

const STOCK: Words = &[
    (Field::ItemNumber, &["מספר פריט", "item num", "item number"]),
    (
        Field::Stock,
        &[
            "יתרה לפי ספירת מלאי",
            "יתרה במלאי",
            "itm qnt",
            "יתרת מלאי",
            "stock",
        ],
    ),
];

const BANK: Words = &[
    (Field::Date, DATE),
    (Field::Amount, AMOUNT),
    (Field::Debit, DEBIT),
    (Field::Credit, CREDIT),
    (Field::Reference, REFERENCE),
    (Field::Description, DESCRIPTION),
];

pub(super) fn of(entity: Entity) -> Words {
    match entity {
        Entity::Accounts => ACCOUNTS,
        Entity::Cards => CARDS,
        Entity::Openings => OPENINGS,
        Entity::Journal => JOURNAL,
        Entity::Documents => DOCUMENTS,
        Entity::Receipts => RECEIPTS,
        Entity::Items => ITEMS,
        Entity::StockCount => STOCK,
        Entity::Bank => BANK,
    }
}

/// The fields whose presence speaks for this entity rather than another.
pub(super) fn telling(entity: Entity) -> &'static [Field] {
    use Field::*;
    match entity {
        Entity::Accounts => &[AccountCode, AccountName, AccountKind, SortCode],
        Entity::Cards => &[Name, TaxId, Phone, Address, City, Email, Code],
        Entity::Openings => &[Account, Amount, Year],
        Entity::Journal => &[DebitAccount, CreditAccount, Account, Reference],
        Entity::Documents => &[Number, DocType, Quantity, UnitPrice, LineTotal, Customer],
        Entity::Receipts => &[Number, PaymentMethod, ChequeNumber],
        Entity::Items => &[ItemNumber, ItemName, Price, Cost, Unit, PartNumber],
        Entity::StockCount => &[ItemNumber, Stock],
        Entity::Bank => &[Date, Debit, Credit, Amount, Description],
    }
}
