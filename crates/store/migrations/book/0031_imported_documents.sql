-- Documents received from another program: the image of each and the journal entry it produced.
CREATE TABLE imported_document (
    entry_id INTEGER PRIMARY KEY REFERENCES journal_entry (id) ON DELETE CASCADE,
    account INTEGER NOT NULL REFERENCES account (code),
    image TEXT NOT NULL CHECK (image <> '')
);
