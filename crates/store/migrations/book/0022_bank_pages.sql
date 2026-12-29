-- Local bank codes, account details and bank statement rows. Amounts are in agorot.
CREATE TABLE bank (
    code INTEGER PRIMARY KEY CHECK (code > 0),
    name TEXT    NOT NULL CHECK (name <> '')
);

INSERT INTO bank (code, name) VALUES
    (4, 'בנק יהב'),
    (9, 'בנק הדואר'),
    (10, 'בנק לאומי'),
    (11, 'בנק דיסקונט'),
    (12, 'בנק הפועלים'),
    (13, 'בנק אגוד'),
    (14, 'בנק אוצר החייל'),
    (17, 'בנק מרכנתיל דיסקונט'),
    (18, 'וואן זירו'),
    (20, 'בנק מזרחי טפחות'),
    (22, 'סיטיבנק'),
    (23, 'HSBC'),
    (26, 'יובנק'),
    (31, 'הבנק הבינלאומי הראשון'),
    (34, 'בנק ערבי ישראלי'),
    (46, 'בנק מסד'),
    (52, 'בנק פועלי אגודת ישראל'),
    (54, 'בנק ירושלים');

ALTER TABLE bank_account ADD COLUMN nickname TEXT NOT NULL DEFAULT '';
ALTER TABLE bank_account ADD COLUMN active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1));

-- A positive credit is money into the account, a positive debit is money out of it.
CREATE TABLE bank_statement_row (
    id          INTEGER PRIMARY KEY,
    bank        INTEGER NOT NULL,
    branch      INTEGER NOT NULL,
    number      INTEGER NOT NULL,
    value_date  TEXT    NOT NULL,
    debit       INTEGER NOT NULL CHECK (debit >= 0),
    credit      INTEGER NOT NULL CHECK (credit >= 0),
    reference   TEXT    NOT NULL,
    description TEXT    NOT NULL,
    matched     INTEGER NOT NULL DEFAULT 0 CHECK (matched IN (0, 1)),
    CHECK ((debit = 0) <> (credit = 0)),
    FOREIGN KEY (bank, branch, number) REFERENCES bank_account (bank, branch, number)
);

CREATE INDEX bank_statement_row_date ON bank_statement_row (bank, branch, number, value_date);
