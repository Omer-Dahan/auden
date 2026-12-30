-- What was reported about a donation receipt, and the report number that came back. A row with
-- cancellation = 1 is the cancellation document of a reported receipt; it has no number until it
-- is reported itself. A receipt that was never reported has no row.
CREATE TABLE donation_report (
    receipt_number  INTEGER NOT NULL REFERENCES receipt_donation (receipt_number),
    cancellation    INTEGER NOT NULL CHECK (cancellation IN (0, 1)),
    -- The report number of the receipt that a cancellation document cancels.
    original_number TEXT,
    report_number   TEXT UNIQUE CHECK (report_number <> ''),
    PRIMARY KEY (receipt_number, cancellation),
    CHECK ((cancellation = 1) = (original_number IS NOT NULL)),
    CHECK (cancellation = 1 OR report_number IS NOT NULL)
);

CREATE TRIGGER donation_report_update BEFORE UPDATE ON donation_report
WHEN old.report_number IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'donation report is immutable'); END;
CREATE TRIGGER donation_report_delete BEFORE DELETE ON donation_report
BEGIN SELECT RAISE(ABORT, 'donation report is immutable'); END;
