-- Correction of transaction details (תיקון פרטי תנועות בקופה). Receipts and deposits stay
-- undeletable and keep their identity; only the details below may change, with an audit row.
ALTER TABLE receipt_line ADD COLUMN reference TEXT NOT NULL DEFAULT '';
ALTER TABLE deposit ADD COLUMN reference TEXT NOT NULL DEFAULT '';
ALTER TABLE deposit ADD COLUMN notes TEXT NOT NULL DEFAULT '';

DROP TRIGGER receipt_update;
CREATE TRIGGER receipt_update BEFORE UPDATE ON receipt
WHEN NEW.number IS NOT OLD.number OR NEW.customer IS NOT OLD.customer
BEGIN SELECT RAISE(ABORT, 'receipt is immutable'); END;

DROP TRIGGER receipt_line_update;
CREATE TRIGGER receipt_line_update BEFORE UPDATE ON receipt_line
WHEN NEW.receipt_number IS NOT OLD.receipt_number OR NEW.line_no IS NOT OLD.line_no
  OR NEW.bank IS NOT OLD.bank OR NEW.branch IS NOT OLD.branch
  OR NEW.cheque_number IS NOT OLD.cheque_number OR NEW.due_date IS NOT OLD.due_date
BEGIN SELECT RAISE(ABORT, 'receipt is immutable'); END;

DROP TRIGGER deposit_update;
CREATE TRIGGER deposit_update BEFORE UPDATE ON deposit
WHEN NEW.kind IS NOT OLD.kind OR NEW.number IS NOT OLD.number
  OR NEW.total IS NOT OLD.total OR NEW.status IS NOT OLD.status
BEGIN SELECT RAISE(ABORT, 'deposit is immutable'); END;

CREATE TABLE cash_audit (
    id      INTEGER PRIMARY KEY,
    at      TEXT NOT NULL,
    user    TEXT NOT NULL CHECK (user <> ''),
    line_id TEXT NOT NULL,
    field   TEXT NOT NULL,
    old     TEXT NOT NULL,
    new     TEXT NOT NULL
);

CREATE TRIGGER cash_audit_update BEFORE UPDATE ON cash_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER cash_audit_delete BEFORE DELETE ON cash_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
