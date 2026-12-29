-- Fiscal year and the business header for printing. print_name stays NULL until the header is
-- copied from the registry, on the first open of the book.
ALTER TABLE book_settings ADD COLUMN fiscal_start_month INTEGER NOT NULL DEFAULT 1
    CHECK (fiscal_start_month BETWEEN 1 AND 12);
ALTER TABLE book_settings ADD COLUMN print_name TEXT;
ALTER TABLE book_settings ADD COLUMN print_number TEXT NOT NULL DEFAULT '';
ALTER TABLE book_settings ADD COLUMN print_address TEXT NOT NULL DEFAULT '';
ALTER TABLE book_settings ADD COLUMN print_phone TEXT NOT NULL DEFAULT '';
ALTER TABLE book_settings ADD COLUMN print_email TEXT NOT NULL DEFAULT '';
