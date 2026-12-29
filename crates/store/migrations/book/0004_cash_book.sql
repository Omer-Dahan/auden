-- Single-entry cash book. Amounts are in agorot, VAT rates in basis points.
CREATE TABLE cash_row (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    date        TEXT    NOT NULL,
    year        INTEGER GENERATED ALWAYS AS (CAST(substr(date, 1, 4) AS INTEGER)) STORED,
    month       INTEGER GENERATED ALWAYS AS (CAST(substr(date, 6, 2) AS INTEGER)) STORED,
    description TEXT    NOT NULL,
    kind        TEXT    NOT NULL CHECK (kind IN ('income', 'expense')),
    amount      INTEGER NOT NULL CHECK (amount > 0),
    vat_rate    INTEGER NOT NULL CHECK (vat_rate BETWEEN 0 AND 10000),
    vat_amount  INTEGER NOT NULL CHECK (vat_amount BETWEEN 0 AND amount),
    withholding INTEGER NOT NULL CHECK (withholding BETWEEN 0 AND amount),
    reference   TEXT    NOT NULL CHECK (reference <> '')
);

CREATE INDEX cash_row_period ON cash_row (year, date);
