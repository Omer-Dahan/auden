//! Every fixture is built here, byte by byte where no writer exists.

use std::io::{Cursor, Write};
use std::path::PathBuf;

use auden_import::table::{
    Cell, DateBasis, DateOrder, Format, HebrewOrder, TableError, TextEncoding, Workbook, read,
};
use chrono::NaiveDate;
use rust_xlsxwriter::{ExcelDateTime, Format as CellFormat};
use tempfile::TempDir;

fn open(name: &str, bytes: &[u8]) -> Result<Workbook, TableError> {
    let folder = TempDir::new().unwrap();
    let path: PathBuf = folder.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    read(&path)
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

#[derive(Clone, Copy)]
enum Set {
    Utf8,
    Bom,
    Windows,
    Dos,
    Iso,
}

fn encode(text: &str, set: Set) -> Vec<u8> {
    let single = |first: u8| {
        text.chars()
            .map(|c| match c {
                'א'..='ת' => first + (u32::from(c) - u32::from('א')) as u8,
                c => {
                    assert!(c.is_ascii(), "{c}");
                    c as u8
                }
            })
            .collect()
    };
    match set {
        Set::Utf8 => text.as_bytes().to_vec(),
        Set::Bom => [b"\xEF\xBB\xBF", text.as_bytes()].concat(),
        Set::Windows | Set::Iso => single(0xE0),
        Set::Dos => single(0x80),
    }
}

fn texts(row: &[Cell]) -> Vec<String> {
    row.iter().map(Cell::text).collect()
}

#[test]
fn every_encoding_and_delimiter_gives_the_same_table() {
    let logical = [
        ["שם לקוח", "עיר", "יתרה"],
        ["אברהם כהן", "ירושלים", "(1,250.50)"],
        ["חיים (בן) לוין 12", "רמת גן", "300"],
    ];
    let visual = [
        ["חוקל םש", "ריע", "הרתי"],
        ["ןהכ םהרבא", "םילשורי", "(1,250.50)"],
        ["12 ןיול (ןב) םייח", "ןג תמר", "300"],
    ];
    let sets = [
        (Set::Utf8, TextEncoding::Utf8),
        (Set::Bom, TextEncoding::Utf8Bom),
        (Set::Windows, TextEncoding::Windows1255),
        (Set::Dos, TextEncoding::Cp862),
        (Set::Iso, TextEncoding::Windows1255),
    ];
    for (set, encoding) in sets {
        for delimiter in [',', ';', '\t'] {
            for (lines, order) in [
                (logical, HebrewOrder::Logical),
                (visual, HebrewOrder::Visual),
            ] {
                let text: String = lines
                    .iter()
                    .map(|line| {
                        let fields = line.map(|field| {
                            if field.contains(delimiter) {
                                format!("\"{field}\"")
                            } else {
                                field.to_owned()
                            }
                        });
                        fields.join(&delimiter.to_string()) + "\r\n"
                    })
                    .collect();
                let book = open("a.csv", &encode(&text, set)).unwrap();
                assert_eq!(
                    book.format,
                    Format::Delimited {
                        delimiter,
                        encoding
                    }
                );
                assert_eq!(book.hebrew, order);
                let sheet = book.table().unwrap();
                assert_eq!(sheet.columns, logical[0]);
                assert_eq!(texts(&sheet.rows[0].cells), logical[1]);
                assert_eq!(texts(&sheet.rows[1].cells), logical[2]);
                assert_eq!(sheet.rows[0].cells[2].agorot(), Some(-125_050));
            }
        }
    }
}

#[test]
fn an_iso_only_byte_names_the_set() {
    let mut bytes = encode("שם,עיר\nדן,חיפה\n", Set::Iso);
    bytes.extend_from_slice(b"\xDF,a\n");
    let book = open("a.txt", &bytes).unwrap();
    assert!(matches!(
        book.format,
        Format::Delimited {
            encoding: TextEncoding::Iso8859_8,
            ..
        }
    ));
    assert_eq!(book.table().unwrap().columns, ["שם", "עיר"]);
}

#[test]
fn the_header_is_found_under_titles_and_totals() {
    let mut text = String::from("חברה בע\"מ\n\nדוח לקוחות\nתאריך הפקה,01/02/2026\n\n");
    text.push_str("סה\"כ רשומות,2\n");
    text.push_str("קוד,שם,יתרה\n1,דן,10\n2,רות,20\n\nסה\"כ,,30\n");
    let book = open("a.csv", text.as_bytes()).unwrap();
    let sheet = book.table().unwrap();
    assert_eq!(sheet.header, Some(7));
    assert_eq!(sheet.columns, ["קוד", "שם", "יתרה"]);
    assert_eq!(sheet.rows.len(), 2);
    assert_eq!(sheet.summary_lines, [11]);
}

#[test]
fn a_missing_or_late_header_is_said_plainly() {
    let values = open("a.csv", b"1,a,10\n2,b,20\nx,y,z\n").unwrap();
    assert_eq!(values.sheets[0].header, None);
    assert!(values.sheets[0].columns.is_empty());
    assert_eq!(values.sheets[0].rows.len(), 3);
    assert!(matches!(values.table(), Err(TableError::NoHeader)));

    let late = "title\n".repeat(30) + "code,name\n1,a\n";
    let late = open("a.csv", late.as_bytes()).unwrap();
    assert!(matches!(late.table(), Err(TableError::NoHeader)));
    let in_time = "title\n".repeat(29) + "code,name\n1,a\n";
    let in_time = open("a.csv", in_time.as_bytes()).unwrap();
    assert_eq!(in_time.table().unwrap().header, Some(30));
}

#[test]
fn numbers_decode_with_separators_and_parentheses() {
    let cell = |text: &str| Cell::Text(text.to_owned());
    for (text, agorot) in [
        ("1,234,567.89", Some(123_456_789)),
        ("(1,000)", Some(-100_000)),
        ("₪ 12.5", Some(1250)),
        ("45-", Some(-4500)),
        ("-0.07", Some(-7)),
        ("12,5", None),
        ("1234,567", None),
        ("abc", None),
        ("1.234", None),
    ] {
        assert_eq!(cell(text).agorot(), agorot, "{text}");
    }
    assert_eq!(cell("1.234").number(), Some(1.234));
    assert_eq!(Cell::Number(0.1 + 0.2).agorot(), Some(30));
}

#[test]
fn the_date_order_is_decided_per_column_and_reported() {
    let text = "a;b;c;d;e\n\
        01/02/2026;01/02/2026;01/02/2026;13/01/2026;2026-03-04\n\
        25/02/2026;02/25/2026;03/04/26;01/13/2026;46023\n";
    let book = open("a.csv", text.as_bytes()).unwrap();
    let sheet = book.table().unwrap();
    let decisions: Vec<_> = sheet
        .date_columns
        .iter()
        .map(|d| (d.column, d.order, d.basis))
        .collect();
    let (day, month) = (Some(DateOrder::DayFirst), Some(DateOrder::MonthFirst));
    assert_eq!(
        decisions,
        [
            (0, day, DateBasis::Proven),
            (1, month, DateBasis::Proven),
            (2, day, DateBasis::Assumed),
            (3, None, DateBasis::Conflicting),
        ]
    );
    assert_eq!(sheet.date(0, 0), Some(date(2026, 2, 1)));
    assert_eq!(sheet.date(0, 1), Some(date(2026, 1, 2)));
    assert_eq!(sheet.date(1, 2), Some(date(2026, 4, 3)));
    assert_eq!(sheet.date(0, 3), None);
    assert_eq!(sheet.date(0, 4), Some(date(2026, 3, 4)));
    assert_eq!(sheet.date(1, 4), Some(date(2026, 1, 1)));
}

fn xlsx(sheets: &[&str]) -> Vec<u8> {
    let mut book = rust_xlsxwriter::Workbook::new();
    let style = CellFormat::new().set_num_format("dd/mm/yyyy");
    for name in sheets {
        let sheet = book.add_worksheet();
        sheet.set_name(*name).unwrap();
        sheet.write(0, 0, "דוח").unwrap();
        for (column, label) in (0..).zip(["שם", "סכום", "תאריך", "מספר"]) {
            sheet.write(2, column, label).unwrap();
        }
        sheet.write(3, 0, "אברהם").unwrap();
        sheet.write(3, 1, "(2,500.00)").unwrap();
        let day = ExcelDateTime::from_ymd(2026, 3, 15).unwrap();
        sheet
            .write_datetime_with_format(3, 2, &day, &style)
            .unwrap();
        sheet.write(3, 3, 46023).unwrap();
    }
    book.save_to_buffer().unwrap()
}

fn check_spreadsheet(book: &Workbook) {
    let sheet = book.table().unwrap();
    assert_eq!(sheet.header, Some(3));
    assert_eq!(sheet.columns, ["שם", "סכום", "תאריך", "מספר"]);
    assert_eq!(sheet.rows[0].number, 4);
    assert_eq!(sheet.rows[0].cells[0].text(), "אברהם");
    assert_eq!(sheet.rows[0].cells[1].agorot(), Some(-250_000));
    assert_eq!(sheet.rows[0].cells[2], Cell::Date(date(2026, 3, 15)));
    assert_eq!(sheet.date(0, 3), Some(date(2026, 1, 1)));
}

#[test]
fn xlsx_reads_into_the_table_model() {
    let book = open("a.xlsx", &xlsx(&["לקוחות"])).unwrap();
    assert_eq!(book.format, Format::Xlsx);
    assert_eq!(book.sheets[0].name, "לקוחות");
    check_spreadsheet(&book);

    let two = open("a.xlsx", &xlsx(&["א", "ב"])).unwrap();
    let error = two.table().unwrap_err();
    assert!(matches!(error, TableError::SeveralSheets(_)));
    assert!(error.to_string().contains("א, ב"));
}

fn biff(stream: &mut Vec<u8>, kind: u16, data: &[u8]) {
    stream.extend(kind.to_le_bytes());
    stream.extend((data.len() as u16).to_le_bytes());
    stream.extend_from_slice(data);
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn label(stream: &mut Vec<u8>, row: u16, column: u16, text: &str) {
    let mut data = [row, column, 0, text.encode_utf16().count() as u16]
        .map(u16::to_le_bytes)
        .concat();
    data.push(1);
    data.extend(utf16(text));
    biff(stream, 0x0204, &data);
}

fn number(stream: &mut Vec<u8>, row: u16, column: u16, style: u16, value: f64) {
    let mut data = [row, column, style].map(u16::to_le_bytes).concat();
    data.extend(value.to_le_bytes());
    biff(stream, 0x0203, &data);
}

/// A BIFF8 book with one sheet, inside its compound file.
fn xls() -> Vec<u8> {
    let bof = |kind: u16| {
        [0x0600, kind, 0, 0, 0, 0, 0, 0]
            .map(u16::to_le_bytes)
            .concat()
    };
    let name = "לקוחות";
    let mut globals = Vec::new();
    biff(&mut globals, 0x0809, &bof(5));
    // Style 0 is general, style 1 the built in date format 14.
    for format in [0_u16, 14] {
        let mut data = [0, format].map(u16::to_le_bytes).concat();
        data.resize(20, 0);
        biff(&mut globals, 0x00E0, &data);
    }
    let mut sheet_record = vec![0; 6];
    sheet_record.extend([name.encode_utf16().count() as u8, 1]);
    sheet_record.extend(utf16(name));
    let offset = (globals.len() + 4 + sheet_record.len() + 4) as u32;
    sheet_record[..4].copy_from_slice(&offset.to_le_bytes());
    biff(&mut globals, 0x0085, &sheet_record);
    biff(&mut globals, 0x000A, &[]);

    let mut stream = globals;
    biff(&mut stream, 0x0809, &bof(0x10));
    label(&mut stream, 0, 0, "דוח");
    for (column, text) in (0..).zip(["שם", "סכום", "תאריך", "מספר"]) {
        label(&mut stream, 2, column, text);
    }
    label(&mut stream, 3, 0, "אברהם");
    number(&mut stream, 3, 1, 0, -2500.0);
    number(&mut stream, 3, 2, 1, 46096.0);
    number(&mut stream, 3, 3, 0, 46023.0);
    biff(&mut stream, 0x000A, &[]);

    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    file.create_stream("/Workbook")
        .unwrap()
        .write_all(&stream)
        .unwrap();
    file.flush().unwrap();
    file.into_inner().into_inner()
}

#[test]
fn xls_reads_into_the_table_model() {
    let book = open("a.xls", &xls()).unwrap();
    assert_eq!(book.format, Format::Xls);
    assert_eq!(book.sheets[0].name, "לקוחות");
    check_spreadsheet(&book);
}

#[test]
fn damaged_files_are_refused_without_a_panic() {
    for (name, good) in [("a.xlsx", xlsx(&["a"])), ("a.xls", xls())] {
        for length in [8, good.len() / 3, good.len() / 2] {
            assert!(
                open(name, &good[..length]).is_err(),
                "{name} cut at {length}"
            );
        }
        // Any answer will do for flipped bytes, as long as there is one.
        for at in (8..good.len()).step_by(37) {
            let mut bad = good.clone();
            bad[at] ^= 0xFF;
            let _ = open(name, &bad);
        }
    }
    assert!(matches!(open("a.xlsx", b"a,b"), Err(TableError::Damaged)));
    assert!(matches!(open("a.csv", b""), Err(TableError::Empty)));
    assert!(matches!(
        open("a.csv", b"a,b\0\x01"),
        Err(TableError::Unsupported)
    ));
    assert!(matches!(
        open("a.csv", b"a,\"b\n1,2"),
        Err(TableError::Damaged)
    ));
    assert!(matches!(
        open("a.csv", b"one\ntwo\n"),
        Err(TableError::NoDelimiter)
    ));
}
