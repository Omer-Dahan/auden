-- Withholding tax (ניכוי מס במקור). A receipt total and a supplier payment amount are what was
-- settled before withholding; the money that moved is that less the withheld part. In agorot.
ALTER TABLE book_settings ADD COLUMN withholding_receivable_account INTEGER REFERENCES account (code);
ALTER TABLE book_settings ADD COLUMN withholding_payable_account INTEGER REFERENCES account (code);

CREATE TABLE receipt_withholding (
    receipt_number INTEGER PRIMARY KEY REFERENCES receipt (number),
    amount         INTEGER NOT NULL CHECK (amount > 0)
);

ALTER TABLE supplier_payment ADD COLUMN withheld INTEGER NOT NULL DEFAULT 0 CHECK (withheld >= 0);
