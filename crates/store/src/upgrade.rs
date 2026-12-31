//! The backup taken before a file is upgraded, and the rules for how long backups are kept.
//! They are written to `backups/` next to the registry.

use std::path::{Path, PathBuf};

use auden_core::business::Business;
use chrono::{Datelike, Local, NaiveDateTime};
use rusqlite::{Connection, params};

use crate::{StoreError, backup, create_data_dirs};

const STAMP: &str = "%Y-%m-%d_%H%M%S";
const STAMP_LEN: usize = "2026-12-31_091500".len();
/// The owner named by the backups of the registry, where a book backup has a business number.
const REGISTRY: &str = "registry";
/// How many of the newest automatic backups are kept unless the user chose otherwise.
pub(crate) const KEEP: u32 = 10;
/// Not the extension of a business backup, so that the registry's copies are not listed as ones.
const REGISTRY_EXTENSION: &str = "registry-backup";

/// The folder of the backups of the registry at `registry` and of its books.
pub(crate) fn backups_dir(registry: &Path) -> PathBuf {
    registry.parent().unwrap_or(registry).join("backups")
}

/// Why a backup was taken, which decides how long it is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    Manual,
    Automatic,
    /// Before an upgrade or a restore.
    Safety,
}

/// Backs up the book at `book`, which is at `version`, into `dir`.
pub(crate) fn back_up_book(
    book: &Path,
    dir: &Path,
    business: &Business,
    version: u32,
) -> Result<PathBuf, StoreError> {
    let owner = business.number.as_str();
    back_up(dir, owner, backup::EXTENSION, version, |partial| {
        backup::snapshot(&backup::open_source(book)?, partial)?;
        backup::add_business_line(partial, business)
    })
}

/// Backs up the registry at `registry`, which is at `version`.
pub(crate) fn back_up_registry(registry: &Path, version: u32) -> Result<PathBuf, StoreError> {
    let dir = backups_dir(registry);
    back_up(&dir, REGISTRY, REGISTRY_EXTENSION, version, |partial| {
        backup::snapshot(&backup::open_source(registry)?, partial)
    })
}

/// Writes and checks a new backup, and only then removes the expired ones of the same owner.
fn back_up(
    dir: &Path,
    owner: &str,
    extension: &str,
    version: u32,
    build: impl FnOnce(&Path) -> Result<(), StoreError>,
) -> Result<PathBuf, StoreError> {
    let written = || {
        create_data_dirs(dir)?;
        let now = Local::now().naive_local();
        let stem = format!("{}_{owner}_upgrade-v{version}", now.format(STAMP));
        // A second attempt within the same second gets a name of its own.
        let mut target = dir.join(format!("{stem}.{extension}"));
        let mut attempt = 1;
        while target.exists() {
            attempt += 1;
            target = dir.join(format!("{stem}-{attempt}.{extension}"));
        }
        backup::write_new(&target, |partial| {
            build(partial)?;
            backup::check_integrity(&backup::open_source(partial)?, partial)
        })?;
        remove_expired(dir, owner, extension, now, KEEP);
        Ok(target)
    };
    written().map_err(|cause| StoreError::UpgradeBackup {
        version,
        dir: dir.to_owned(),
        cause: Box::new(cause),
    })
}

/// Adds a line to the run log in the registry. The log only reports, so failing to write it does
/// not stop the work it reports on.
pub(crate) fn log(
    registry: &Connection,
    number: Option<&str>,
    reason: &str,
    run: Result<&Path, &StoreError>,
) {
    let file = run.ok().map(|path| path.display().to_string());
    let error = run.err().map(ToString::to_string);
    let _ = registry.execute(
        "INSERT INTO backup_log (at, number, reason, file, error) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![Local::now().to_rfc3339(), number, reason, file, error],
    );
}

/// When and why the backup in `path` was taken, if it is named as one of `owner`'s.
pub(crate) fn parse(path: &Path, owner: &str, extension: &str) -> Option<(NaiveDateTime, Reason)> {
    if path.extension()? != extension {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let (stamp, rest) = stem.split_at_checked(STAMP_LEN)?;
    let taken = NaiveDateTime::parse_from_str(stamp, STAMP).ok()?;
    let reason = match rest.strip_prefix('_')?.strip_prefix(owner)? {
        "" => Reason::Manual,
        // A second one within the same second.
        other if other.starts_with('-') => Reason::Manual,
        other if other.starts_with("_auto") => Reason::Automatic,
        other if other.starts_with("_upgrade") || other.starts_with("_restore") => Reason::Safety,
        _ => return None,
    };
    Some((taken, reason))
}

/// A file that cannot be listed or removed now is left for the next time.
pub(crate) fn remove_expired(
    dir: &Path,
    owner: &str,
    extension: &str,
    now: NaiveDateTime,
    keep: u32,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let (paths, taken): (Vec<_>, Vec<_>) = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let parsed = parse(&path, owner, extension)?;
            Some((path, parsed))
        })
        .unzip();
    for index in expired(&taken, now, keep) {
        let _ = std::fs::remove_file(&paths[index]);
    }
}

