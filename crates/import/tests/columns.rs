use auden_core::account::Side;
use auden_import::columns::{
    ColumnMapping, Entity, Field, MappingError, Options, detect, sheet_of, signature,
};
use auden_import::table::{Cell, Format, HebrewOrder, Row, Sheet, Workbook};

fn cell(text: &str) -> Cell {
    match text {
        "" => Cell::Empty,
        text => Cell::Text(text.to_owned()),
    }
}

fn sheet(columns: &[&str], rows: &[&[&str]]) -> Sheet {
    Sheet {
        name: String::new(),
        header: (!columns.is_empty()).then_some(1),
        columns: columns.iter().map(|&c| c.to_owned()).collect(),
        rows: rows
            .iter()
            .zip(2..)
            .map(|(cells, number)| Row {
                number,
                cells: cells.iter().map(|c| cell(c)).collect(),
            })
            .collect(),
        summary_lines: Vec::new(),
        date_columns: Vec::new(),
    }
}

fn options() -> Options {
    Options {
        fingerprint: "f".to_owned(),
        year: Some(2026),
        vat_rate: 1800,
    }
}

/// The header rows of the seven legacy templates.
const TEMPLATES: [(Entity, &str); 7] = [
    (
        Entity::Cards,
        "cust_id|cust_lname|cust_fname|street1|city1|zipcode1|p_o_b1|contact1|contact2|contact3|\
         street2|city2|zipcode2|p_o_b2|status_id|nmb_rate|nmb_enddate|pymnt_trm|open_date|id_number|\
         osek_num|commnts|cartis_code_id|pre1_phone|pre2_phone|phone1|phone2|fax1|mam_code",
    ),
    (
        Entity::Journal,
        "קוד מיון|חשבון חובה|חשבון זכות|קוד מטבע|שער חליפין|₪ כולל מע\"מ|$ כולל מע\"מ|\
         תאריך אסמכתא|תאריך ערך|אסמכתא 1|אסמכתא 2|פרטים|קוד פרוייקט|ע.מ / ת.ז.",
    ),
    (
        Entity::Documents,
        "hen_kabala_type|trnsfr_date|issu_date|hen_type|item_part_num|item_name|item_qtt|\
         item_price|ttl_line|cust_id|cust_lname|cust_fname|street|city|inernal_num|due_date|\
         pmnt_type|check_num|bank_code|snif_num|hen_bank_num|mtc|mtc_rate|mtc_item_price|\
         sort_code|internal_order|price_bruto|id_number|project_id",
    ),
    (
        Entity::Items,
        "item_num|item_name|item_part_num|item_serial_num|item_cost_$|item_cost_nis|\
         item_rev_prcentg|mtc_code|mtc_rate|item_sale_$|item_sale_nis|itm_qnt_out|itm_qnt_in|\
         itm_qnt|string1|num1|int1|int2|date1|sapak",
    ),
    (
        Entity::Items,
        "מספר פריט|שם פריט|מחיר עלות $|מחיר עלות ₪|% רווח|מטבע|שער חליפין|מחיר מכירה $|מחיר מכירה ₪",
    ),
    (Entity::StockCount, "מחסן|מספר פריט|יתרה לפי ספירת מלאי"),
    (Entity::Bank, "מס' שורה|תאריך|חובה|זכות|אסמכתא|פרטים"),
];

#[test]
fn every_legacy_template_maps_its_required_fields() {
    for (entity, header) in TEMPLATES {
        let columns: Vec<&str> = header.split('|').collect();
        // The templates explain each column under its header.
        let notes = vec!["number(9,0)"; columns.len()];
        let table = sheet(&columns, &[&notes]);
        let found = detect(&table);
        assert_eq!(found.entity, entity, "{header}");
        assert!(found.confidence >= 50, "{header}: {}", found.confidence);
        let mapping = ColumnMapping::propose(&table, entity);
        assert_eq!(mapping.missing(), Vec::<String>::new(), "{header}");
    }
}

#[test]
fn a_headerless_table_is_left_for_manual_mapping() {
    let book = Workbook {
        format: Format::Xlsx,
        hebrew: HebrewOrder::Logical,
        sheets: vec![sheet(&[], &[&["01/02/2026", "10", "x"]])],
    };
    let table = sheet_of(&book).unwrap();
    assert!(detect(table).confidence < 40);
    assert_eq!(signature(table), None);
    let mut mapping = ColumnMapping::propose(table, Entity::Bank);
    assert!(mapping.columns.iter().all(|c| c.field.is_none()));
    mapping.set(0, Some(Field::Date));
    mapping.set(1, Some(Field::Amount));
    let built = mapping.build(table, &options()).unwrap();
    assert_eq!(built.statement[0].amount, 1000);
}

