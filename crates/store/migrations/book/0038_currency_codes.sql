-- Currency codes added or renamed by the user, on top of the built-in list.
CREATE TABLE currency (
    code TEXT PRIMARY KEY,
    name TEXT NOT NULL CHECK (name <> '')
);
