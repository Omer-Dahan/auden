-- The account each payment method of a receipt is debited to.
ALTER TABLE book_settings ADD COLUMN cash_account INTEGER REFERENCES account (code);
ALTER TABLE book_settings ADD COLUMN cheque_account INTEGER REFERENCES account (code);
ALTER TABLE book_settings ADD COLUMN bank_account INTEGER REFERENCES account (code);
ALTER TABLE book_settings ADD COLUMN card_account INTEGER REFERENCES account (code);
