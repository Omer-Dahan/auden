-- Adds the equipment inputs class (תשומות ציוד). SQLite cannot alter a CHECK, so the table is rebuilt.
CREATE TABLE sort_code_new (
    code      INTEGER PRIMARY KEY CHECK (code > 0),
    name      TEXT    NOT NULL CHECK (name <> ''),
    vat_class TEXT    NOT NULL CHECK (
        vat_class IN ('taxable_sales', 'exempt_sales', 'input', 'input_equipment', 'outside')
    ),
    vat_rate  INTEGER NOT NULL CHECK (vat_rate BETWEEN 0 AND 10000)
);
INSERT INTO sort_code_new (code, name, vat_class, vat_rate)
SELECT code, name, vat_class, vat_rate FROM sort_code;
DROP TABLE sort_code;
ALTER TABLE sort_code_new RENAME TO sort_code;
