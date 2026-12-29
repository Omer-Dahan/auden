-- Cancelled documents, closing against credit notes and the audit trail. The document row
-- itself stays untouched, so it keeps its number.
CREATE TABLE document_cancellation (
    document_id INTEGER PRIMARY KEY REFERENCES document (id),
    date        TEXT    NOT NULL,
    reason      TEXT    NOT NULL CHECK (reason <> '')
);

CREATE TRIGGER document_cancellation_update BEFORE UPDATE ON document_cancellation
BEGIN SELECT RAISE(ABORT, 'cancellation is immutable'); END;
CREATE TRIGGER document_cancellation_delete BEFORE DELETE ON document_cancellation
BEGIN SELECT RAISE(ABORT, 'cancellation is immutable'); END;

-- Money paid on a credited document, used to close another one.
CREATE TABLE credit_closing (
    id            INTEGER PRIMARY KEY,
    credit_number INTEGER NOT NULL REFERENCES credit_note (number),
    document_id   INTEGER NOT NULL REFERENCES document (id),
    amount        INTEGER NOT NULL CHECK (amount > 0)
);

CREATE INDEX credit_closing_document ON credit_closing (document_id);

-- Everything that closes a document, dated by its receipt or credit note.
CREATE VIEW document_closing (document_id, amount, date) AS
    SELECT c.document_id, c.amount, r.date
    FROM receipt_closing c JOIN receipt r ON r.number = c.receipt_number
    UNION ALL
    SELECT c.document_id, c.amount, n.date
    FROM credit_closing c JOIN credit_note n ON n.number = c.credit_number;

CREATE TABLE audit_log (
    id     INTEGER PRIMARY KEY,
    at     TEXT    NOT NULL,
    user   TEXT    NOT NULL CHECK (user <> ''),
    action TEXT    NOT NULL CHECK (action IN ('close', 'reopen', 'cancel')),
    kind   TEXT    NOT NULL,
    number INTEGER NOT NULL,
    reason TEXT    NOT NULL,
    -- The receipt or credit note and the amount, for closing and reopening.
    source TEXT,
    amount INTEGER
);

CREATE TRIGGER audit_log_update BEFORE UPDATE ON audit_log
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER audit_log_delete BEFORE DELETE ON audit_log
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
