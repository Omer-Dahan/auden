use auden_store::{BusinessDb, StoreError};

#[test]
fn reopening_a_new_business_db_keeps_schema_version_and_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("business.db");

    drop(BusinessDb::open(&path).unwrap());
    assert!(path.exists());

    let db = BusinessDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 2);
    let mode: String = db
        .connection()
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn refuses_a_db_from_a_newer_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("business.db");
    BusinessDb::open(&path)
        .unwrap()
        .connection()
        .execute("INSERT INTO schema_version (version) VALUES (99)", [])
        .unwrap();

    let err = BusinessDb::open(&path).unwrap_err();
    assert!(matches!(err, StoreError::SchemaTooNew { found: 99, .. }));
}
