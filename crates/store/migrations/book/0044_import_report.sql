-- The report of a run as it was shown when the run ended.
CREATE TABLE import_report (
    run_id INTEGER PRIMARY KEY REFERENCES import_run (id),
    report TEXT NOT NULL
);
