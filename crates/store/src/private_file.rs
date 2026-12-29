//! Files that hold book data are readable by their owner only, except inside the shared data folder.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

use crate::shared;

/// Creates `path`, which must not exist, with mode 0600, or 0660 when shared.
pub(crate) fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    shared::share_with_group(path)?;
    Ok(file)
}
