-- Item cards (t_items) and item groups (t_item_group). Amounts are in agorot.
CREATE TABLE item_group (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT    NOT NULL CHECK (name <> '')
);

CREATE TABLE item (
    number      INTEGER PRIMARY KEY CHECK (number > 0),
    name        TEXT    NOT NULL CHECK (name <> ''),
    part_number TEXT    NOT NULL,
    unit        TEXT    NOT NULL,
    cost        INTEGER NOT NULL CHECK (cost >= 0),
    price       INTEGER NOT NULL CHECK (price >= 0),
    vat_code    INTEGER,
    group_id    INTEGER REFERENCES item_group (id),
    active      INTEGER NOT NULL CHECK (active IN (0, 1))
);

ALTER TABLE document_line ADD COLUMN item INTEGER REFERENCES item (number);
