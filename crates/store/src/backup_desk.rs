//! The backups a user takes from the program: where they go, how many are kept, whether the book
//! changed since the last one, and which ones are there.

use std::path::{Path, PathBuf};

use auden_core::business::BusinessNumber;
use chrono::{Local, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::upgrade::{self, Reason};
use crate::{BusinessDb, StoreError, backup, create_data_dirs};

/// A book without a backup for this long is worth a warning.
const STALE_DAYS: i64 = 7;
/// How many backups a list shows.
const LISTED: usize = 20;

/// What happens to a changed book when the program closes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnClose {
    #[default]
    Always,
    Ask,
    Never,
}

impl OnClose {
    fn code(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Ask => "ask",
            Self::Never => "never",
        }
    }

    fn of_code(code: &str) -> Self {
        match code {
            "ask" => Self::Ask,
            "never" => Self::Never,
            _ => Self::Always,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSettings {
    /// `None` for `backups/` next to the registry.
    pub folder: Option<PathBuf>,
    /// A second folder that gets a copy of every backup.
    pub extra: Option<PathBuf>,
    /// How many of the newest automatic backups are kept, beside the daily and monthly ones.
    pub keep: u32,
    pub on_close: OnClose,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            folder: None,
            extra: None,
            keep: upgrade::KEEP,
            on_close: OnClose::Always,
        }
    }
}

/// A backup that was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub file: PathBuf,
    /// Why the second folder did not get its copy.
    pub extra_error: Option<String>,
}

/// A backup file of one business, as its folder has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBackup {
    pub path: PathBuf,
    pub taken: NaiveDateTime,
    pub kind: BackupKind,
    pub bytes: u64,
    /// The file passed every check of a restore.
    pub sound: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupKind {
    Manual,
    Automatic,
    BeforeUpgrade,
}

/// Why the backups of a changed book need attention.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupWarning {
    /// The last attempt failed, with this reason.
    Failed(String),
    /// No backup for a week. `None` when there never was one.
    Old(Option<NaiveDate>),
}

impl BusinessDb {
    pub fn backup_settings(&self) -> Result<BackupSettings, StoreError> {
        let found = self
            .conn
            .query_row(
                "SELECT folder, extra, keep, on_close FROM backup_setting",
                [],
                |row| {
                    Ok(BackupSettings {
                        folder: row.get::<_, Option<String>>(0)?.map(PathBuf::from),
                        extra: row.get::<_, Option<String>>(1)?.map(PathBuf::from),
                        keep: row.get(2)?,
                        on_close: OnClose::of_code(&row.get::<_, String>(3)?),
                    })
                },
            )
            .optional()?;
        Ok(found.unwrap_or_default())
    }

