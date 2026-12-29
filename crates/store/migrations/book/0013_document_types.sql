-- Returns, quotes and orders, the links between documents and the settings of each type.
CREATE TABLE document_type (
    kind      TEXT    PRIMARY KEY,
    name      TEXT    NOT NULL CHECK (name <> ''),
    sort_code INTEGER NOT NULL CHECK (sort_code >= 0),
    posts     INTEGER NOT NULL CHECK (posts IN (0, 1))
);
INSERT INTO document_type (kind, name, sort_code, posts) VALUES
    ('invoice', 'חשבונית מס', 1, 1),
    ('invoice-receipt', 'חשבונית מס/קבלה', 2, 1),
    ('delivery', 'תעודת משלוח', 3, 0),
    ('return', 'תעודת החזרה', 4, 0),
    ('quote', 'הצעת מחיר', 5, 0),
    ('order', 'הזמנה', 6, 0),
    ('proforma', 'חשבון עסקה', 7, 0);

-- The quote or order a document was converted from, or the delivery note of a return.
ALTER TABLE document ADD COLUMN source_id INTEGER REFERENCES document (id);
-- Whether issuing recorded the document in the journal, whatever the settings say later.
ALTER TABLE document ADD COLUMN posted INTEGER NOT NULL DEFAULT 0;

DROP TRIGGER issued_document_update;
UPDATE document SET posted = 1
WHERE number IS NOT NULL AND kind IN ('invoice', 'invoice-receipt');
CREATE TRIGGER issued_document_update BEFORE UPDATE ON document WHEN OLD.number IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'issued document is immutable'); END;

-- A quote or an order is converted once. A delivery note may have several returns.
CREATE UNIQUE INDEX document_conversion ON document (source_id) WHERE kind <> 'return';

-- Widens the CHECK of document.kind in place. Rebuilding the table would delete the lines
-- through their foreign key.
PRAGMA writable_schema = ON;
UPDATE sqlite_schema
SET sql = replace(sql, '''delivery''))', '''delivery'', ''return'', ''quote'', ''order''))')
WHERE type = 'table' AND name = 'document';
PRAGMA writable_schema = RESET;
