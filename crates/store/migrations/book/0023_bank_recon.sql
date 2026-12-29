-- Bank reconciliation: active matches and the append-only log of matching and unmatching.
CREATE TABLE bank_match (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    statement_row INTEGER NOT NULL UNIQUE REFERENCES bank_statement_row (id),
    entry_id      INTEGER,
    line_no       INTEGER,
    cash_row      INTEGER UNIQUE REFERENCES cash_row (id),
    matched_at    TEXT    NOT NULL,
    matched_by    TEXT    NOT NULL CHECK (matched_by <> ''),
    UNIQUE (entry_id, line_no),
    CHECK ((entry_id IS NULL) = (line_no IS NULL)),
    CHECK ((entry_id IS NULL) <> (cash_row IS NULL))
);

CREATE TABLE bank_match_audit (
    id            INTEGER PRIMARY KEY,
    at            TEXT    NOT NULL,
    user          TEXT    NOT NULL CHECK (user <> ''),
    action        TEXT    NOT NULL CHECK (action IN ('match', 'unmatch')),
    match_id      INTEGER NOT NULL,
    book_line     TEXT    NOT NULL,
    statement_row INTEGER NOT NULL
);

CREATE TRIGGER bank_match_audit_update BEFORE UPDATE ON bank_match_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER bank_match_audit_delete BEFORE DELETE ON bank_match_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;

-- A matched journal line may not change under the match: unmatch it first.
CREATE TRIGGER bank_match_line_update BEFORE UPDATE ON journal_line
WHEN EXISTS (SELECT 1 FROM bank_match WHERE entry_id = OLD.entry_id AND line_no = OLD.line_no)
BEGIN SELECT RAISE(ABORT, 'התנועה הותאמה לבנק, יש לבטל את ההתאמה לפני תיקון'); END;
CREATE TRIGGER bank_match_line_delete BEFORE DELETE ON journal_line
WHEN EXISTS (SELECT 1 FROM bank_match WHERE entry_id = OLD.entry_id AND line_no = OLD.line_no)
BEGIN SELECT RAISE(ABORT, 'התנועה הותאמה לבנק, יש לבטל את ההתאמה לפני תיקון'); END;
CREATE TRIGGER bank_match_entry_date BEFORE UPDATE OF date ON journal_entry
WHEN NEW.date IS NOT OLD.date AND EXISTS (SELECT 1 FROM bank_match WHERE entry_id = OLD.id)
BEGIN SELECT RAISE(ABORT, 'התנועה הותאמה לבנק, יש לבטל את ההתאמה לפני תיקון'); END;
