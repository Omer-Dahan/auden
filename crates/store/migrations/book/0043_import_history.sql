-- A document imported from another program. Its journal entry was imported with it, so issuing
-- posted nothing.
CREATE TABLE historical_document (
    document_id INTEGER PRIMARY KEY REFERENCES document (id) ON DELETE CASCADE,
    entry_id    INTEGER NOT NULL REFERENCES journal_entry (id)
);
CREATE TRIGGER historical_document_update BEFORE UPDATE ON historical_document
BEGIN SELECT RAISE(ABORT, 'historical document link is immutable'); END;
CREATE TRIGGER historical_document_delete BEFORE DELETE ON historical_document
BEGIN SELECT RAISE(ABORT, 'historical document link is immutable'); END;

-- The ledger account of a customer whose book keeps one per customer. Without a row the
-- customer posts to the book's receivable account.
CREATE TABLE customer_account (
    customer INTEGER PRIMARY KEY REFERENCES customer (id) ON DELETE CASCADE,
    account  INTEGER NOT NULL REFERENCES account (code)
);

-- Rebuilt to allow warnings, which SQLite cannot add to an existing CHECK.
CREATE TABLE import_issue_next (
    run_id INTEGER NOT NULL REFERENCES import_run (id),
    section TEXT NOT NULL,
    key TEXT NOT NULL,
    severity TEXT NOT NULL CHECK (severity IN ('blocking', 'difference', 'duplicate', 'warning')),
    message TEXT NOT NULL
);
INSERT INTO import_issue_next SELECT * FROM import_issue;
DROP TABLE import_issue;
ALTER TABLE import_issue_next RENAME TO import_issue;
