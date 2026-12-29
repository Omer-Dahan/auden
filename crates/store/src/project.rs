//! Repository for the projects of a book and their report.

use auden_core::project::{Project, ProjectError, ProjectReport, project_report};
use auden_core::report::Period;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{BookDb, StoreError};

const SELECT: &str = "SELECT code, name, active FROM project";

impl BookDb {
    pub fn add_project(&self, project: &Project) -> Result<(), StoreError> {
        project.validate()?;
        let added = self.connection().execute(
            "INSERT INTO project (code, name, active) VALUES (?1, ?2, ?3) \
             ON CONFLICT (code) DO NOTHING",
            params![project.code, project.name.trim(), project.active],
        )?;
        if added == 0 {
            return Err(StoreError::DuplicateProject(project.code));
        }
        Ok(())
    }

    /// All projects, by code.
    pub fn list_projects(&self) -> Result<Vec<Project>, StoreError> {
        let mut statement = self
            .connection()
            .prepare(&format!("{SELECT} ORDER BY code"))?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn find_project(&self, code: u32) -> Result<Project, StoreError> {
        self.connection()
            .query_row(&format!("{SELECT} WHERE code = ?1"), [code], from_row)
            .optional()?
            .ok_or(StoreError::ProjectNotFound(code))
    }

    /// For new work, which a closed project does not take.
    pub fn require_active_project(&self, code: u32) -> Result<(), StoreError> {
        if !self.find_project(code)?.active {
            return Err(ProjectError::Inactive(code).into());
        }
        Ok(())
    }

    pub fn project_report(&self, code: u32, period: Period) -> Result<ProjectReport, StoreError> {
        self.find_project(code)?;
        let entries = self.list_entries(period.from(), period.to())?;
        Ok(project_report(
            code,
            &self.list_accounts()?,
            &entries,
            period,
        )?)
    }
}

pub(crate) fn require(conn: &Connection, code: u32) -> Result<(), StoreError> {
    let known: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM project WHERE code = ?1)",
        [code],
        |row| row.get(0),
    )?;
    if !known {
        return Err(StoreError::ProjectNotFound(code));
    }
    Ok(())
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        code: row.get(0)?,
        name: row.get(1)?,
        active: row.get(2)?,
    })
}
