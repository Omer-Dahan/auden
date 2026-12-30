-- A donation receipt and what was true about it on the day it was issued.
CREATE TABLE receipt_donation (
    receipt_number INTEGER PRIMARY KEY REFERENCES receipt (number),
    donor_name     TEXT    NOT NULL,
    id_kind        TEXT    NOT NULL
        CHECK (id_kind IN ('person', 'company', 'foreign', 'none', 'anonymous')),
    id_number      TEXT,
    -- Whether it was issued under a valid section 46 approval.
    approved       INTEGER NOT NULL CHECK (approved IN (0, 1)),
    purpose        TEXT    NOT NULL DEFAULT '',
    issued_at      TEXT    NOT NULL,
    -- Rebuilt by this migration from today's card and settings. Such a receipt keeps the
    -- journal entry it got as an ordinary one.
    restored       INTEGER NOT NULL DEFAULT 0 CHECK (restored IN (0, 1))
);

INSERT INTO receipt_donation
    (receipt_number, donor_name, id_kind, id_number, approved, issued_at, restored)
SELECT r.number, c.name, CASE WHEN c.tax_id IS NULL THEN 'none' ELSE 'person' END, c.tax_id,
       COALESCE(k.section46 = 1 AND r.date <= s.section46_until
                AND (s.section46_from IS NULL OR r.date >= s.section46_from), 0),
       r.date, 1
FROM receipt r
JOIN receipt_type_of t ON t.receipt_number = r.number
JOIN register_code k ON k.list = 'receipt_type' AND k.code = t.type_code
JOIN customer c ON c.id = r.customer
CROSS JOIN book_settings s
WHERE k.section46 = 1 OR k.donation = 1;
