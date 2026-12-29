-- The code lists of the settings menu. Only a report section belongs to a report group.
CREATE TABLE setting_code (
    list       TEXT    NOT NULL CHECK (list IN ('vat_code', 'business_status', 'card_type',
                                                'report_group', 'report_section', 'balance_class')),
    code       INTEGER NOT NULL CHECK (code > 0),
    name       TEXT    NOT NULL CHECK (name <> ''),
    group_code INTEGER CHECK ((group_code IS NOT NULL) = (list = 'report_section')),
    PRIMARY KEY (list, code)
);

-- The next cheque number of each bank account.
CREATE TABLE cheque_series (
    bank        INTEGER NOT NULL,
    branch      INTEGER NOT NULL,
    number      INTEGER NOT NULL,
    next_cheque INTEGER NOT NULL CHECK (next_cheque > 0),
    PRIMARY KEY (bank, branch, number),
    FOREIGN KEY (bank, branch, number) REFERENCES bank_account (bank, branch, number)
);

-- The values of the single-record settings screens: printing, mail and Israel Invoices.
CREATE TABLE book_option (
    screen TEXT NOT NULL,
    key    TEXT NOT NULL,
    value  TEXT NOT NULL,
    PRIMARY KEY (screen, key)
);
