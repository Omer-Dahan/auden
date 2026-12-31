-- Where the backups of this registry go. One row at most; without it the defaults hold.
-- A path from another computer means nothing there, so this is not part of a backup file.
CREATE TABLE backup_setting (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    folder   TEXT, -- NULL for backups/ next to the registry
    extra    TEXT, -- a second folder that gets a copy, NULL for none
    keep     INTEGER NOT NULL CHECK (keep > 0),
    on_close TEXT NOT NULL CHECK (on_close IN ('always', 'ask', 'never'))
);
