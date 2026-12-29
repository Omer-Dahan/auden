-- Sales documents. Amounts are in agorot, quantities in thousandths, VAT rates in basis points.
CREATE TABLE book_settings (
    id                 INTEGER PRIMARY KEY CHECK (id = 1),
    vat_rate           INTEGER NOT NULL CHECK (vat_rate BETWEEN 0 AND 10000),
    receivable_account INTEGER REFERENCES account (code),
    vat_account        INTEGER REFERENCES account (code),
    income_account     INTEGER REFERENCES account (code)
);
INSERT INTO book_settings (id, vat_rate) VALUES (1, 1800);

-- The last number given per type. It only grows, so a number is never given twice.
CREATE TABLE document_counter (
    kind TEXT    PRIMARY KEY,
    last INTEGER NOT NULL
);

CREATE TABLE document (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    kind     TEXT    NOT NULL CHECK (kind IN ('invoice', 'invoice-receipt', 'proforma', 'delivery')),
    number   INTEGER,
    date     TEXT    NOT NULL,
    customer INTEGER NOT NULL REFERENCES customer (id),
    notes    TEXT    NOT NULL,
    vat_rate INTEGER NOT NULL,
    subtotal INTEGER NOT NULL,
    vat      INTEGER NOT NULL,
    total    INTEGER NOT NULL,
    UNIQUE (kind, number)
);

-- A document without a number is a draft.
CREATE TABLE document_line (
    document_id INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    line_no     INTEGER NOT NULL,
    description TEXT    NOT NULL CHECK (description <> ''),
    quantity    INTEGER NOT NULL CHECK (quantity > 0),
    unit_price  INTEGER NOT NULL CHECK (unit_price >= 0),
    sort_code   INTEGER,
    total       INTEGER NOT NULL,
    PRIMARY KEY (document_id, line_no)
);

CREATE TRIGGER issued_document_update BEFORE UPDATE ON document WHEN OLD.number IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'issued document is immutable'); END;
CREATE TRIGGER issued_document_delete BEFORE DELETE ON document WHEN OLD.number IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'issued document is immutable'); END;
CREATE TRIGGER issued_line_insert BEFORE INSERT ON document_line
WHEN (SELECT number FROM document WHERE id = NEW.document_id) IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'issued document is immutable'); END;
CREATE TRIGGER issued_line_update BEFORE UPDATE ON document_line
WHEN (SELECT number FROM document WHERE id = OLD.document_id) IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'issued document is immutable'); END;
CREATE TRIGGER issued_line_delete BEFORE DELETE ON document_line
WHEN (SELECT number FROM document WHERE id = OLD.document_id) IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'issued document is immutable'); END;
