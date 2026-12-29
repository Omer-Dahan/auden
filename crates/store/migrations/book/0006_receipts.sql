-- Receipts, their payment lines and the documents they close. Amounts are in agorot.
-- Receipt numbers come from document_counter.
CREATE TABLE receipt (
    number   INTEGER PRIMARY KEY,
    date     TEXT    NOT NULL,
    customer INTEGER NOT NULL REFERENCES customer (id),
    notes    TEXT    NOT NULL,
    total    INTEGER NOT NULL CHECK (total > 0)
);

CREATE TABLE receipt_line (
    receipt_number INTEGER NOT NULL REFERENCES receipt (number),
    line_no        INTEGER NOT NULL,
    method         TEXT    NOT NULL CHECK (method IN ('cash', 'cheque', 'transfer', 'card')),
    amount         INTEGER NOT NULL CHECK (amount > 0),
    bank           INTEGER,
    branch         INTEGER,
    cheque_number  INTEGER,
    due_date       TEXT,
    PRIMARY KEY (receipt_number, line_no),
    CHECK ((method = 'cheque') = (bank IS NOT NULL AND branch IS NOT NULL
                                  AND cheque_number IS NOT NULL AND due_date IS NOT NULL))
);

CREATE TABLE receipt_closing (
    id             INTEGER PRIMARY KEY,
    receipt_number INTEGER NOT NULL REFERENCES receipt (number),
    document_id    INTEGER NOT NULL REFERENCES document (id),
    amount         INTEGER NOT NULL CHECK (amount > 0)
);

CREATE INDEX receipt_closing_document ON receipt_closing (document_id);
CREATE INDEX receipt_closing_receipt ON receipt_closing (receipt_number);

CREATE TRIGGER receipt_update BEFORE UPDATE ON receipt
BEGIN SELECT RAISE(ABORT, 'receipt is immutable'); END;
CREATE TRIGGER receipt_delete BEFORE DELETE ON receipt
BEGIN SELECT RAISE(ABORT, 'receipt is immutable'); END;
CREATE TRIGGER receipt_line_update BEFORE UPDATE ON receipt_line
BEGIN SELECT RAISE(ABORT, 'receipt is immutable'); END;
CREATE TRIGGER receipt_line_delete BEFORE DELETE ON receipt_line
BEGIN SELECT RAISE(ABORT, 'receipt is immutable'); END;
