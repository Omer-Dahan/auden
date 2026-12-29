-- Self invoices (חשבונית עצמית) and import declarations (רשימון יבוא). Amounts are in agorot.
-- Numbers come from document_counter, one sequence per kind.
CREATE TABLE purchase_document (
    kind           TEXT    NOT NULL CHECK (kind IN ('self_invoice', 'import_declaration')),
    number         INTEGER NOT NULL,
    supplier       INTEGER NOT NULL REFERENCES customer (id),
    customs_number TEXT    UNIQUE CHECK (customs_number <> ''),
    date           TEXT    NOT NULL,
    account        INTEGER NOT NULL REFERENCES account (code),
    goods          INTEGER NOT NULL CHECK (goods > 0),
    expenses       INTEGER NOT NULL CHECK (expenses >= 0),
    vat            INTEGER NOT NULL CHECK (vat >= 0),
    total          INTEGER NOT NULL,
    PRIMARY KEY (kind, number),
    CHECK ((kind = 'import_declaration') = (customs_number IS NOT NULL))
);

CREATE TRIGGER purchase_document_update BEFORE UPDATE ON purchase_document
BEGIN SELECT RAISE(ABORT, 'purchase document is immutable'); END;
CREATE TRIGGER purchase_document_delete BEFORE DELETE ON purchase_document
BEGIN SELECT RAISE(ABORT, 'purchase document is immutable'); END;
