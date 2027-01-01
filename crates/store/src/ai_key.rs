//! The provider's key, one per user of the computer and outside every database, together with
//! the server it was typed for. It is handed out for that server only.
//!
//! On Windows the file is encrypted with DPAPI, so only the same Windows user can read it. On
//! Linux it is plain text readable by its owner only.

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::{AiSettingsError, StoreError};

const FILE: &str = "ai-key";
const MIN_KEY: usize = 8;
const SHOWN: usize = 4;

/// A key read from the store. It is never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct AiKey(String);

impl AiKey {
    /// For the request that is sent to the provider, and nothing else.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    /// The only part of a key that is ever shown.
    pub fn last_four(&self) -> &str {
        let start = self
            .0
            .char_indices()
            .rev()
            .nth(SHOWN - 1)
            .map_or(0, |(at, _)| at);
        &self.0[start..]
    }
}

impl fmt::Debug for AiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AiKey(..)")
    }
}

/// What is saved: the server, and the key typed for it.
#[derive(Debug)]
pub struct StoredKey {
    pub server: String,
    pub key: AiKey,
}

#[derive(Debug, Clone)]
pub struct KeyStore {
    dir: PathBuf,
}

impl KeyStore {
    /// The folder of the current user: `%LOCALAPPDATA%\Auden`, or `~/.config/auden`.
    pub fn for_user() -> Result<Self, StoreError> {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let dir = if cfg!(windows) {
            var("LOCALAPPDATA").map(|dir| dir.join("Auden"))
        } else {
            var("XDG_CONFIG_HOME")
                .or_else(|| var("HOME").map(|home| home.join(".config")))
                .map(|dir| dir.join("auden"))
        };
        dir.map(Self::at)
            .ok_or_else(|| AiSettingsError::NoUserFolder.into())
    }

    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(FILE)
    }

    /// Replaces the saved key. Errors never quote it.
    pub fn save(&self, server: &str, key: &str) -> Result<(), StoreError> {
        let server = server.trim().trim_end_matches('/');
        let key = key.trim();
        if server.is_empty() || server.contains(['\r', '\n']) {
            return Err(AiSettingsError::NoServer.into());
        }
        if key.len() < MIN_KEY || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(AiSettingsError::BadKey(MIN_KEY).into());
        }
        let sealed = seal(format!("{server}\n{key}").as_bytes())?;
        write_private(&self.dir, &self.path(), &sealed)?;
        Ok(())
    }

    pub fn stored(&self) -> Result<Option<StoredKey>, StoreError> {
        let sealed = match std::fs::read(self.path()) {
            Ok(sealed) => sealed,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let text = String::from_utf8(open(&sealed)?).ok();
        let parts = text.as_deref().and_then(|text| text.split_once('\n'));
        let (server, key) = parts.ok_or(AiSettingsError::UnreadableKey)?;
        Ok(Some(StoredKey {
            server: server.to_owned(),
            key: AiKey(key.to_owned()),
        }))
    }

    /// The key, if it was typed for `server`.
    pub fn key_for(&self, server: &str) -> Result<Option<AiKey>, StoreError> {
        let server = server.trim().trim_end_matches('/');
        Ok(self
            .stored()?
            .filter(|stored| stored.server == server)
            .map(|stored| stored.key))
    }

    /// Returns whether there was a key.
    pub fn delete(&self) -> Result<bool, StoreError> {
        match std::fs::remove_file(self.path()) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err.into()),
        }
    }

    /// Drops a key that was typed for another server, or that cannot be read.
    pub(crate) fn delete_unless_for(&self, server: &str) -> Result<(), StoreError> {
        if !matches!(self.key_for(server), Ok(Some(_))) {
            self.delete()?;
        }
        Ok(())
    }
}

/// Written beside the target and renamed over it, so the file is private from its first byte
/// and never half written.
fn write_private(dir: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(dir)?;

    let partial = dir.join(format!("{FILE}.{}.partial", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&partial).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&partial, target)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

#[cfg(not(windows))]
fn seal(plain: &[u8]) -> Result<Vec<u8>, StoreError> {
    Ok(plain.to_vec())
}

#[cfg(not(windows))]
fn open(sealed: &[u8]) -> Result<Vec<u8>, StoreError> {
    Ok(sealed.to_vec())
}

#[cfg(windows)]
fn seal(plain: &[u8]) -> Result<Vec<u8>, StoreError> {
    dpapi::run(plain, true).map_err(|err| io::Error::other(err.to_string()).into())
}

#[cfg(windows)]
fn open(sealed: &[u8]) -> Result<Vec<u8>, StoreError> {
    dpapi::run(sealed, false).map_err(|_| AiSettingsError::UnreadableKey.into())
}

#[cfg(windows)]
mod dpapi {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use windows::core::PCWSTR;

    /// Encrypts or decrypts for the current Windows user.
    pub(super) fn run(input: &[u8], protect: bool) -> windows::core::Result<Vec<u8>> {
        let source = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(input.len()).unwrap_or(u32::MAX),
            pbData: input.as_ptr().cast_mut(),
        };
        let mut result = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `source` points at `input` for the whole call, which does not write to it.
        // `result` is read only after success, and its buffer is freed exactly once.
        unsafe {
            if protect {
                CryptProtectData(
                    &source,
                    PCWSTR::null(),
                    None,
                    None,
                    None,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut result,
                )?;
            } else {
                CryptUnprotectData(
                    &source,
                    None,
                    None,
                    None,
                    None,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut result,
                )?;
            }
            let output = std::slice::from_raw_parts(result.pbData, result.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(result.pbData.cast())));
            Ok(output)
        }
    }
}