/// The backups of one owner that are no longer kept, by index.
///
/// | reason | kept |
/// |---|---|
/// | automatic | the last `keep`, the last of each of 30 days, the last of each of 12 months |
/// | before an upgrade or a restore | 90 days, and always the last 3 |
/// | manual | always |
fn expired(backups: &[(NaiveDateTime, Reason)], now: NaiveDateTime, keep: u32) -> Vec<usize> {
    let mut newest_first: Vec<usize> = (0..backups.len()).collect();
    newest_first.sort_by_key(|&index| std::cmp::Reverse(backups[index].0));
    let month = |at: NaiveDateTime| at.year() * 12 + at.month0() as i32;

    let (mut automatic, mut safety) = (0, 0);
    let (mut last_day, mut last_month) = (None, None);
    let mut gone = Vec::new();
    for index in newest_first {
        let (taken, reason) = backups[index];
        let age = (now.date() - taken.date()).num_days();
        let kept = match reason {
            Reason::Manual => true,
            Reason::Safety => {
                safety += 1;
                safety <= 3 || age <= 90
            }
            Reason::Automatic => {
                automatic += 1;
                let of_day = last_day.replace(taken.date()) != Some(taken.date());
                let of_month = last_month.replace(month(taken)) != Some(month(taken));
                automatic <= keep
                    || of_day && age < 30
                    || of_month && month(now) - month(taken) < 12
            }
        };
        if !kept {
            gone.push(index);
        }
    }
    gone
}

#[cfg(test)]
mod tests {
    use chrono::{Days, NaiveDate};

    use super::*;

    fn at(day: u64, hour: u32) -> NaiveDateTime {
        let start = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        (start + Days::new(day)).and_hms_opt(hour, 0, 0).unwrap()
    }

    #[test]
    fn retention_over_400_days() {
        let mut kept: Vec<(NaiveDateTime, Reason)> = Vec::new();
        for day in 0..400 {
            kept.extend([
                (at(day, 9), Reason::Automatic),
                (at(day, 17), Reason::Automatic),
            ]);
            if day % 20 == 0 {
                kept.push((at(day, 12), Reason::Safety));
            }
            if day % 50 == 0 {
                kept.push((at(day, 13), Reason::Manual));
            }
            let mut gone = expired(&kept, at(day, 18), KEEP);
            gone.sort_unstable_by(|a, b| b.cmp(a));
            for index in gone {
                kept.remove(index);
            }
        }
        let of = |reason| {
            let mut times: Vec<_> = kept
                .iter()
                .filter(|backup| backup.1 == reason)
                .map(|backup| backup.0)
                .collect();
            times.sort();
            times
        };

        // Both of the last 5 days, then the evening one of each of the 25 days before them,
        // then the month ends from March to December 2025. January 2026 ends inside the last 10.
        let month_ends = [89, 119, 150, 180, 211, 242, 272, 303, 333, 364];
        let mut automatic: Vec<_> = month_ends.map(|day| at(day, 17)).to_vec();
        automatic.extend((370..395).map(|day| at(day, 17)));
        automatic.extend((395..400).flat_map(|day| [at(day, 9), at(day, 17)]));
        assert_eq!(of(Reason::Automatic), automatic);

        assert_eq!(of(Reason::Safety), [320, 340, 360, 380].map(|d| at(d, 12)));
        let manual: Vec<_> = (0..8).map(|index| at(index * 50, 13)).collect();
        assert_eq!(of(Reason::Manual), manual);
    }

    #[test]
    fn the_last_three_safety_backups_outlive_90_days() {
        let backups: Vec<_> = (0..5).map(|day| (at(day, 9), Reason::Safety)).collect();
        assert_eq!(expired(&backups, at(400, 9), KEEP), [1, 0]);
    }

    #[test]
    fn only_the_owners_own_names_are_read() {
        let reason = |name: &str| {
            parse(Path::new(name), "514000009", "auden-backup").map(|(_, reason)| reason)
        };
        let stamp = "2026-12-31_091500_514000009";
        assert_eq!(
            reason(&format!("{stamp}.auden-backup")),
            Some(Reason::Manual)
        );
        assert_eq!(
            reason(&format!("{stamp}_upgrade-v50-2.auden-backup")),
            Some(Reason::Safety)
        );
        assert_eq!(reason(&format!("{stamp}_mine.auden-backup")), None);
        assert_eq!(
            reason("2026-12-31_091500_513456780_auto.auden-backup"),
            None
        );
        assert_eq!(reason("notes.auden-backup"), None);
    }
}
