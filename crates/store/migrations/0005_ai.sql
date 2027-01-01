-- The AI layer. The key is not here, nor in any database: see ai_key.rs.
-- One row at most; without it the defaults hold.
CREATE TABLE ai_setting (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    server       TEXT NOT NULL, -- '' until one is typed
    model        TEXT NOT NULL,
    run_tokens   INTEGER NOT NULL CHECK (run_tokens > 0),
    month_tokens INTEGER NOT NULL CHECK (month_tokens > 0)
);

-- Per business, and in the registry so that a book restored elsewhere brings no consent.
CREATE TABLE ai_book (
    business       INTEGER PRIMARY KEY REFERENCES business (id) ON DELETE CASCADE,
    consent_server TEXT, -- the server the consent was given for, NULL for none
    consent_at     TEXT,
    consent_by     TEXT,
    approval       TEXT NOT NULL CHECK (approval IN ('ask', 'auto')),
    auto_actions   TEXT NOT NULL -- action names separated by spaces
);

-- What was sent. The body is the masked one, and is removed after 30 days.
CREATE TABLE ai_log (
    id      INTEGER PRIMARY KEY,
    at      TEXT NOT NULL,
    number  TEXT, -- the business number, NULL when no book was involved
    os_user TEXT NOT NULL,
    action  TEXT NOT NULL,
    server  TEXT NOT NULL,
    model   TEXT NOT NULL,
    bytes   INTEGER NOT NULL,
    tokens  INTEGER NOT NULL,
    outcome TEXT NOT NULL,
    body    TEXT
);
