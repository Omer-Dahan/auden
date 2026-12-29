-- Bank accounts of the business and deposits of receipt lines into them. Amounts are in agorot.
-- Deposit numbers run separately per type and come from document_counter.
CREATE TABLE bank_account (
    bank    INTEGER NOT NULL CHECK (bank > 0),
    branch  INTEGER NOT NULL CHECK (branch > 0),
    number  INTEGER NOT NULL CHECK (number > 0),
    account INTEGER NOT NULL REFERENCES account (code),
    PRIMARY KEY (bank, branch, number)
);

CREATE TABLE deposit (
    kind        TEXT    NOT NULL CHECK (kind IN ('cash', 'cheque')),
    number      INTEGER NOT NULL,
    date        TEXT    NOT NULL,
    bank        INTEGER NOT NULL,
    branch      INTEGER NOT NULL,
    bank_number INTEGER NOT NULL,
    total       INTEGER NOT NULL CHECK (total > 0),
    status      TEXT    NOT NULL CHECK (status IN ('draft', 'open')),
    PRIMARY KEY (kind, number),
    FOREIGN KEY (bank, branch, bank_number) REFERENCES bank_account (bank, branch, number)
);

-- The UNIQUE pair keeps a receipt line from being deposited twice.
CREATE TABLE deposit_line (
    kind           TEXT    NOT NULL,
    number         INTEGER NOT NULL,
    receipt_number INTEGER NOT NULL,
    line_no        INTEGER NOT NULL,
    PRIMARY KEY (kind, number, receipt_number, line_no),
    UNIQUE (receipt_number, line_no),
    FOREIGN KEY (kind, number) REFERENCES deposit (kind, number),
    FOREIGN KEY (receipt_number, line_no) REFERENCES receipt_line (receipt_number, line_no)
);

CREATE TRIGGER deposit_update BEFORE UPDATE ON deposit
BEGIN SELECT RAISE(ABORT, 'deposit is immutable'); END;
CREATE TRIGGER deposit_delete BEFORE DELETE ON deposit
BEGIN SELECT RAISE(ABORT, 'deposit is immutable'); END;
CREATE TRIGGER deposit_line_update BEFORE UPDATE ON deposit_line
BEGIN SELECT RAISE(ABORT, 'deposit is immutable'); END;
CREATE TRIGGER deposit_line_delete BEFORE DELETE ON deposit_line
BEGIN SELECT RAISE(ABORT, 'deposit is immutable'); END;
