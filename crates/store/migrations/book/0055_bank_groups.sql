-- Group matches: one statement row against several book lines, or several rows against one line,
-- with an optional fee entry that covers the difference. Old single matches stay in bank_match.
-- Written so that it can run again.
CREATE TABLE IF NOT EXISTS bank_group (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    bank       INTEGER NOT NULL,
    branch     INTEGER NOT NULL,
    number     INTEGER NOT NULL,
    fee_entry  INTEGER REFERENCES journal_entry (id),
    reason     TEXT    NOT NULL CHECK (reason <> ''),
    matched_at TEXT    NOT NULL,
    matched_by TEXT    NOT NULL CHECK (matched_by <> ''),
    FOREIGN KEY (bank, branch, number) REFERENCES bank_account (bank, branch, number)
);

CREATE TABLE IF NOT EXISTS bank_group_row (
    group_id      INTEGER NOT NULL REFERENCES bank_group (id),
    statement_row INTEGER NOT NULL UNIQUE REFERENCES bank_statement_row (id)
);

CREATE TABLE IF NOT EXISTS bank_group_line (
    group_id INTEGER NOT NULL REFERENCES bank_group (id),
    entry_id INTEGER,
    line_no  INTEGER,
    cash_row INTEGER UNIQUE REFERENCES cash_row (id),
    UNIQUE (entry_id, line_no),
    CHECK ((entry_id IS NULL) = (line_no IS NULL)),
    CHECK ((entry_id IS NULL) <> (cash_row IS NULL))
);

CREATE TABLE IF NOT EXISTS bank_group_audit (
    id             INTEGER PRIMARY KEY,
    at             TEXT    NOT NULL,
    user           TEXT    NOT NULL CHECK (user <> ''),
    action         TEXT    NOT NULL CHECK (action IN ('match', 'unmatch')),
    group_id       INTEGER NOT NULL,
    book_lines     TEXT    NOT NULL,
    statement_rows TEXT    NOT NULL,
    fee_entry      INTEGER,
    reason         TEXT    NOT NULL CHECK (reason <> ''),
    os_user        TEXT,
    channel        TEXT
);

CREATE TRIGGER IF NOT EXISTS bank_group_audit_update BEFORE UPDATE ON bank_group_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER IF NOT EXISTS bank_group_audit_delete BEFORE DELETE ON bank_group_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;

-- Every matched pair, single or group. Readers that ask what is matched read this.
DROP VIEW IF EXISTS bank_linked;
CREATE VIEW bank_linked (group_id, match_id, statement_row, entry_id, line_no, cash_row) AS
    SELECT NULL, id, statement_row, entry_id, line_no, cash_row FROM bank_match
    UNION ALL
    SELECT r.group_id, NULL, r.statement_row, l.entry_id, l.line_no, l.cash_row
    FROM bank_group_row r JOIN bank_group_line l ON l.group_id = r.group_id;

-- A statement row or a book line is in one match only, single or group.
CREATE TRIGGER IF NOT EXISTS bank_match_not_grouped BEFORE INSERT ON bank_match
WHEN EXISTS (SELECT 1 FROM bank_group_row WHERE statement_row = NEW.statement_row)
    OR EXISTS (SELECT 1 FROM bank_group_line
               WHERE cash_row = NEW.cash_row OR (entry_id = NEW.entry_id AND line_no = NEW.line_no))
BEGIN SELECT RAISE(ABORT, 'התנועה או שורת הבנק כבר בהתאמה קבוצתית'); END;
CREATE TRIGGER IF NOT EXISTS bank_group_row_not_matched BEFORE INSERT ON bank_group_row
WHEN EXISTS (SELECT 1 FROM bank_match WHERE statement_row = NEW.statement_row)
BEGIN SELECT RAISE(ABORT, 'שורת הבנק כבר הותאמה'); END;
CREATE TRIGGER IF NOT EXISTS bank_group_line_not_matched BEFORE INSERT ON bank_group_line
WHEN EXISTS (SELECT 1 FROM bank_match
             WHERE cash_row = NEW.cash_row OR (entry_id = NEW.entry_id AND line_no = NEW.line_no))
BEGIN SELECT RAISE(ABORT, 'התנועה כבר הותאמה'); END;

-- As for a single match: a grouped journal line may not change, undo the group first.
CREATE TRIGGER IF NOT EXISTS bank_group_journal_update BEFORE UPDATE ON journal_line
WHEN EXISTS (SELECT 1 FROM bank_group_line WHERE entry_id = OLD.entry_id AND line_no = OLD.line_no)
BEGIN SELECT RAISE(ABORT, 'התנועה הותאמה לבנק, יש לבטל את ההתאמה לפני תיקון'); END;
CREATE TRIGGER IF NOT EXISTS bank_group_line_delete BEFORE DELETE ON journal_line
WHEN EXISTS (SELECT 1 FROM bank_group_line WHERE entry_id = OLD.entry_id AND line_no = OLD.line_no)
BEGIN SELECT RAISE(ABORT, 'התנועה הותאמה לבנק, יש לבטל את ההתאמה לפני תיקון'); END;
CREATE TRIGGER IF NOT EXISTS bank_group_entry_date BEFORE UPDATE OF date ON journal_entry
WHEN NEW.date IS NOT OLD.date AND EXISTS (SELECT 1 FROM bank_group_line WHERE entry_id = OLD.id)
BEGIN SELECT RAISE(ABORT, 'התנועה הותאמה לבנק, יש לבטל את ההתאמה לפני תיקון'); END;
