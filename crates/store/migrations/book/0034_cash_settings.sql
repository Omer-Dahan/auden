-- The code tables of the cash register: receipt, deposit and payment types and bank codes.
CREATE TABLE register_code (
    list      TEXT NOT NULL CHECK (list IN ('receipt_type', 'deposit_type', 'bank', 'payment_type')),
    code      INTEGER NOT NULL CHECK (code > 0),
    name      TEXT NOT NULL,
    -- Receipts of such a type are donations.
    section46 INTEGER NOT NULL DEFAULT 0 CHECK (section46 = 0 OR list = 'receipt_type'),
    PRIMARY KEY (list, code)
);

CREATE TABLE receipt_type_of (
    receipt_number INTEGER PRIMARY KEY REFERENCES receipt (number),
    type_code      INTEGER NOT NULL
);

-- Until when the institution's section 46 approval is valid.
ALTER TABLE book_settings ADD COLUMN section46_until TEXT;
