CREATE TABLE project (
    code INTEGER PRIMARY KEY CHECK (code > 0),
    name TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1
);

ALTER TABLE document_line ADD COLUMN project INTEGER REFERENCES project (code);
ALTER TABLE journal_line ADD COLUMN project INTEGER REFERENCES project (code);
