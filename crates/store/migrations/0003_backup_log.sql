-- Backups the program took by itself. A failed one has a reason and no file.
CREATE TABLE backup_log (
    id     INTEGER PRIMARY KEY,
    at     TEXT NOT NULL,
    number TEXT, -- NULL for the registry itself
    reason TEXT NOT NULL,
    file   TEXT,
    error  TEXT
);
