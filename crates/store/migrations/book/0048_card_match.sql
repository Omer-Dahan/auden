-- Card matching: groups of journal lines of one account that settle each other, and the
-- append-only log of matching and unmatching. A group only classifies, it changes no balance.
CREATE TABLE card_match (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    account          INTEGER NOT NULL REFERENCES account (code),
    source           TEXT    NOT NULL CHECK (source IN ('manual', 'auto')),
    difference_entry INTEGER UNIQUE REFERENCES journal_entry (id),
    matched_at       TEXT    NOT NULL,
    matched_by       TEXT    NOT NULL CHECK (matched_by <> '')
);

CREATE TABLE card_match_line (
    entry_id INTEGER NOT NULL,
    line_no  INTEGER NOT NULL,
    match_id INTEGER NOT NULL REFERENCES card_match (id),
    PRIMARY KEY (entry_id, line_no),
    FOREIGN KEY (entry_id, line_no) REFERENCES journal_line (entry_id, line_no)
);
CREATE INDEX card_match_line_match ON card_match_line (match_id);

CREATE TABLE card_match_audit (
    id       INTEGER PRIMARY KEY,
    at       TEXT    NOT NULL,
    user     TEXT    NOT NULL CHECK (user <> ''),
    action   TEXT    NOT NULL CHECK (action IN ('match', 'unmatch')),
    match_id INTEGER NOT NULL,
    account  INTEGER NOT NULL,
    lines    TEXT    NOT NULL,
    reason   TEXT    NOT NULL,
    os_user  TEXT,
    channel  TEXT
);
CREATE TRIGGER card_match_audit_update BEFORE UPDATE ON card_match_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER card_match_audit_delete BEFORE DELETE ON card_match_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;

CREATE TRIGGER card_match_line_insert BEFORE INSERT ON card_match_line
WHEN NOT EXISTS (
    SELECT 1 FROM journal_line l
    JOIN journal_entry e ON e.id = l.entry_id
    JOIN card_match m ON m.id = NEW.match_id
    WHERE l.entry_id = NEW.entry_id AND l.line_no = NEW.line_no
      AND l.account = m.account AND e.status = 'open')
BEGIN SELECT RAISE(ABORT, 'a match holds only open lines of its account'); END;

-- A matched journal line may not change under the match: unmatch it first. The store turns
-- this message into its own error, so the text must stay as it is.
CREATE TRIGGER card_match_journal_line_update BEFORE UPDATE ON journal_line
WHEN EXISTS (SELECT 1 FROM card_match_line WHERE entry_id = OLD.entry_id AND line_no = OLD.line_no)
BEGIN SELECT RAISE(ABORT, 'התנועה מותאמת בכרטיס, יש לבטל את ההתאמה לפני תיקון'); END;
CREATE TRIGGER card_match_journal_line_delete BEFORE DELETE ON journal_line
WHEN EXISTS (SELECT 1 FROM card_match_line WHERE entry_id = OLD.entry_id AND line_no = OLD.line_no)
BEGIN SELECT RAISE(ABORT, 'התנועה מותאמת בכרטיס, יש לבטל את ההתאמה לפני תיקון'); END;
