-- Cancellation of receipts and deposits (ביטול קבלות, ביטול הפקדות). The receipt and the deposit
-- stay in the books under their numbers.
CREATE TABLE receipt_cancellation (
    receipt_number INTEGER PRIMARY KEY REFERENCES receipt (number),
    date           TEXT NOT NULL,
    at             TEXT NOT NULL,
    user           TEXT NOT NULL CHECK (user <> ''),
    reason         TEXT NOT NULL CHECK (reason <> '')
);

CREATE TABLE deposit_cancellation (
    kind   TEXT    NOT NULL,
    number INTEGER NOT NULL,
    date   TEXT    NOT NULL,
    at     TEXT    NOT NULL,
    user   TEXT    NOT NULL CHECK (user <> ''),
    reason TEXT    NOT NULL CHECK (reason <> ''),
    PRIMARY KEY (kind, number),
    FOREIGN KEY (kind, number) REFERENCES deposit (kind, number)
);

CREATE TRIGGER receipt_cancellation_update BEFORE UPDATE ON receipt_cancellation
BEGIN SELECT RAISE(ABORT, 'cancellation is immutable'); END;
CREATE TRIGGER receipt_cancellation_delete BEFORE DELETE ON receipt_cancellation
BEGIN SELECT RAISE(ABORT, 'cancellation is immutable'); END;
CREATE TRIGGER deposit_cancellation_update BEFORE UPDATE ON deposit_cancellation
BEGIN SELECT RAISE(ABORT, 'cancellation is immutable'); END;
CREATE TRIGGER deposit_cancellation_delete BEFORE DELETE ON deposit_cancellation
BEGIN SELECT RAISE(ABORT, 'cancellation is immutable'); END;

-- A line of a cancelled deposit stays listed in it and may be deposited again, so only lines
-- of live deposits are unique.
CREATE TABLE deposit_line_new (
    kind           TEXT    NOT NULL,
    number         INTEGER NOT NULL,
    receipt_number INTEGER NOT NULL,
    line_no        INTEGER NOT NULL,
    cancelled      INTEGER NOT NULL DEFAULT 0 CHECK (cancelled IN (0, 1)),
    PRIMARY KEY (kind, number, receipt_number, line_no),
    FOREIGN KEY (kind, number) REFERENCES deposit (kind, number),
    FOREIGN KEY (receipt_number, line_no) REFERENCES receipt_line (receipt_number, line_no)
);
INSERT INTO deposit_line_new (kind, number, receipt_number, line_no)
    SELECT kind, number, receipt_number, line_no FROM deposit_line;
DROP TABLE deposit_line;
ALTER TABLE deposit_line_new RENAME TO deposit_line;
CREATE UNIQUE INDEX deposit_line_live ON deposit_line (receipt_number, line_no)
    WHERE cancelled = 0;

CREATE TRIGGER deposit_line_update BEFORE UPDATE ON deposit_line
WHEN NEW.kind IS NOT OLD.kind OR NEW.number IS NOT OLD.number
  OR NEW.receipt_number IS NOT OLD.receipt_number OR NEW.line_no IS NOT OLD.line_no
  OR NEW.cancelled < OLD.cancelled
BEGIN SELECT RAISE(ABORT, 'deposit is immutable'); END;
CREATE TRIGGER deposit_line_delete BEFORE DELETE ON deposit_line
BEGIN SELECT RAISE(ABORT, 'deposit is immutable'); END;
