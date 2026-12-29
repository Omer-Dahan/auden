-- Correction of cheque due dates (תיקון תאריכי פרעון), issued cheques and cheque statuses.
DROP TRIGGER receipt_line_update;
CREATE TRIGGER receipt_line_update BEFORE UPDATE ON receipt_line
WHEN NEW.receipt_number IS NOT OLD.receipt_number OR NEW.line_no IS NOT OLD.line_no
  OR NEW.bank IS NOT OLD.bank OR NEW.branch IS NOT OLD.branch
  OR NEW.cheque_number IS NOT OLD.cheque_number
BEGIN SELECT RAISE(ABORT, 'receipt is immutable'); END;

CREATE TABLE issued_cheque (
    id       INTEGER PRIMARY KEY,
    bank     INTEGER NOT NULL CHECK (bank > 0),
    branch   INTEGER NOT NULL CHECK (branch > 0),
    number   INTEGER NOT NULL CHECK (number > 0),
    payee    TEXT    NOT NULL CHECK (payee <> ''),
    amount   INTEGER NOT NULL CHECK (amount > 0),
    due_date TEXT    NOT NULL,
    status   TEXT    NOT NULL DEFAULT 'active'
             CHECK (status IN ('active', 'bounced', 'cancelled')),
    UNIQUE (bank, branch, number)
);

-- A received cheque with no row here is active.
CREATE TABLE received_cheque_status (
    receipt_number INTEGER NOT NULL,
    line_no        INTEGER NOT NULL,
    status         TEXT    NOT NULL CHECK (status IN ('active', 'bounced', 'cancelled')),
    PRIMARY KEY (receipt_number, line_no),
    FOREIGN KEY (receipt_number, line_no) REFERENCES receipt_line (receipt_number, line_no)
);

CREATE TABLE cheque_audit (
    id        INTEGER PRIMARY KEY,
    at        TEXT    NOT NULL,
    user      TEXT    NOT NULL CHECK (user <> ''),
    direction TEXT    NOT NULL CHECK (direction IN ('received', 'issued')),
    bank      INTEGER NOT NULL,
    branch    INTEGER NOT NULL,
    number    INTEGER NOT NULL,
    old_due   TEXT    NOT NULL,
    new_due   TEXT    NOT NULL
);

CREATE TRIGGER cheque_audit_update BEFORE UPDATE ON cheque_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER cheque_audit_delete BEFORE DELETE ON cheque_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