    pub fn save_backup_settings(&self, settings: &BackupSettings) -> Result<(), StoreError> {
        let text = |path: &Option<PathBuf>| {
            path.as_deref()
                .map(|p| {
                    p.to_str()
                        .ok_or_else(|| StoreError::PathNotUtf8(p.to_owned()))
                        .map(str::to_owned)
                })
                .transpose()
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO backup_setting VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                text(&settings.folder)?,
                text(&settings.extra)?,
                settings.keep.max(1),
                settings.on_close.code(),
            ],
        )?;
        Ok(())
    }

    /// The folder backups are written to.
    pub fn backup_folder(&self) -> Result<PathBuf, StoreError> {
        let chosen = self.backup_settings()?.folder;
        Ok(chosen.unwrap_or_else(|| upgrade::backups_dir(&self.path)))
    }

    /// A backup the user asked for. It is never removed automatically.
    pub fn backup_now(&self, number: &BusinessNumber) -> Result<Written, StoreError> {
        let run = self.write_checked(number, "");
        self.finish(number, "manual", run)
    }

    /// An automatic backup, unless the newest one already holds exactly this book.
    pub fn backup_if_changed(
        &self,
        number: &BusinessNumber,
    ) -> Result<Option<Written>, StoreError> {
        let run = (|| {
            let newest = self.newest(number)?;
            let file = self.write_checked(number, "_auto")?;
            if newest.is_some_and(|newest| same_bytes(&newest, &file)) {
                std::fs::remove_file(&file)?;
                return Ok(None);
            }
            Ok(Some(file))
        })();
        match run {
            Ok(None) => Ok(None),
            Ok(Some(file)) => {
                let written = self.finish(number, "close", Ok(file))?;
                self.prune(number)?;
                Ok(Some(written))
            }
            Err(error) => self.finish(number, "close", Err(error)).map(Some),
        }
    }

    /// Whether the book differs from its newest backup.
    pub fn backup_needed(&self, number: &BusinessNumber) -> Result<bool, StoreError> {
        let Some(newest) = self.newest(number)? else {
            return Ok(true);
        };
        let probe = self.write_checked(number, "_probe")?;
        let same = same_bytes(&newest, &probe);
        std::fs::remove_file(&probe)?;
        Ok(!same)
    }

    /// The newest backups of the business, newest first. The default folder is read too, since
    /// the backups taken before an upgrade stay there.
    pub fn recent_backups(&self, number: &BusinessNumber) -> Result<Vec<StoredBackup>, StoreError> {
        let mut found = self.files(number)?;
        found.truncate(LISTED);
        for file in &mut found {
            file.sound = backup::verify_backup(&file.path).is_ok();
        }
        Ok(found)
    }

    /// What the home screen should say about the backups, if anything.
    pub fn backup_warning(
        &self,
        number: &BusinessNumber,
        now: NaiveDateTime,
    ) -> Result<Option<BackupWarning>, StoreError> {
        let failed: Option<String> = self
            .conn
            .query_row(
                "SELECT error FROM backup_log WHERE number = ?1 ORDER BY id DESC LIMIT 1",
                [number.as_str()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        let last = self.files(number)?.first().map(|file| file.taken);
        let since = match last {
            Some(taken) => Some(taken),
            // A book that never had a backup counts from the day it was made.
            None => std::fs::metadata(self.book_path(number)?)
                .and_then(|file| file.created())
                .ok()
                .map(|made| chrono::DateTime::<Local>::from(made).naive_local()),
        };
        let old = since.is_some_and(|since| (now.date() - since.date()).num_days() >= STALE_DAYS);
        // Comparing reads the whole book, so only a candidate for a warning is compared. A folder
        // that cannot be written to leaves the question open, which is worth saying.
        if failed.is_none() && !old || !self.backup_needed(number).unwrap_or(true) {
            return Ok(None);
        }
        Ok(Some(match failed {
            Some(reason) => BackupWarning::Failed(reason),
            None => BackupWarning::Old(last.map(|taken| taken.date())),
        }))
    }

    fn write_checked(&self, number: &BusinessNumber, suffix: &str) -> Result<PathBuf, StoreError> {
        let folder = self.backup_folder()?;
        create_data_dirs(&folder)?;
        let file = backup::write_backup(&self.path, number, &folder, suffix)?;
        if let Err(error) = backup::verify_backup(&file) {
            std::fs::remove_file(&file)?;
            return Err(error);
        }
        Ok(file)
    }

    /// Logs the run and copies a new backup to the second folder.
    fn finish(
        &self,
        number: &BusinessNumber,
        reason: &str,
        run: Result<PathBuf, StoreError>,
    ) -> Result<Written, StoreError> {
        upgrade::log(
            &self.conn,
            Some(number.as_str()),
            reason,
            run.as_ref().map(PathBuf::as_path),
        );
        let file = run?;
        let extra_error = match self.backup_settings()?.extra {
            Some(extra) => copy_into(&file, &extra).err().map(|e| e.to_string()),
            None => None,
        };
        Ok(Written { file, extra_error })
    }

    fn prune(&self, number: &BusinessNumber) -> Result<(), StoreError> {
        let settings = self.backup_settings()?;
        let now = Local::now().naive_local();
        for dir in [Some(self.backup_folder()?), settings.extra]
            .into_iter()
            .flatten()
        {
            upgrade::remove_expired(&dir, number.as_str(), backup::EXTENSION, now, settings.keep);
        }
        Ok(())
    }

    fn newest(&self, number: &BusinessNumber) -> Result<Option<PathBuf>, StoreError> {
        let folder = self.backup_folder()?;
        let newest = self
            .files(number)?
            .into_iter()
            .find(|file| file.path.parent() == Some(folder.as_path()));
        Ok(newest.map(|file| file.path))
    }

    /// The backup files of the business, newest first, not yet checked.
    fn files(&self, number: &BusinessNumber) -> Result<Vec<StoredBackup>, StoreError> {
        let mut dirs = vec![self.backup_folder()?, upgrade::backups_dir(&self.path)];
        dirs.dedup();
        let mut found = Vec::new();
        for dir in dirs {
            // A folder that is missing or unreadable lists nothing: writing to it is what fails,
            // and the page must stay open for another folder to be chosen.
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries {
                let path = entry?.path();
                let parsed = upgrade::parse(&path, number.as_str(), backup::EXTENSION);
                let Some((taken, reason)) = parsed else {
                    continue;
                };
                found.push(StoredBackup {
                    bytes: path.metadata()?.len(),
                    taken,
                    kind: match reason {
                        Reason::Manual => BackupKind::Manual,
                        Reason::Automatic => BackupKind::Automatic,
                        Reason::Safety => BackupKind::BeforeUpgrade,
                    },
                    sound: false,
                    path,
                });
            }
        }
        // Within one second the file written last is the newest.
        found.sort_by_cached_key(|file| {
            let written = file.path.metadata().and_then(|m| m.modified()).ok();
            std::cmp::Reverse((file.taken, written))
        });
        Ok(found)
    }
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    matches!((std::fs::read(a), std::fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

fn copy_into(file: &Path, folder: &Path) -> Result<(), StoreError> {
    let Some(name) = file.file_name() else {
        return Ok(());
    };
    create_data_dirs(folder)?;
    let target = folder.join(name);
    backup::write_new(&target, |partial| {
        std::fs::copy(file, partial)?;
        Ok(())
    })
}