#[test]
fn an_unknown_column_stays_open_with_candidates() {
    let table = sheet(&["תאריך התשלום", "סכום"], &[&["01/02/2026", "5"]]);
    let mapping = ColumnMapping::propose(&table, Entity::Bank);
    assert_eq!(mapping.columns[0].field, None);
    assert_eq!(mapping.columns[0].candidates.first(), Some(&Field::Date));
}

#[test]
fn a_missing_required_field_blocks() {
    let table = sheet(&["תאריך", "אסמכתא"], &[&["01/02/2026", "1"]]);
    let mapping = ColumnMapping::propose(&table, Entity::Bank);
    let error = mapping.build(&table, &options()).unwrap_err();
    let MappingError::Missing(fields) = &error;
    assert_eq!(fields.len(), 1);
    assert!(error.to_string().contains("סכום"));
}

#[test]
fn a_signed_column_and_a_pair_give_the_same_batch() {
    let signed = sheet(
        &["תאריך", "אסמכתא", "חשבון", "סכום"],
        &[
            &["05/03/2026", "7", "100", "250.50"],
            &["05/03/2026", "7", "800", "-250.50"],
        ],
    );
    let pair = sheet(
        &["תאריך", "אסמכתא", "חשבון", "חובה", "זכות"],
        &[
            &["05/03/2026", "7", "100", "250.50", ""],
            &["05/03/2026", "7", "800", "", "250.50"],
        ],
    );
    let build = |table: &Sheet, entity| {
        ColumnMapping::propose(table, entity)
            .build(table, &options())
            .unwrap()
    };
    let journal = build(&signed, Entity::Journal);
    assert!(journal.issues.is_empty(), "{:?}", journal.issues);
    assert!(journal.batch.validate().is_empty());
    assert_eq!(journal.batch.entries[0].value.lines[0].side, Side::Debit);
    assert_eq!(journal.batch, build(&pair, Entity::Journal).batch);
    assert_eq!(
        build(&signed, Entity::Openings).batch,
        build(&pair, Entity::Openings).batch
    );
}

#[test]
fn bank_credit_is_money_in_and_can_be_reversed() {
    let table = sheet(&["תאריך", "חובה", "זכות"], &[&["05/03/2026", "", "10"]]);
    let mut mapping = ColumnMapping::propose(&table, Entity::Bank);
    let amount = |m: &ColumnMapping| m.build(&table, &options()).unwrap().statement[0].amount;
    assert_eq!(amount(&mapping), 1000);
    mapping.reversed = true;
    assert_eq!(amount(&mapping), -1000);
}

#[test]
fn document_rows_become_documents_and_receipts() {
    let columns = [
        "hen_kabala_type",
        "inernal_num",
        "issu_date",
        "cust_id",
        "cust_lname",
        "item_name",
        "item_qtt",
        "item_price",
        "ttl_line",
        "pmnt_type",
    ];
    let table = sheet(
        &columns,
        &[
            &[
                "1",
                "5",
                "01/02/2026",
                "9",
                "לוי",
                "א",
                "2",
                "50",
                "100",
                "",
            ],
            &["1", "5", "01/02/2026", "9", "לוי", "ב", "1", "10", "10", ""],
            &[
                "2",
                "3",
                "02/02/2026",
                "9",
                "לוי",
                "",
                "",
                "",
                "129.80",
                "2",
            ],
        ],
    );
    let built = ColumnMapping::propose(&table, Entity::Documents)
        .build(&table, &options())
        .unwrap();
    assert!(built.issues.is_empty(), "{:?}", built.issues);
    assert!(built.batch.validate().is_empty());
    assert_eq!(built.batch.customers.len(), 1);
    assert_eq!(built.batch.documents[0].value.total, 12_980);
    assert_eq!(built.batch.receipts[0].value.payments[0].amount, 12_980);
}

#[test]
fn an_unreadable_value_is_an_issue_on_its_row() {
    let table = sheet(&["מספר פריט", "שם פריט"], &[&["abc", "ברז"]]);
    let built = ColumnMapping::propose(&table, Entity::Items)
        .build(&table, &options())
        .unwrap();
    assert_eq!(built.issues[0].key, "row 2");
    assert!(built.batch.items.is_empty());
}
