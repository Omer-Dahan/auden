-- A final entry is never rewritten: it is cancelled by a storno entry and, for a correction,
-- replaced by a new one. The primary key refuses a second storno of the same entry.
CREATE TABLE journal_reversal (
    entry_id      INTEGER PRIMARY KEY REFERENCES journal_entry (id),
    storno_id     INTEGER NOT NULL UNIQUE REFERENCES journal_entry (id),
    correction_id INTEGER UNIQUE REFERENCES journal_entry (id)
);
CREATE TRIGGER journal_reversal_update BEFORE UPDATE ON journal_reversal
BEGIN SELECT RAISE(ABORT, 'reversal links are append only'); END;
CREATE TRIGGER journal_reversal_delete BEFORE DELETE ON journal_reversal
BEGIN SELECT RAISE(ABORT, 'reversal links are append only'); END;
