-- Statement intakes, an opening balance per bank account, and the reason and day window of a
-- match in its audit log. Matches that lost their book line are removed and logged.
CREATE TABLE bank_intake (
    id          INTEGER PRIMARY KEY,
    bank        INTEGER NOT NULL,
    branch      INTEGER NOT NULL,
    number      INTEGER NOT NULL,
    file_name   TEXT    NOT NULL,
    fingerprint TEXT    NOT NULL,
    at          TEXT    NOT NULL,
    user        TEXT    NOT NULL CHECK (user <> ''),
    FOREIGN KEY (bank, branch, number) REFERENCES bank_account (bank, branch, number)
);

ALTER TABLE bank_statement_row ADD COLUMN intake_id INTEGER REFERENCES bank_intake (id);

-- Both set or both NULL. The balance is the one the bank showed before the rows of that day.
ALTER TABLE bank_account ADD COLUMN opening_balance INTEGER;
ALTER TABLE bank_account ADD COLUMN opening_date TEXT;

ALTER TABLE bank_match_audit ADD COLUMN reason TEXT NOT NULL DEFAULT '';
ALTER TABLE bank_match_audit ADD COLUMN window_days INTEGER;

CREATE TEMP TABLE bank_orphan AS
SELECT m.id, m.statement_row,
       CASE WHEN m.cash_row IS NULL THEN 'j' || m.entry_id || '.' || m.line_no
            ELSE 'c' || m.cash_row END AS book_line
FROM bank_match m
WHERE (m.cash_row IS NULL AND NOT EXISTS
          (SELECT 1 FROM journal_line l WHERE l.entry_id = m.entry_id AND l.line_no = m.line_no))
   OR (m.cash_row IS NOT NULL AND NOT EXISTS (SELECT 1 FROM cash_row c WHERE c.id = m.cash_row));

INSERT INTO bank_match_audit (at, user, action, match_id, book_line, statement_row, reason)
SELECT strftime('%Y-%m-%dT%H:%M:%S+00:00', 'now'), 'שדרוג הספר', 'unmatch', id, book_line,
       statement_row, 'ניקוי התאמה שתנועת הספר שלה נמחקה'
FROM bank_orphan ORDER BY id;

DELETE FROM bank_match WHERE id IN (SELECT id FROM bank_orphan);
DROP TABLE bank_orphan;

UPDATE bank_statement_row
SET matched = EXISTS (SELECT 1 FROM bank_match m WHERE m.statement_row = bank_statement_row.id);
