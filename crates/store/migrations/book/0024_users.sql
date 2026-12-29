-- Users of the book, their roles and the log of sensitive actions.
CREATE TABLE app_user (
    id            INTEGER PRIMARY KEY,
    username      TEXT    NOT NULL UNIQUE COLLATE NOCASE CHECK (username <> ''),
    name          TEXT    NOT NULL CHECK (name <> ''),
    password_hash TEXT    NOT NULL,
    active        INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1))
);

CREATE TABLE role (
    name TEXT PRIMARY KEY CHECK (name <> '')
);

CREATE TABLE role_permission (
    role       TEXT NOT NULL REFERENCES role (name),
    permission TEXT NOT NULL CHECK (permission IN
        ('manage-settings', 'issue-documents', 'void-documents', 'manage-users', 'view-reports')),
    PRIMARY KEY (role, permission)
);

CREATE TABLE user_role (
    user_id INTEGER NOT NULL REFERENCES app_user (id),
    role    TEXT    NOT NULL REFERENCES role (name),
    PRIMARY KEY (user_id, role)
);

CREATE TABLE security_audit (
    id      INTEGER PRIMARY KEY,
    at      TEXT NOT NULL,
    actor   TEXT NOT NULL CHECK (actor <> ''),
    action  TEXT NOT NULL,
    subject TEXT NOT NULL
);

CREATE TRIGGER security_audit_update BEFORE UPDATE ON security_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER security_audit_delete BEFORE DELETE ON security_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;

-- The default administrator. '!' is not a hash, so no password opens the account.
INSERT INTO role (name) VALUES ('מנהל');
INSERT INTO role_permission (role, permission) VALUES
    ('מנהל', 'manage-settings'), ('מנהל', 'issue-documents'), ('מנהל', 'void-documents'),
    ('מנהל', 'manage-users'), ('מנהל', 'view-reports');
INSERT INTO app_user (username, name, password_hash) VALUES ('admin', 'מנהל המערכת', '!');
INSERT INTO user_role (user_id, role) SELECT id, 'מנהל' FROM app_user WHERE username = 'admin';
