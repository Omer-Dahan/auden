-- The budget of an account for one month, in agorot, in the direction the account grows.
CREATE TABLE budget (
    account INTEGER NOT NULL REFERENCES account (code),
    year    INTEGER NOT NULL,
    month   INTEGER NOT NULL CHECK (month BETWEEN 1 AND 12),
    amount  INTEGER NOT NULL CHECK (amount >= 0),
    PRIMARY KEY (account, year, month)
);
