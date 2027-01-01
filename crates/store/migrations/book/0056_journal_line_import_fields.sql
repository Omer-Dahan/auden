-- What an imported ledger movement carries beside the amount. NULL on lines typed or generated here.
ALTER TABLE journal_line ADD COLUMN value_date TEXT;
ALTER TABLE journal_line ADD COLUMN second_reference TEXT;
ALTER TABLE journal_line ADD COLUMN sort_code INTEGER;
