-- The placeholder table from 0001 was never written to, so it is replaced outright.
DROP TABLE business;

CREATE TABLE business (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL CHECK (name <> ''),
    number     TEXT NOT NULL UNIQUE,
    type       TEXT NOT NULL CHECK (type IN ('licensed', 'exempt', 'company')),
    address    TEXT NOT NULL,
    phone      TEXT NOT NULL,
    email      TEXT NOT NULL,
    start_year INTEGER,
    active     INTEGER NOT NULL CHECK (active IN (0, 1)),
    vat_status TEXT NOT NULL CHECK (vat_status IN ('liable', 'exempt'))
);
