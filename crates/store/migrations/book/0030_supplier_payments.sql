-- Cheques paid to suppliers. The expense invoices a payment closes are rows of expense_closing.
CREATE TABLE supplier_payment (
    number   INTEGER PRIMARY KEY,
    supplier INTEGER NOT NULL REFERENCES customer (id),
    date     TEXT    NOT NULL,
    amount   INTEGER NOT NULL CHECK (amount > 0),
    cheque   INTEGER NOT NULL REFERENCES issued_cheque (id)
);

CREATE TRIGGER supplier_payment_update BEFORE UPDATE ON supplier_payment
BEGIN SELECT RAISE(ABORT, 'supplier payment is immutable'); END;
CREATE TRIGGER supplier_payment_delete BEFORE DELETE ON supplier_payment
BEGIN SELECT RAISE(ABORT, 'supplier payment is immutable'); END;

ALTER TABLE expense_closing ADD COLUMN payment INTEGER REFERENCES supplier_payment (number);
