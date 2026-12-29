//! Users, roles and permissions, and the hashing of passwords.

use std::fmt::Write;
use std::str::FromStr;

use pbkdf2::pbkdf2_hmac_array;
use pbkdf2::sha2::Sha256;

const SCHEME: &str = "pbkdf2-sha256";
/// The OWASP minimum for PBKDF2 with HMAC-SHA256.
const ROUNDS: u32 = 600_000;

#[derive(Debug, thiserror::Error)]
pub enum UserError {
    #[error("שם המשתמש הוא שדה חובה")]
    EmptyUsername,
    #[error("שם מלא הוא שדה חובה")]
    EmptyName,
    #[error("הסיסמה היא שדה חובה")]
    EmptyPassword,
    #[error("שם התפקיד הוא שדה חובה")]
    EmptyRoleName,
    #[error("למשתמש חייב להיות לפחות תפקיד אחד")]
    NoRole,
    #[error("כבר קיים משתמש בשם {0}")]
    DuplicateUsername(String),
    #[error("לא נמצא משתמש בשם {0}")]
    UserNotFound(String),
    #[error("כבר קיים תפקיד בשם {0}")]
    DuplicateRole(String),
    #[error("לא נמצא תפקיד בשם {0}")]
    RoleNotFound(String),
    #[error("{0} הוא המשתמש הפעיל האחרון שרשאי לנהל משתמשים, אי אפשר להשבית אותו")]
    LastUserManager(String),
    #[error(
        "הרשאה לא מוכרת: {0} (אפשרי: manage-settings, issue-documents, void-documents, \
         manage-users, view-reports)"
    )]
    UnknownPermission(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    ManageSettings,
    IssueDocuments,
    VoidDocuments,
    ManageUsers,
    ViewReports,
}

impl Permission {
    pub const ALL: [Self; 5] = [
        Self::ManageSettings,
        Self::IssueDocuments,
        Self::VoidDocuments,
        Self::ManageUsers,
        Self::ViewReports,
    ];

    /// The stored and typed form.
    pub fn code(self) -> &'static str {
        match self {
            Self::ManageSettings => "manage-settings",
            Self::IssueDocuments => "issue-documents",
            Self::VoidDocuments => "void-documents",
            Self::ManageUsers => "manage-users",
            Self::ViewReports => "view-reports",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ManageSettings => "ניהול הגדרות",
            Self::IssueDocuments => "הפקת מסמכים",
            Self::VoidDocuments => "ביטול מסמכים",
            Self::ManageUsers => "ניהול משתמשים",
            Self::ViewReports => "צפייה בדוחות",
        }
    }
}

impl FromStr for Permission {
    type Err = UserError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|permission| permission.code() == text.trim())
            .ok_or_else(|| UserError::UnknownPermission(text.to_owned()))
    }
}

/// The stored form of a password: `scheme$rounds$salt$hash`, the last two in hex.
pub fn hash_password(password: &str, salt: &[u8]) -> Result<String, UserError> {
    if password.is_empty() {
        return Err(UserError::EmptyPassword);
    }
    let hash = derive(password, salt, ROUNDS);
    Ok(format!("{SCHEME}${ROUNDS}${}${}", hex(salt), hex(&hash)))
}

/// False for anything that is not a hash of `password`, a locked account included.
pub fn verify_password(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    let [SCHEME, rounds, salt, expected] = parts[..] else {
        return false;
    };
    let (Ok(rounds), Some(salt)) = (rounds.parse(), unhex(salt)) else {
        return false;
    };
    let actual = hex(&derive(password, &salt, rounds));
    // Looks at every byte, so the time taken does not tell how much of the hash matched.
    actual.len() == expected.len()
        && actual
            .bytes()
            .zip(expected.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

fn derive(password: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
    pbkdf2_hmac_array::<Sha256, 32>(password.as_bytes(), salt, rounds)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a String cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}
