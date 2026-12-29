-- Audit trail of edits to cards, journal entries and expense invoices, one row per changed field.
CREATE TABLE edit_audit (
    id        INTEGER PRIMARY KEY,
    at        TEXT    NOT NULL,
    user      TEXT    NOT NULL CHECK (user <> ''),
    entity    TEXT    NOT NULL CHECK (entity IN ('customer', 'journal', 'expense')),
    entity_id INTEGER NOT NULL,
    reason    TEXT    NOT NULL CHECK (reason <> ''),
    field     TEXT    NOT NULL,
    old       TEXT    NOT NULL,
    new       TEXT    NOT NULL
);

CREATE TRIGGER edit_audit_update BEFORE UPDATE ON edit_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER edit_audit_delete BEFORE DELETE ON edit_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;

-- Payments that close an expense invoice. A closed invoice may not be edited.
CREATE TABLE expense_closing (
    id      INTEGER PRIMARY KEY,
    invoice INTEGER NOT NULL REFERENCES expense_invoice (number),
    amount  INTEGER NOT NULL CHECK (amount > 0)
);

DROP TRIGGER expense_invoice_update;
DROP TRIGGER expense_invoice_line_update;
DROP TRIGGER expense_invoice_line_delete;

CREATE TRIGGER expense_invoice_update BEFORE UPDATE ON expense_invoice
WHEN EXISTS (SELECT 1 FROM expense_closing WHERE invoice = OLD.number)
BEGIN SELECT RAISE(ABORT, 'expense invoice is closed'); END;
CREATE TRIGGER expense_invoice_line_update BEFORE UPDATE ON expense_invoice_line
WHEN EXISTS (SELECT 1 FROM expense_closing WHERE invoice = OLD.invoice)
BEGIN SELECT RAISE(ABORT, 'expense invoice is closed'); END;
CREATE TRIGGER expense_invoice_line_delete BEFORE DELETE ON expense_invoice_line
WHEN EXISTS (SELECT 1 FROM expense_closing WHERE invoice = OLD.invoice)
BEGIN SELECT RAISE(ABORT, 'expense invoice is closed'); END;
