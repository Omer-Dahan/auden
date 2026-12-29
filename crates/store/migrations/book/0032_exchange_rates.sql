-- Daily exchange rates. The rate is shekels for one unit of the currency, in millionths.
CREATE TABLE exchange_rate (
    currency TEXT    NOT NULL,
    date     TEXT    NOT NULL,
    rate     INTEGER NOT NULL CHECK (rate > 0),
    PRIMARY KEY (currency, date)
);
