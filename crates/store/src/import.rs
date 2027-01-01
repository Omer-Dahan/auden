//! The one writer of import batches. Preview and run share the same code path: preview applies
//! the batch and rolls it back, so what it reports is what a run would do.

use std::collections::{BTreeMap, HashSet};

use auden_core::import::{Content, Digest, ImportBatch, Issue, Mapping, Row, Section, Severity};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::document::Pricing;
use crate::{BankAccount, BookDb, StoreError, journal};

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("אין תוכנית ייבוא עדכנית. יש להריץ שוב תצוגה מקדימה: הקובץ, המיפוי או הספר השתנו")]
    StalePlan,
    #[error("הייבוא בוטל ודבר לא נשמר. {count} שגיאות, הראשונה בשורה {key}: {message}")]
    Blocked {
        count: usize,
        key: String,
        message: String,
    },
    #[error("לא נמצאה ריצת ייבוא מספר {0}")]
    RunNotFound(i64),
    #[error("ריצת ייבוא {0} כבר בוטלה")]
    AlreadyUndone(i64),
    #[error("אי אפשר לבטל את הייבוא: פעולות מאוחרות יותר תלויות בו ({0})")]
    Dependent(&'static str),
    #[error("אי אפשר לבטל את הייבוא: יש לבטל קודם את התאמות הבנק של {0}")]
    BankMatched(String),
}

/// What a run does with one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Create,
    /// Imported before with the same content.
    Skip,
    Difference,
    Duplicate,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedRow {
    pub section: Section,
    pub key: String,
    pub action: RowAction,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// What [`BookDb::run_import`] demands.
    pub token: String,
    pub rows: Vec<PlannedRow>,
    pub issues: Vec<Issue>,
}

impl Plan {
    pub fn count(&self, action: RowAction) -> usize {
        self.rows.iter().filter(|row| row.action == action).count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRun {
    pub id: i64,
    pub plan: Plan,
}

/// A run as it is listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRecord {
    pub id: i64,
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub system: String,
    pub fingerprint: String,
    pub undone_at: Option<String>,
    /// Rows the run added that are still in the book.
    pub added: u32,
}

const RUN_RECORDS: &str = "SELECT id, at, system, fingerprint, undone_at, \
     (SELECT COUNT(*) FROM import_key WHERE run_id = import_run.id) FROM import_run";

fn run_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunRecord> {
    Ok(RunRecord {
        id: row.get(0)?,
        at: row.get(1)?,
        system: row.get(2)?,
        fingerprint: row.get(3)?,
        undone_at: row.get(4)?,
        added: row.get(5)?,
    })
}

/// What a row did: the number other rows may refer to it by, or why it was left out.
enum Outcome {
    Created(Option<i64>),
    Duplicate(String),
}

/// The state of one application of a batch.
struct Apply<'a> {
    book: &'a BookDb,
    conn: &'a Connection,
    batch: &'a ImportBatch,
    mapping: &'a Mapping,
    plan: Plan,
    /// Card numbers of the customer keys seen so far.
    cards: BTreeMap<String, i64>,
    keys: Vec<(Section, String, String, Option<i64>)>,
}

impl BookDb {
    /// What is wrong with applying the batch to this book. Stores nothing.
    pub fn validate_import(
        &self,
        batch: &ImportBatch,
        mapping: &Mapping,
    ) -> Result<Vec<Issue>, StoreError> {
        Ok(self.preview_import(batch, mapping)?.issues)
    }

    /// What a run would do, with the token that allows it. Stores nothing.
    pub fn preview_import(
        &self,
        batch: &ImportBatch,
        mapping: &Mapping,
    ) -> Result<Plan, StoreError> {
        let tx = self.write()?;
        let token = token(&tx, batch, mapping)?;
        let (mut plan, _) = self.apply(&tx, batch, mapping)?;
        plan.token = token;
        // Dropping the transaction takes everything back.
        Ok(plan)
    }

