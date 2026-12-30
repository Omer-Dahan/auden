-- Runs of the shared importer. import_key makes a repeated import harmless; inserted and
-- counters are what undo takes back.
CREATE TABLE import_run (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    system TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    undone_at TEXT
);
CREATE TABLE import_row (
    run_id INTEGER NOT NULL REFERENCES import_run (id),
    table_name TEXT NOT NULL,
    row_id INTEGER NOT NULL,
    digest TEXT NOT NULL
);
CREATE TABLE import_counter (
    run_id INTEGER NOT NULL REFERENCES import_run (id),
    kind TEXT NOT NULL,
    before INTEGER,
    after INTEGER NOT NULL
);
CREATE TABLE import_key (
    system TEXT NOT NULL,
    section TEXT NOT NULL,
    key TEXT NOT NULL,
    content TEXT NOT NULL,
    target INTEGER,
    run_id INTEGER NOT NULL REFERENCES import_run (id),
    PRIMARY KEY (system, section, key)
);
CREATE TABLE import_issue (
    run_id INTEGER NOT NULL REFERENCES import_run (id),
    section TEXT NOT NULL,
    key TEXT NOT NULL,
    severity TEXT NOT NULL CHECK (severity IN ('blocking', 'difference', 'duplicate')),
    message TEXT NOT NULL
);
CREATE TABLE import_template (
    name TEXT PRIMARY KEY CHECK (name <> ''),
    system TEXT NOT NULL,
    mapping TEXT NOT NULL
);
