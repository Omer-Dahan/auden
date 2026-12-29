-- Recurring charges (t_retaner). Amounts are in agorot, before VAT.
CREATE TABLE retainer (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    customer    INTEGER NOT NULL REFERENCES customer (id),
    amount      INTEGER NOT NULL CHECK (amount > 0),
    vat_applies INTEGER NOT NULL CHECK (vat_applies IN (0, 1)),
    description TEXT    NOT NULL CHECK (description <> ''),
    item        INTEGER REFERENCES item (number),
    day         INTEGER NOT NULL CHECK (day BETWEEN 1 AND 31),
    from_date   TEXT    NOT NULL,
    to_date     TEXT
);

-- The invoice of each month that was already generated. The key keeps it to one per month.
CREATE TABLE retainer_charge (
    retainer_id INTEGER NOT NULL REFERENCES retainer (id),
    year        INTEGER NOT NULL,
    month       INTEGER NOT NULL CHECK (month BETWEEN 1 AND 12),
    document_id INTEGER NOT NULL UNIQUE REFERENCES document (id),
    PRIMARY KEY (retainer_id, year, month)
);