    /// Stores the whole batch, or nothing when any row is blocking. `token` is the one
    /// [`Self::preview_import`] gave for this batch, mapping and book as it is now.
    pub fn run_import(
        &self,
        batch: &ImportBatch,
        mapping: &Mapping,
        token_given: &str,
    ) -> Result<ImportRun, StoreError> {
        let tx = self.write()?;
        if token(&tx, batch, mapping)? != token_given {
            return Err(ImportError::StalePlan.into());
        }
        let rows_before = row_ids(&tx)?;
        let counters_before = counters(&tx)?;
        let (mut plan, keys) = self.apply(&tx, batch, mapping)?;
        plan.token = token_given.to_owned();
        let mut blocked = plan
            .issues
            .iter()
            .filter(|issue| issue.severity == Severity::Blocking);
        if let Some(first) = blocked.next() {
            return Err(ImportError::Blocked {
                count: 1 + blocked.count(),
                key: format!("{} {}", first.section.code(), first.key),
                message: first.message.clone(),
            }
            .into());
        }
        let system = batch.source.system.trim();
        tx.execute(
            "INSERT INTO import_run (at, system, fingerprint) VALUES (?1, ?2, ?3)",
            params![
                chrono::Local::now().to_rfc3339(),
                system,
                batch.source.fingerprint
            ],
        )?;
        let id = tx.last_insert_rowid();
        for (table, ids) in row_ids(&tx)? {
            let before = rows_before.get(&table);
            for row in ids {
                if before.is_some_and(|before| before.contains(&row)) {
                    continue;
                }
                let digest = row_digest(&tx, &table, row)?;
                tx.execute(
                    "INSERT INTO import_row (run_id, table_name, row_id, digest) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![id, table, row, digest],
                )?;
            }
        }
        for (kind, after) in counters(&tx)? {
            let before = counters_before.get(&kind);
            if before != Some(&after) {
                tx.execute(
                    "INSERT INTO import_counter (run_id, kind, before, after) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![id, kind, before, after],
                )?;
            }
        }
        for (section, key, content, target) in keys {
            tx.execute(
                "INSERT INTO import_key (system, section, key, content, target, run_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![system, section.code(), key, content, target, id],
            )?;
        }
        for issue in &plan.issues {
            tx.execute(
                "INSERT INTO import_issue (run_id, section, key, severity, message) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    id,
                    issue.section.code(),
                    issue.key,
                    issue.severity.code(),
                    issue.message
                ],
            )?;
        }
        let subject = format!(
            "{id} {system}: added {}, skipped {}",
            plan.count(RowAction::Create),
            plan.count(RowAction::Skip),
        );
        self.audit(&tx, "import-run", &subject)?;
        tx.commit()?;
        Ok(ImportRun { id, plan })
    }

    /// Every run of this book, oldest first.
    pub fn import_runs(&self) -> Result<Vec<RunRecord>, StoreError> {
        let runs = self
            .connection()
            .prepare(&format!("{RUN_RECORDS} ORDER BY id"))?
            .query_map([], run_record)?
            .collect::<Result<_, _>>()?;
        Ok(runs)
    }

    /// A run and the report saved for it, if one was.
    pub fn import_report(&self, run: i64) -> Result<(RunRecord, Option<String>), StoreError> {
        let record = self
            .connection()
            .query_row(&format!("{RUN_RECORDS} WHERE id = ?1"), [run], run_record)
            .optional()?
            .ok_or(ImportError::RunNotFound(run))?;
        let report = self
            .connection()
            .query_row(
                "SELECT report FROM import_report WHERE run_id = ?1",
                [run],
                |row| row.get(0),
            )
            .optional()?;
        Ok((record, report))
    }

    pub fn save_import_report(&self, run: i64, report: &str) -> Result<(), StoreError> {
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO import_report (run_id, report) VALUES (?1, ?2)",
            params![run, report],
        )?;
        self.audit(&tx, "import-report", &run.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Takes back everything a run added. Refused once anything depends on it: a record that
    /// refers to an imported one, a change to it, or a later number in the same series.
    pub fn undo_import(&self, run: i64) -> Result<(), StoreError> {
        let tx = self.write()?;
        let undone: Option<String> = tx
            .query_row(
                "SELECT undone_at FROM import_run WHERE id = ?1",
                [run],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(ImportError::RunNotFound(run))?;
        if undone.is_some() {
            return Err(ImportError::AlreadyUndone(run).into());
        }
        let rows = tx
            .prepare("SELECT table_name, row_id, digest FROM import_row WHERE run_id = ?1")?
            .query_map([run], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<Vec<(String, i64, String)>, _>>()?;
        for (table, row, digest) in &rows {
            if row_digest(&tx, table, *row)? != *digest {
                return Err(ImportError::Dependent("רשומה שיובאה שונתה או נמחקה").into());
            }
        }
        let series = tx
            .prepare("SELECT kind, before, after FROM import_counter WHERE run_id = ?1")?
            .query_map([run], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<Vec<(String, Option<i64>, i64)>, _>>()?;
        let current = counters(&tx)?;
        if series
            .iter()
            .any(|(kind, _, after)| current.get(kind) != Some(after))
        {
            return Err(ImportError::Dependent("ניתנו מספרים נוספים באותה סדרה").into());
        }
        let matched = bank_matched_lines(&tx, run)?;
        if !matched.is_empty() {
            return Err(ImportError::BankMatched(matched.join(", ")).into());
        }
        tx.pragma_update(None, "defer_foreign_keys", true)?;
        let mut removed: BTreeMap<&str, usize> = BTreeMap::new();
        for (table, ..) in &rows {
            *removed.entry(table).or_default() += 1;
        }
        let sizes_before = row_ids(&tx)?;
        let guards = lift_delete_guards(&tx, &removed)?;
        for (table, row, _) in &rows {
            tx.execute(&format!("DELETE FROM \"{table}\" WHERE rowid = ?1"), [row])?;
        }
        for guard in guards {
            tx.execute_batch(&guard)?;
        }
        // A cascade that took more than the run added removed something written since.
        let sizes_after = row_ids(&tx)?;
        let cascaded = sizes_before.iter().any(|(table, ids)| {
            let expected = ids.len() - removed.get(table.as_str()).copied().unwrap_or(0);
            sizes_after.get(table).map_or(0, HashSet::len) != expected
        });
        let orphans = tx.prepare("PRAGMA foreign_key_check")?.exists([])?;
        if cascaded || orphans {
            return Err(ImportError::Dependent("יש רשומות שמפנות לנתונים שיובאו").into());
        }
        for (kind, before, _) in series {
            match before {
                Some(last) => tx.execute(
                    "UPDATE document_counter SET last = ?2 WHERE kind = ?1",
                    params![kind, last],
                )?,
                None => tx.execute("DELETE FROM document_counter WHERE kind = ?1", [kind])?,
            };
        }
        tx.execute("DELETE FROM import_key WHERE run_id = ?1", [run])?;
        tx.execute(
            "UPDATE import_run SET undone_at = ?2 WHERE id = ?1",
            params![run, chrono::Local::now().to_rfc3339()],
        )?;
        self.audit(&tx, "import-undo", &run.to_string())?;
        tx.commit()?;
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    fn apply(
        &self,
        conn: &Connection,
        batch: &ImportBatch,
        mapping: &Mapping,
    ) -> Result<(Plan, Vec<(Section, String, String, Option<i64>)>), StoreError> {
        let mut apply = Apply {
            book: self,
            conn,
            batch,
            mapping,
            plan: Plan {
                issues: batch.validate(),
                ..Plan::default()
            },
            cards: mapping.cards.clone(),
            keys: Vec::new(),
        };
        apply.all()?;
        Ok((apply.plan, apply.keys))
    }
}

impl Apply<'_> {
    fn all(&mut self) -> Result<(), StoreError> {
        let batch = self.batch;
        let (book, conn) = (self.book, self.conn);
        self.section(Section::SortCode, &batch.sort_codes, |_, row| {
            if exists(conn, "sort_code", "code = ?1", [row.code])? {
                return duplicate(format!("כבר קיים קוד מיון {}", row.code));
            }
            conn.execute(
                "INSERT INTO sort_code (code, name, vat_class, vat_rate) VALUES (?1, ?2, ?3, ?4)",
                params![row.code, row.name.trim(), row.class.code(), row.vat_rate],
            )?;
            Ok(Outcome::Created(None))
        })?;
        self.section(Section::Account, &batch.accounts, |_, row| {
            if exists(conn, "account", "code = ?1", [row.code])? {
                return duplicate(format!("כבר קיים חשבון עם הקוד {}", row.code));
            }
            book.add_account(row)?;
            Ok(Outcome::Created(None))
        })?;
        self.section(Section::Project, &batch.projects, |_, row| {
            if exists(conn, "project", "code = ?1", [row.code])? {
                return duplicate(format!("כבר קיים פרויקט עם הקוד {}", row.code));
            }
            book.add_project(row)?;
            Ok(Outcome::Created(None))
        })?;
        self.section(Section::Customer, &batch.customers, |apply, row| {
            let own = apply.own_cards()?;
            let same = book.list_customers()?.into_iter().find(|card| {
                if own.contains(&card.id) {
                    return false;
                }
                let stored = &card.customer;
                match (&stored.tax_id, &row.tax_id) {
                    (Some(a), Some(b)) => a == b && stored.kind == row.kind,
                    _ => stored.name == row.name.trim() && stored.kind == row.kind,
                }
            });
            if let Some(card) = same {
                return duplicate(format!("דומה לכרטיס {} ({})", card.id, card.customer.name));
            }
            Ok(Outcome::Created(Some(book.add_customer(row)?)))
        })?;
        self.section(
            Section::CustomerAccount,
            &batch.customer_accounts,
            |apply, row| {
                let card = apply.card(&row.customer)?;
                if book.customer_account(card)?.is_some() {
                    return duplicate(format!("לכרטיס {card} כבר הוגדר חשבון בכרטסת"));
                }
                book.set_customer_account(card, Some(row.account))?;
                Ok(Outcome::Created(None))
            },
        )?;
        self.section(Section::Item, &batch.items, |_, row| {
            if exists(conn, "item", "number = ?1", [row.number])? {
                return duplicate(format!("כבר קיים פריט מספר {}", row.number));
            }
            book.add_item(row)?;
            Ok(Outcome::Created(None))
        })?;
        self.section(Section::BankAccount, &batch.bank_accounts, |_, row| {
            let key = [row.bank, row.branch, row.number];
            let clause = "bank = ?1 AND branch = ?2 AND number = ?3";
            if exists(conn, "bank_account", clause, key)? {
                return duplicate("חשבון הבנק כבר מוגדר".to_owned());
            }
            let account = BankAccount {
                bank: row.bank,
                branch: row.branch,
                number: row.number,
            };
            book.add_bank_account(account, row.ledger)?;
            conn.execute(
                &format!("UPDATE bank_account SET nickname = ?4 WHERE {clause}"),
                params![row.bank, row.branch, row.number, row.nickname.trim()],
            )?;
            Ok(Outcome::Created(None))
        })?;
        self.section(Section::Opening, &batch.openings, |_, row| {
            let key = params![row.year, row.account];
            if exists(conn, "opening_balance", "year = ?1 AND account = ?2", key)? {
                return duplicate(format!("כבר יש יתרת פתיחה לחשבון {}", row.account));
            }
            book.insert_opening(conn, row.year, row.account, row.side, row.amount)?;
            Ok(Outcome::Created(None))
        })?;
        self.section(Section::Entry, &batch.entries, |_, row| {
            let key = params![row.reference.trim(), row.number];
            if exists(conn, "journal_entry", "reference = ?1 AND number = ?2", key)? {
                return duplicate(format!(
                    "כבר קיימת פקודה עם אסמכתא {} ומספר {}",
                    row.reference.trim(),
                    row.number
                ));
            }
            journal::import_entry(conn, row)?;
            Ok(Outcome::Created(None))
        })?;
        // In number order, so that the counters only move forward.
        let mut documents: Vec<_> = batch.documents.iter().collect();
        documents.sort_by_key(|row| row.value.number);
        self.section(Section::Document, documents, |apply, row| {
            let key = params![row.kind.code(), row.number];
            if exists(conn, "document", "kind = ?1 AND number = ?2", key)? {
                return duplicate(format!("כבר קיים {} מספר {}", row.kind.label(), row.number));
            }
            let content = row.to_content(apply.card(&row.customer)?);
            if let Some(history) = &row.history {
                let id = book.insert_historical(conn, &content, row.number, history, row.total)?;
                return Ok(Outcome::Created(Some(id)));
            }
            let id = book.insert_draft(conn, &content)?;
            let issued = book.issue_numbered(conn, id, Pricing::BookRate, Some(row.number))?;
            if issued.totals.total != row.total {
                return Err(StoreError::TotalMismatch {
                    file: auden_core::money::format_agorot(row.total),
                    book: auden_core::money::format_agorot(issued.totals.total),
                });
            }
            Ok(Outcome::Created(Some(id)))
        })?;
        let mut receipts: Vec<_> = batch.receipts.iter().collect();
        receipts.sort_by_key(|row| row.value.number);
        self.section(Section::Receipt, receipts, |apply, row| {
            if exists(conn, "receipt", "number = ?1", [row.number])? {
                return duplicate(format!("כבר קיימת קבלה מספר {}", row.number));
            }
            let content = row.to_content(apply.card(&row.customer)?);
            book.insert_receipt(conn, &content, &[], None, Some(row.number))?;
            Ok(Outcome::Created(None))
        })
    }

    /// Cards that came from other rows of this source, in this run or an earlier one.
    /// Empty unless the source tells its cards apart.
    fn own_cards(&self) -> Result<HashSet<i64>, StoreError> {
        if !self.batch.distinct_cards {
            return Ok(HashSet::new());
        }
        let mut own: HashSet<i64> = self
            .conn
            .prepare(
                "SELECT target FROM import_key \
                 WHERE system = ?1 AND section = ?2 AND target IS NOT NULL",
            )?
            .query_map(
                params![self.batch.source.system.trim(), Section::Customer.code()],
                |found| found.get(0),
            )?
            .collect::<Result<_, _>>()?;
        own.extend(self.cards.values());
        Ok(own)
    }

    fn section<'r, T: Content + 'r>(
        &mut self,
        section: Section,
        rows: impl IntoIterator<Item = &'r Row<T>>,
        add: impl Fn(&Self, &T) -> Result<Outcome, StoreError>,
    ) -> Result<(), StoreError> {
        for row in rows {
            let action = self.row(section, row, &add)?;
            self.plan.rows.push(PlannedRow {
                section,
                key: row.key.clone(),
                action,
            });
        }
        Ok(())
    }

    fn row<T: Content>(
        &mut self,
        section: Section,
        row: &Row<T>,
        add: &impl Fn(&Self, &T) -> Result<Outcome, StoreError>,
    ) -> Result<RowAction, StoreError> {
        let invalid = self.plan.issues.iter().any(|issue| {
            issue.section == section && issue.key == row.key && issue.severity == Severity::Blocking
        });
        if invalid {
            return Ok(RowAction::Blocked);
        }
        let content = row.value.content();
        let stored: Option<(String, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT content, target FROM import_key \
                 WHERE system = ?1 AND section = ?2 AND key = ?3",
                params![self.batch.source.system.trim(), section.code(), row.key],
                |found| Ok((found.get(0)?, found.get(1)?)),
            )
            .optional()?;
        if let Some((stored, target)) = stored {
            self.remember_card(section, &row.key, target);
            if stored == content {
                return Ok(RowAction::Skip);
            }
            let message = "השורה שונתה במקור מאז שיובאה. הרשומה בספר לא נדרסה".to_owned();
            self.issue(section, &row.key, Severity::Difference, message);
            return Ok(RowAction::Difference);
        }
        if section == Section::Customer
            && let Some(&id) = self.mapping.cards.get(&row.key)
        {
            self.book.find_customer(id)?;
            self.keys
                .push((section, row.key.clone(), content, Some(id)));
            return Ok(RowAction::Skip);
        }
        // A savepoint, so that a failed row leaves nothing for the rows after it to trip on.
        self.conn.execute_batch("SAVEPOINT import_row")?;
        let added = add(self, &row.value);
        if added.is_err() {
            self.conn.execute_batch("ROLLBACK TO import_row")?;
        }
        self.conn.execute_batch("RELEASE import_row")?;
        match added {
            Ok(Outcome::Created(target)) => {
                self.remember_card(section, &row.key, target);
                let subject = format!("{} {}", section.code(), row.key);
                self.book.audit(self.conn, "import", &subject)?;
                self.keys.push((section, row.key.clone(), content, target));
                Ok(RowAction::Create)
            }
            Ok(Outcome::Duplicate(message)) => {
                self.issue(section, &row.key, Severity::Duplicate, message);
                Ok(RowAction::Duplicate)
            }
            // A fault of the database is not a fault of the row.
            Err(err @ (StoreError::Sqlite(_) | StoreError::Io(_))) => Err(err),
            Err(err) => {
                self.issue(section, &row.key, Severity::Blocking, err.to_string());
                Ok(RowAction::Blocked)
            }
        }
    }

    fn remember_card(&mut self, section: Section, key: &str, target: Option<i64>) {
        if section == Section::Customer
            && let Some(id) = target
        {
            self.cards.insert(key.to_owned(), id);
        }
    }

    /// The card of a customer key: linked by the user, in this batch, or imported before.
    fn card(&self, key: &str) -> Result<i64, StoreError> {
        if let Some(&id) = self.cards.get(key) {
            return Ok(id);
        }
        self.conn
            .query_row(
                "SELECT target FROM import_key \
                 WHERE system = ?1 AND section = 'customer' AND key = ?2",
                params![self.batch.source.system.trim(), key],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::CustomerByName(key.to_owned()))
    }

    fn issue(&mut self, section: Section, key: &str, severity: Severity, message: String) {
        self.plan.issues.push(Issue {
            section,
            key: key.to_owned(),
            severity,
            message,
        });
    }
}

fn duplicate(message: String) -> Result<Outcome, StoreError> {
    Ok(Outcome::Duplicate(message))
}

fn exists(
    conn: &Connection,
    table: &str,
    clause: &str,
    values: impl rusqlite::Params,
) -> Result<bool, StoreError> {
    let sql = format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE {clause})");
    Ok(conn.query_row(&sql, values, |row| row.get(0))?)
}

/// Binds a plan to the source, the mapping, the batch and everything the book holds.
fn token(conn: &Connection, batch: &ImportBatch, mapping: &Mapping) -> Result<String, StoreError> {
    let mut digest = Digest::default();
    digest.add(&format!("{batch:?}"));
    digest.add(&format!("{mapping:?}"));
    for table in table_names(conn)? {
        digest.add(&table);
        let mut statement = conn.prepare(&format!("SELECT * FROM \"{table}\""))?;
        let columns = statement.column_count();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            for column in 0..columns {
                digest.add(&format!("{:?}", row.get::<_, Value>(column)?));
            }
        }
    }
    Ok(digest.hex())
}

fn table_names(conn: &Connection) -> Result<Vec<String>, StoreError> {
    let names = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite~_%' ESCAPE '~' ORDER BY name",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(names)
}

/// The rows of every table an undo may take from: all but the import bookkeeping, the number
/// series, which are restored by value, and the append-only security log.
fn row_ids(conn: &Connection) -> Result<BTreeMap<String, HashSet<i64>>, StoreError> {
    let mut tables = BTreeMap::new();
    for table in table_names(conn)? {
        if table.starts_with("import_")
            || ["document_counter", "security_audit"].contains(&table.as_str())
        {
            continue;
        }
        let ids = conn
            .prepare(&format!("SELECT rowid FROM \"{table}\""))?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        tables.insert(table, ids);
    }
    Ok(tables)
}

/// Empty when the row is gone.
fn row_digest(conn: &Connection, table: &str, row: i64) -> Result<String, StoreError> {
    let mut statement = conn.prepare(&format!("SELECT * FROM \"{table}\" WHERE rowid = ?1"))?;
    let columns = statement.column_count();
    let found = statement
        .query_row([row], |found| {
            let mut digest = Digest::default();
            for column in 0..columns {
                digest.add(&format!("{:?}", found.get::<_, Value>(column)?));
            }
            Ok(digest.hex())
        })
        .optional()?;
    Ok(found.unwrap_or_default())
}

fn counters(conn: &Connection) -> Result<BTreeMap<String, i64>, StoreError> {
    let counters = conn
        .prepare("SELECT kind, last FROM document_counter")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(counters)
}

/// The book lines this run added that are still matched to a bank statement, named for the user.
fn bank_matched_lines(conn: &Connection, run: i64) -> Result<Vec<String>, StoreError> {
    let lines = conn
        .prepare(
            "SELECT COALESCE(m.match_id, m.group_id), m.entry_id, m.line_no, m.cash_row \
             FROM bank_linked m \
             LEFT JOIN journal_line l ON l.entry_id = m.entry_id AND l.line_no = m.line_no \
             JOIN import_row r ON r.run_id = ?1 AND \
             ((r.table_name = 'journal_line' AND r.row_id = l.rowid) OR \
              (r.table_name = 'cash_row' AND r.row_id = m.cash_row)) \
             ORDER BY 1",
        )?
        .query_map([run], |row| {
            let id: i64 = row.get(0)?;
            Ok(match row.get::<_, Option<i64>>(3)? {
                Some(cash) => format!("שורת קופה {cash} (התאמה {id})"),
                None => format!(
                    "פקודה {} שורה {} (התאמה {id})",
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?
                ),
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(lines)
}

/// Drops the triggers that keep issued records from being deleted, and returns the statements
/// that bring them back in the same transaction. The closed year lock and the bank match guard stay,
/// since no foreign key would catch a match left without its line.
fn lift_delete_guards(
    conn: &Connection,
    tables: &BTreeMap<&str, usize>,
) -> Result<Vec<String>, StoreError> {
    if tables.is_empty() {
        return Ok(Vec::new());
    }
    let places = vec!["?"; tables.len()].join(", ");
    let guards = conn
        .prepare(&format!(
            "SELECT name, sql FROM sqlite_master WHERE type = 'trigger' \
             AND tbl_name IN ({places}) AND sql LIKE '%BEFORE DELETE%' \
             AND name NOT LIKE 'closed~_%' ESCAPE '~' AND name NOT IN ('bank_match_line_delete', 'bank_group_line_delete')"
        ))?
        .query_map(params_from_iter(tables.keys()), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<Vec<(String, String)>, _>>()?;
    for (name, _) in &guards {
        conn.execute_batch(&format!("DROP TRIGGER \"{name}\""))?;
    }
    Ok(guards.into_iter().map(|(_, sql)| sql).collect())
}
