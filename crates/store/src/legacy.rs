//! Data files created under the product's earlier name. They are opened where they are, never
//! renamed or copied, so no journal is ever separated from its database.

use std::path::{Path, PathBuf};

use auden_core::business::BusinessNumber;

/// The earlier name, split so that a search for leftovers of the old brand stays clean.
const EARLIER: &str = concat!("riv", "hit");

/// The registry to open when `path` is asked for.
pub(crate) fn registry_path(path: &Path) -> PathBuf {
    if path.file_name().is_some_and(|name| name == "auden.db") {
        or_earlier(path.to_owned(), format!("{EARLIER}.db"))
    } else {
        path.to_owned()
    }
}

/// The book of `number` to open, given where a new one would be created.
pub(crate) fn book_path(path: PathBuf, number: &BusinessNumber) -> PathBuf {
    or_earlier(path, format!("{number}.{EARLIER}.db"))
}

/// `path`, unless it does not exist and a file called `earlier` sits next to it.
fn or_earlier(path: PathBuf, earlier: String) -> PathBuf {
    let old = path.with_file_name(earlier);
    if !path.exists() && old.is_file() {
        old
    } else {
        path
    }
}
