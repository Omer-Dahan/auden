-- A closed calendar month is locked like a closed tax year. The triggers of 0039 all read
-- closed_period, so widening the view covers every table they guard.
CREATE TABLE closed_month (
    month TEXT PRIMARY KEY CHECK (month GLOB '[0-9][0-9][0-9][0-9]-[0-1][0-9]')
);

DROP VIEW closed_period;
CREATE VIEW closed_period (year, first_day, next_day) AS
    SELECT c.year,
           printf('%04d-%02d-01', c.year, s.fiscal_start_month),
           printf('%04d-%02d-01', c.year + 1, s.fiscal_start_month)
    FROM closed_year c, book_settings s
    UNION ALL
    SELECT CAST(substr(month, 1, 4) AS INTEGER), month || '-01', date(month || '-01', '+1 month')
    FROM closed_month;

-- Who reopened which month, and why.
CREATE TABLE month_audit (
    id      INTEGER PRIMARY KEY,
    at      TEXT NOT NULL,
    user    TEXT NOT NULL CHECK (user <> ''),
    month   TEXT NOT NULL,
    reason  TEXT NOT NULL CHECK (reason <> ''),
    os_user TEXT,
    channel TEXT
);
CREATE TRIGGER month_audit_update BEFORE UPDATE ON month_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER month_audit_delete BEFORE DELETE ON month_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
