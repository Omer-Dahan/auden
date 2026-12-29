-- Sort codes (קודי מיון) with their VAT class. vat_rate is in basis points.
CREATE TABLE sort_code (
    code      INTEGER PRIMARY KEY CHECK (code > 0),
    name      TEXT    NOT NULL CHECK (name <> ''),
    vat_class TEXT    NOT NULL CHECK (vat_class IN ('taxable_sales', 'exempt_sales', 'input', 'outside')),
    vat_rate  INTEGER NOT NULL CHECK (vat_rate BETWEEN 0 AND 10000)
);
