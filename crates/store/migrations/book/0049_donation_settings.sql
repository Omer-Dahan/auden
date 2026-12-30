-- The public institution behind the book and its donation settings. A NULL kind means the
-- business is not a public institution.
ALTER TABLE book_settings ADD COLUMN institution_kind TEXT
    CHECK (institution_kind IN ('association', 'public_company', 'trust'));
ALTER TABLE book_settings ADD COLUMN institution_tax_file TEXT NOT NULL DEFAULT '';
ALTER TABLE book_settings ADD COLUMN section46_from TEXT;
ALTER TABLE book_settings ADD COLUMN donation_income_account INTEGER REFERENCES account (code);

-- A receipt type for donations made without a section 46 approval.
ALTER TABLE register_code ADD COLUMN donation INTEGER NOT NULL DEFAULT 0
    CHECK (donation = 0 OR list = 'receipt_type');
