-- Customer and supplier cards. withholding is in hundredths of a percent.
CREATE TABLE customer (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL CHECK (name <> ''),
    kind         TEXT    NOT NULL CHECK (kind IN ('customer', 'supplier', 'both')),
    tax_id       TEXT,
    address      TEXT    NOT NULL,
    city         TEXT    NOT NULL,
    contact      TEXT    NOT NULL,
    phone        TEXT    NOT NULL,
    email        TEXT    NOT NULL,
    payment_days INTEGER NOT NULL CHECK (payment_days >= 0),
    withholding  INTEGER NOT NULL CHECK (withholding BETWEEN 0 AND 10000),
    active       INTEGER NOT NULL CHECK (active IN (0, 1))
);
