-- Invoices from a pad, stock notes and later changes of the note of an issued document.
INSERT INTO document_type (kind, name, sort_code, posts) VALUES
    ('pad-invoice', 'חשבונית מפנקס', 8, 1),
    ('stock-out', 'תעודת יציאה מהמלאי', 9, 0),
    ('stock-in', 'תעודת כניסה למלאי', 10, 0);

-- The latest row is the note of the document. The document itself stays as issued.
CREATE TABLE document_note (
    id          INTEGER PRIMARY KEY,
    document_id INTEGER NOT NULL REFERENCES document (id),
    at          TEXT    NOT NULL,
    user        TEXT    NOT NULL CHECK (user <> ''),
    note        TEXT    NOT NULL
);
CREATE TRIGGER document_note_update BEFORE UPDATE ON document_note
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER document_note_delete BEFORE DELETE ON document_note
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;

-- Widens the CHECK of document.kind in place, as migration 13 did.
PRAGMA writable_schema = ON;
UPDATE sqlite_schema
SET sql = replace(sql, '''order''))', '''order'', ''pad-invoice'', ''stock-out'', ''stock-in''))')
WHERE type = 'table' AND name = 'document';
PRAGMA writable_schema = RESET;
