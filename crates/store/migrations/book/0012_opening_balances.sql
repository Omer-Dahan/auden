-- Opening balances typed per fiscal year, and closed years whose balances carry forward.
CREATE TABLE opening_balance (
    year    INTEGER NOT NULL,
    account INTEGER NOT NULL REFERENCES account (code),
    side    TEXT    NOT NULL CHECK (side IN ('debit', 'credit')),
    amount  INTEGER NOT NULL CHECK (amount > 0),
    PRIMARY KEY (year, account)
);

CREATE TABLE closed_year (
    year           INTEGER PRIMARY KEY,
    profit_account INTEGER NOT NULL REFERENCES account (code)
);
