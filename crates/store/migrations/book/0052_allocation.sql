-- Allocation numbers of the tax authority (Israel Invoices). No row means a document was never
-- checked, so nothing is filled in for documents issued before this migration.
ALTER TABLE document ADD COLUMN issued_at TEXT;
ALTER TABLE customer ADD COLUMN vat_dealer INTEGER CHECK (vat_dealer IN (0, 1)); -- NULL = unknown

CREATE TABLE allocation_threshold (
    from_date TEXT    PRIMARY KEY,
    amount    INTEGER NOT NULL CHECK (amount >= 0)          -- agorot, before VAT
);
INSERT INTO allocation_threshold (from_date, amount) VALUES
    ('2024-05-05', 2500000), ('2025-01-01', 2000000),
    ('2026-01-01', 1000000), ('2026-06-01', 500000);

-- No closed year triggers: a number may arrive after the year is closed.
CREATE TABLE allocation (
    document_id         INTEGER PRIMARY KEY REFERENCES document (id),
    invoice_id          TEXT    NOT NULL CHECK (length(invoice_id) BETWEEN 1 AND 50),
    action              INTEGER CHECK (action IN (3, 4)),
    status              TEXT    NOT NULL CHECK (status IN ('not_required', 'needs_details', 'pending',
                            'unknown', 'error', 'approved', 'refused', 'decision_pending', 'decision_sent')),
    confirmation_number TEXT    CHECK (length(confirmation_number) BETWEEN 9 AND 30
                                       AND confirmation_number NOT GLOB '*[^0-9]*'),
    source              TEXT    CHECK (source IN ('manual', 'api', 'broker')),
    requested_at        TEXT,
    approved_at         TEXT,
    decision            TEXT    CHECK (decision IN ('cancel', 'continue', 'reverse', 'hearing')),
    decided_at          TEXT,
    decision_sent_at    TEXT,
    replaces            INTEGER REFERENCES document (id),
    error_code          INTEGER,
    error_text          TEXT,
    CHECK ((status = 'approved') = (confirmation_number IS NOT NULL)),
    CHECK ((confirmation_number IS NULL) = (source IS NULL)),
    CHECK (status NOT IN ('decision_pending', 'decision_sent') OR decision IS NOT NULL)
);
-- Reverse charge and pro forma documents share an invoice id, and carry an action.
CREATE UNIQUE INDEX allocation_invoice_id ON allocation (invoice_id) WHERE action IS NULL;
CREATE INDEX allocation_open ON allocation (status) WHERE status NOT IN ('not_required', 'approved');

CREATE TABLE allocation_attempt (                            -- append only, never a token
    id          INTEGER PRIMARY KEY,
    document_id INTEGER NOT NULL REFERENCES document (id),
    at          TEXT    NOT NULL,
    os_user     TEXT,
    channel     TEXT,
    environment TEXT    NOT NULL CHECK (environment IN ('sandbox', 'production')),
    service     TEXT    NOT NULL CHECK (service IN ('approval', 'multi', 'cancel', 'continue', 'hearing')),
    phase       TEXT    NOT NULL CHECK (phase IN ('sent', 'answered', 'failed')),
    http_status INTEGER,
    error_code  INTEGER,
    batch_id    TEXT,
    body        TEXT    NOT NULL
);
CREATE INDEX allocation_attempt_document ON allocation_attempt (document_id, id);

CREATE TABLE expense_allocation (
    invoice             INTEGER PRIMARY KEY REFERENCES expense_invoice (number),
    confirmation_number TEXT NOT NULL CHECK (length(confirmation_number) BETWEEN 9 AND 30
                                             AND confirmation_number NOT GLOB '*[^0-9]*'),
    entered_at          TEXT NOT NULL,
    verified_at         TEXT
);

CREATE TRIGGER allocation_identity BEFORE UPDATE ON allocation
WHEN NEW.document_id IS NOT OLD.document_id OR NEW.invoice_id IS NOT OLD.invoice_id
BEGIN SELECT RAISE(ABORT, 'allocation identity is immutable'); END;
-- A number typed by hand stays correctable.
CREATE TRIGGER allocation_approved BEFORE UPDATE ON allocation
WHEN OLD.status = 'approved' AND OLD.source <> 'manual'
BEGIN SELECT RAISE(ABORT, 'approved allocation is immutable'); END;
CREATE TRIGGER allocation_delete BEFORE DELETE ON allocation
BEGIN SELECT RAISE(ABORT, 'allocation cannot be deleted'); END;
CREATE TRIGGER allocation_attempt_update BEFORE UPDATE ON allocation_attempt
BEGIN SELECT RAISE(ABORT, 'allocation attempt log is append only'); END;
CREATE TRIGGER allocation_attempt_delete BEFORE DELETE ON allocation_attempt
BEGIN SELECT RAISE(ABORT, 'allocation attempt log is append only'); END;
