//! The data folder that several users of one machine share, named by `AUDEN_DATA_DIR`. What is
//! created inside it is writable by the group; everything else keeps the usual modes.

use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const DATA_DIR_ENV: &str = "AUDEN_DATA_DIR";

static CHOSEN: OnceLock<PathBuf> = OnceLock::new();

/// Names the shared folder in place of `AUDEN_DATA_DIR`. Called at most once, at startup.
pub fn set_data_dir(dir: PathBuf) {
    // The folder of a process never changes, so a second call has nothing to do.
    let _ = CHOSEN.set(dir);
}

fn data_dir() -> Option<PathBuf> {
    CHOSEN.get().cloned().or_else(|| {
        std::env::var_os(DATA_DIR_ENV)
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
    })
}

/// The registry to open when none is named: in the shared folder if there is one, otherwise in
/// the working directory.
pub fn default_registry() -> PathBuf {
    data_dir().unwrap_or_default().join("auden.db")
}

pub(crate) fn is_shared(path: &Path) -> bool {
    let Some(dir) = data_dir() else {
        return false;
    };
    match (std::path::absolute(path), std::path::absolute(dir)) {
        (Ok(path), Ok(dir)) => path.starts_with(dir),
        _ => false,
    }
}

/// `create_dir_all`, opening to the group whatever it creates inside the shared folder.
pub fn create_data_dirs(path: &Path) -> io::Result<()> {
    let missing: Vec<&Path> = path
        .ancestors()
        .take_while(|dir| is_shared(dir) && !dir.exists())
        .collect();
    std::fs::create_dir_all(path)?;
    missing.into_iter().rev().try_for_each(open_dir_to_group)
}

/// Inside the shared folder, creates `path` empty and group-writable unless it already exists.
/// SQLite gives its journal files the mode of the database. Elsewhere this does nothing.
pub fn create_data_file(path: &Path) -> io::Result<()> {
    if !is_shared(path) {
        return Ok(());
    }
    match OpenOptions::new().write(true).create_new(true).open(path) {
        // The mode is set afterwards so that the umask cannot take the group's access away.
        Ok(_) => open_file_to_group(path),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(err),
    }
}

/// Opens a file that was created privately to the group, if it is in the shared folder.
pub fn share_with_group(path: &Path) -> io::Result<()> {
    if is_shared(path) {
        open_file_to_group(path)?;
    }
    Ok(())
}

/// The set-group-ID bit hands the folder's group on to what other users create in it.
#[cfg(unix)]
fn open_dir_to_group(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o2770))
}

#[cfg(unix)]
fn open_file_to_group(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))
}

/// Grants Modify to the local `Users` group, by SID so that it works in any display language.
/// Files and folders created inside inherit the grant.
#[cfg(windows)]
fn open_dir_to_group(dir: &Path) -> io::Result<()> {
    let output = std::process::Command::new("icacls")
        .arg(dir)
        .args(["/grant", "*S-1-5-32-545:(OI)(CI)M"])
        .output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "icacls: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

#[cfg(windows)]
fn open_file_to_group(_path: &Path) -> io::Result<()> {
    Ok(())
}
