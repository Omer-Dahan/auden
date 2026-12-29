//! Users, roles and their permissions. Every change leaves an audit row, written in the same
//! transaction.

use auden_core::user::{Permission, UserError, hash_password};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{BookDb, StoreError};

#[derive(Debug, Clone, Copy)]
pub struct NewUser<'a> {
    pub username: &'a str,
    pub name: &'a str,
    pub password: &'a str,
    pub roles: &'a [String],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub username: String,
    pub name: String,
    pub active: bool,
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Role {
    pub name: String,
    pub permissions: Vec<Permission>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityAuditRow {
    pub at: String,
    pub actor: String,
    pub action: String,
    pub subject: String,
}

impl BookDb {
    pub fn add_user(&self, actor: &str, user: NewUser<'_>) -> Result<(), StoreError> {
        let (username, name) = (user.username.trim(), user.name.trim());
        if username.is_empty() {
            return Err(UserError::EmptyUsername.into());
        }
        if name.is_empty() {
            return Err(UserError::EmptyName.into());
        }
        if user.roles.is_empty() {
            return Err(UserError::NoRole.into());
        }
        // Hashed before the write lock is taken, as it is slow on purpose.
        let salt: Vec<u8> = self
            .connection()
            .query_row("SELECT randomblob(16)", [], |row| row.get(0))?;
        let hash = hash_password(user.password, &salt)?;
        let tx = self.write()?;
        if find_user(&tx, username)?.is_some() {
            return Err(UserError::DuplicateUsername(username.to_owned()).into());
        }
        tx.execute(
            "INSERT INTO app_user (username, name, password_hash) VALUES (?1, ?2, ?3)",
            params![username, name, hash],
        )?;
        let id = tx.last_insert_rowid();
        for role in user.roles {
            let role = require_role(&tx, role)?;
            tx.execute(
                "INSERT OR IGNORE INTO user_role (user_id, role) VALUES (?1, ?2)",
                params![id, role],
            )?;
        }
        record(&tx, actor, "user-add", username)?;
        tx.commit()?;
        Ok(())
    }

    /// Ordered by username.
    pub fn list_users(&self) -> Result<Vec<User>, StoreError> {
        let conn = self.connection();
        let mut users =
            conn.prepare("SELECT id, username, name, active FROM app_user ORDER BY username")?;
        let mut roles =
            conn.prepare("SELECT role FROM user_role WHERE user_id = ?1 ORDER BY role")?;
        let mut list = Vec::new();
        let mut rows = users.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            list.push(User {
                username: row.get(1)?,
                name: row.get(2)?,
                active: row.get(3)?,
                roles: roles
                    .query_map([id], |role| role.get(0))?
                    .collect::<Result<_, _>>()?,
            });
        }
        Ok(list)
    }

    /// Users are never removed, so that the logs keep pointing at someone.
    pub fn deactivate_user(&self, actor: &str, username: &str) -> Result<(), StoreError> {
        let username = username.trim();
        let tx = self.write()?;
        let Some(id) = find_user(&tx, username)? else {
            return Err(UserError::UserNotFound(username.to_owned()).into());
        };
        let last_manager: bool = tx.query_row(
            "WITH manager AS (SELECT u.id FROM app_user u \
             JOIN user_role r ON r.user_id = u.id \
             JOIN role_permission p ON p.role = r.role \
             WHERE u.active = 1 AND p.permission = ?2) \
             SELECT EXISTS (SELECT 1 FROM manager WHERE id = ?1) \
             AND NOT EXISTS (SELECT 1 FROM manager WHERE id <> ?1)",
            params![id, Permission::ManageUsers.code()],
            |row| row.get(0),
        )?;
        if last_manager {
            return Err(UserError::LastUserManager(username.to_owned()).into());
        }
        tx.execute("UPDATE app_user SET active = 0 WHERE id = ?1", [id])?;
        record(&tx, actor, "user-deactivate", username)?;
        tx.commit()?;
        Ok(())
    }

    /// Whether any role of the user grants `permission`. An inactive user has none.
    pub fn has_permission(
        &self,
        username: &str,
        permission: Permission,
    ) -> Result<bool, StoreError> {
        let username = username.trim();
        let conn = self.connection();
        let Some(id) = find_user(conn, username)? else {
            return Err(UserError::UserNotFound(username.to_owned()).into());
        };
        let allowed = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM app_user u \
             JOIN user_role r ON r.user_id = u.id \
             JOIN role_permission p ON p.role = r.role \
             WHERE u.id = ?1 AND u.active = 1 AND p.permission = ?2)",
            params![id, permission.code()],
            |row| row.get(0),
        )?;
        Ok(allowed)
    }

    pub fn add_role(
        &self,
        actor: &str,
        name: &str,
        permissions: &[Permission],
    ) -> Result<(), StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(UserError::EmptyRoleName.into());
        }
        let tx = self.write()?;
        if require_role(&tx, name).is_ok() {
            return Err(UserError::DuplicateRole(name.to_owned()).into());
        }
        tx.execute("INSERT INTO role (name) VALUES (?1)", [name])?;
        record(&tx, actor, "role-add", name)?;
        for &permission in permissions {
            grant(&tx, actor, name, permission)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Granting what the role already has changes nothing.
    pub fn grant_permission(
        &self,
        actor: &str,
        role: &str,
        permission: Permission,
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
        let role = require_role(&tx, role)?;
        grant(&tx, actor, &role, permission)?;
        tx.commit()?;
        Ok(())
    }

    /// Ordered by name, each with its permissions in their fixed order.
    pub fn list_roles(&self) -> Result<Vec<Role>, StoreError> {
        let conn = self.connection();
        let mut roles = conn.prepare("SELECT name FROM role ORDER BY name")?;
        let mut granted = conn.prepare(
            "SELECT EXISTS (SELECT 1 FROM role_permission WHERE role = ?1 AND permission = ?2)",
        )?;
        let names = roles
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut list = Vec::new();
        for name in names {
            let mut permissions = Vec::new();
            for permission in Permission::ALL {
                let params = params![name, permission.code()];
                if granted.query_row(params, |row| row.get(0))? {
                    permissions.push(permission);
                }
            }
            list.push(Role { name, permissions });
        }
        Ok(list)
    }

    /// Records a sensitive action that changes something other than users and roles.
    pub fn record_settings_change(&self, actor: &str, subject: &str) -> Result<(), StoreError> {
        record(self.connection(), actor, SETTINGS_ACTION, subject)
    }

    /// Writes the audit row of a change on `conn`, which is the change's own transaction.
    pub(crate) fn audit(
        &self,
        conn: &Connection,
        action: &str,
        subject: &str,
    ) -> Result<(), StoreError> {
        record(conn, &self.actor, action, subject)
    }

    /// Oldest first.
    pub fn security_audit_log(&self) -> Result<Vec<SecurityAuditRow>, StoreError> {
        let mut statement = self
            .connection()
            .prepare("SELECT at, actor, action, subject FROM security_audit ORDER BY id")?;
        let rows = statement
            .query_map([], |row| {
                Ok(SecurityAuditRow {
                    at: row.get(0)?,
                    actor: row.get(1)?,
                    action: row.get(2)?,
                    subject: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
}

/// Settings live in tables that do not make a book worth keeping, and neither does their log.
pub(crate) const SETTINGS_ACTION: &str = "settings";

fn find_user(conn: &Connection, username: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT id FROM app_user WHERE username = ?1",
        [username],
        |row| row.get(0),
    )
    .optional()
}

/// The stored name of an existing role.
fn require_role(conn: &Connection, name: &str) -> Result<String, StoreError> {
    let name = name.trim();
    conn.query_row("SELECT name FROM role WHERE name = ?1", [name], |row| {
        row.get(0)
    })
    .optional()?
    .ok_or_else(|| UserError::RoleNotFound(name.to_owned()).into())
}

fn grant(
    conn: &Connection,
    actor: &str,
    role: &str,
    permission: Permission,
) -> Result<(), StoreError> {
    let added = conn.execute(
        "INSERT OR IGNORE INTO role_permission (role, permission) VALUES (?1, ?2)",
        params![role, permission.code()],
    )?;
    if added > 0 {
        let subject = format!("{role}: {}", permission.code());
        record(conn, actor, "role-grant", &subject)?;
    }
    Ok(())
}

fn record(conn: &Connection, actor: &str, action: &str, subject: &str) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO security_audit (at, actor, action, subject, os_user, channel) VALUES (?1, ?2, ?3, ?4, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
        params![
            chrono::Local::now().to_rfc3339(),
            actor.trim(),
            action,
            subject
        ],
    )?;
    Ok(())
}
