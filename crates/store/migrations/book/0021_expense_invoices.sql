-- Supplier expense invoices (חשבוניות הוצאה). Amounts are in agorot, rates in basis points.
-- Numbers come from document_counter.
ALTER TABLE book_settings ADD COLUMN payable_account INTEGER REFERENCES account (code);
ALTER TABLE book_settings ADD COLUMN input_vat_account INTEGER REFERENCES account (code);

CREATE TABLE expense_invoice (
    number          INTEGER PRIMARY KEY,
    supplier        INTEGER NOT NULL REFERENCES customer (id),
    supplier_number TEXT    NOT NULL CHECK (supplier_number <> ''),
    date            TEXT    NOT NULL,
    due_date        TEXT    NOT NULL,
    scan_path       TEXT,
    subtotal        INTEGER NOT NULL,
    vat             INTEGER NOT NULL,
    total           INTEGER NOT NULL,
    UNIQUE (supplier, supplier_number, date)
);

CREATE TABLE expense_invoice_line (
    invoice     INTEGER NOT NULL REFERENCES expense_invoice (number),
    line_no     INTEGER NOT NULL,
    description TEXT    NOT NULL,
    account     INTEGER NOT NULL REFERENCES account (code),
    sort_code   INTEGER,
    amount      INTEGER NOT NULL CHECK (amount > 0),
    vat_rate    INTEGER NOT NULL,
    vat         INTEGER NOT NULL CHECK (vat >= 0),
    PRIMARY KEY (invoice, line_no)
);

CREATE TRIGGER expense_invoice_update BEFORE UPDATE ON expense_invoice
BEGIN SELECT RAISE(ABORT, 'expense invoice is immutable'); END;
CREATE TRIGGER expense_invoice_delete BEFORE DELETE ON expense_invoice
BEGIN SELECT RAISE(ABORT, 'expense invoice is immutable'); END;
CREATE TRIGGER expense_invoice_line_update BEFORE UPDATE ON expense_invoice_line
BEGIN SELECT RAISE(ABORT, 'expense invoice is immutable'); END;
CREATE TRIGGER expense_invoice_line_delete BEFORE DELETE ON expense_invoice_line
BEGIN SELECT RAISE(ABORT, 'expense invoice is immutable'); END;
