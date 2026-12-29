//! Delimited text files with a header row, as exchanged with other programs. A field may be
//! quoted, and then holds delimiters, line breaks and doubled quotes.

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    #[error("הקובץ ריק")]
    Empty,
    #[error("חסרה עמודה: {0}")]
    MissingColumn(&'static str),
    #[error("מרכאות שלא נסגרו בשורה {0}")]
    OpenQuote(usize),
    #[error("בשורה {line} יש {found} שדות במקום {expected}")]
    FieldCount {
        line: usize,
        found: usize,
        expected: usize,
    },
}

/// One record, with the line of the file it starts on.
#[derive(Debug, PartialEq, Eq)]
pub struct Record {
    pub line: usize,
    fields: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Table {
    header: Vec<String>,
    pub records: Vec<Record>,
}

impl Table {
    /// Reads comma separated text, or tab separated when the header holds a tab. Columns are
    /// found by name, so their order is free. Blank lines are skipped.
    pub fn parse(text: &str) -> Result<Self, TextError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let first = text.lines().next().unwrap_or_default();
        let delimiter = if first.contains('\t') { '\t' } else { ',' };
        let mut records = split(text, delimiter)?.into_iter();
        let header: Vec<String> = records
            .next()
            .ok_or(TextError::Empty)?
            .fields
            .iter()
            .map(|name| name.trim().to_owned())
            .collect();
        let records: Vec<Record> = records.collect();
        if let Some(bad) = records.iter().find(|r| r.fields.len() != header.len()) {
            return Err(TextError::FieldCount {
                line: bad.line,
                found: bad.fields.len(),
                expected: header.len(),
            });
        }
        Ok(Self { header, records })
    }

    /// The position of a column the file must have.
    pub fn column(&self, name: &'static str) -> Result<usize, TextError> {
        self.header
            .iter()
            .position(|header| header == name)
            .ok_or(TextError::MissingColumn(name))
    }

    /// The text of a column the file may leave out.
    pub fn optional<'a>(&self, record: &'a Record, name: &str) -> &'a str {
        self.header
            .iter()
            .position(|header| header == name)
            .map_or("", |column| record.get(column))
    }
}

impl Record {
    pub fn get(&self, column: usize) -> &str {
        self.fields.get(column).map_or("", String::as_str)
    }
}

fn split(text: &str, delimiter: char) -> Result<Vec<Record>, TextError> {
    let mut records = Vec::new();
    let mut fields = Vec::new();
    let mut field = String::new();
    let (mut line, mut start, mut quoted) = (1, 1, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            line += 1;
        }
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            // A quote inside an unquoted field is part of it, as in the Hebrew abbreviations.
            '"' if field.is_empty() => quoted = true,
            _ if quoted => field.push(c),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                fields.push(std::mem::take(&mut field));
                end(&mut records, &mut fields, start);
                start = line;
            }
            _ if c == delimiter => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    if quoted {
        return Err(TextError::OpenQuote(start));
    }
    fields.push(field);
    end(&mut records, &mut fields, start);
    Ok(records)
}

fn end(records: &mut Vec<Record>, fields: &mut Vec<String>, line: usize) {
    let fields = std::mem::take(fields);
    if fields.iter().any(|field| !field.trim().is_empty()) {
        records.push(Record { line, fields });
    }
}

/// Writes rows as comma separated text with a BOM and CRLF line ends.
pub fn write<const N: usize>(header: [&str; N], rows: &[[String; N]]) -> String {
    let mut text = String::from('\u{feff}');
    let mut push = |fields: &mut dyn Iterator<Item = &str>| {
        let line: Vec<String> = fields.map(quote).collect();
        text.push_str(&line.join(","));
        text.push_str("\r\n");
    };
    push(&mut header.into_iter());
    for row in rows {
        push(&mut row.iter().map(String::as_str));
    }
    text
}

fn quote(field: &str) -> String {
    if field.contains([',', '"', '\r', '\n', '\t']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_back() {
        let rows = [["חברה בע\"מ".to_owned(), "א, ב\nג".to_owned()]];
        let table = Table::parse(&write(["name", "note"], &rows)).unwrap();

        assert_eq!(table.records[0].get(0), rows[0][0]);
        assert_eq!(table.records[0].get(1), rows[0][1]);
    }

    #[test]
    fn tab_files_and_errors() {
        let table = Table::parse("a\tb\n\n1\tבע\"מ\n").unwrap();
        assert_eq!(table.records.len(), 1);
        assert_eq!(table.records[0].line, 3);
        assert_eq!(table.records[0].get(1), "בע\"מ");

        assert_eq!(Table::parse(""), Err(TextError::Empty));
        assert_eq!(Table::parse("a\n\"x"), Err(TextError::OpenQuote(2)));
        assert!(matches!(
            Table::parse("a,b\n1"),
            Err(TextError::FieldCount { line: 2, .. })
        ));
    }
}
