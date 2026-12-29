-- Chart of accounts and double-entry journal. Amounts are in agorot.
CREATE TABLE account (
    code           INTEGER PRIMARY KEY CHECK (code > 0),
    name           TEXT    NOT NULL CHECK (name <> ''),
    side           TEXT    NOT NULL CHECK (side IN ('debit', 'credit')),
    type           TEXT    NOT NULL CHECK (type IN ('asset', 'liability', 'equity', 'income', 'expense')),
    sort_code      INTEGER,
    vat_code       INTEGER,
    report_section TEXT    NOT NULL
);

CREATE TABLE journal_entry (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    date        TEXT    NOT NULL,
    reference   TEXT    NOT NULL CHECK (reference <> ''),
    number      INTEGER NOT NULL,
    description TEXT    NOT NULL,
    status      TEXT    NOT NULL CHECK (status IN ('draft', 'open')),
    UNIQUE (reference, number)
);

CREATE INDEX journal_entry_date ON journal_entry (date);

CREATE TABLE journal_line (
    entry_id INTEGER NOT NULL REFERENCES journal_entry (id),
    line_no  INTEGER NOT NULL,
    account  INTEGER NOT NULL REFERENCES account (code),
    side     TEXT    NOT NULL CHECK (side IN ('debit', 'credit')),
    amount   INTEGER NOT NULL CHECK (amount > 0),
    PRIMARY KEY (entry_id, line_no)
);
