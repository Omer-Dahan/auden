-- The home dashboard of the book. An empty table means the default layout.
CREATE TABLE home_item (
    section  TEXT    NOT NULL CHECK (section IN ('card', 'action')),
    id       TEXT    NOT NULL,
    position INTEGER NOT NULL CHECK (position > 0),
    enabled  INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    PRIMARY KEY (section, id)
);
