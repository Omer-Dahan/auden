-- Credit notes. Amounts include VAT and are in agorot. Numbers come from document_counter.
CREATE TABLE credit_note (
    number      INTEGER PRIMARY KEY,
    document_id INTEGER NOT NULL REFERENCES document (id),
    date        TEXT    NOT NULL,
    amount      INTEGER NOT NULL CHECK (amount > 0),
    vat         INTEGER NOT NULL CHECK (vat >= 0)
);

CREATE INDEX credit_note_document ON credit_note (document_id);

-- The lines of the original that a credit note by lines reversed. Empty for one by amount.
CREATE TABLE credit_note_line (
    credit_number INTEGER NOT NULL REFERENCES credit_note (number),
    line_no       INTEGER NOT NULL,
    PRIMARY KEY (credit_number, line_no)
);

CREATE TRIGGER credit_note_update BEFORE UPDATE ON credit_note
BEGIN SELECT RAISE(ABORT, 'credit note is immutable'); END;
CREATE TRIGGER credit_note_delete BEFORE DELETE ON credit_note
BEGIN SELECT RAISE(ABORT, 'credit note is immutable'); END;
CREATE TRIGGER credit_note_line_update BEFORE UPDATE ON credit_note_line
BEGIN SELECT RAISE(ABORT, 'credit note is immutable'); END;
CREATE TRIGGER credit_note_line_delete BEFORE DELETE ON credit_note_line
BEGIN SELECT RAISE(ABORT, 'credit note is immutable'); END;
