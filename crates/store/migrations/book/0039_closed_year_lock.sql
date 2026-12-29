-- A closed fiscal year is locked: nothing dated inside it is written, changed or removed until
-- it is reopened. Enforced here so that no write path can go around it.
CREATE VIEW closed_period (year, first_day, next_day) AS
    SELECT c.year,
           printf('%04d-%02d-01', c.year, s.fiscal_start_month),
           printf('%04d-%02d-01', c.year + 1, s.fiscal_start_month)
    FROM closed_year c, book_settings s;

-- Who reopened which year, and why.
CREATE TABLE year_audit (
    id             INTEGER PRIMARY KEY,
    at             TEXT    NOT NULL,
    user           TEXT    NOT NULL CHECK (user <> ''),
    year           INTEGER NOT NULL,
    reason         TEXT    NOT NULL CHECK (reason <> ''),
    -- The profit account of the closing that was undone.
    profit_account INTEGER NOT NULL
);
CREATE TRIGGER year_audit_update BEFORE UPDATE ON year_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;
CREATE TRIGGER year_audit_delete BEFORE DELETE ON year_audit
BEGIN SELECT RAISE(ABORT, 'audit log is append only'); END;


CREATE TRIGGER closed_journal_entry_insert BEFORE INSERT ON journal_entry
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_journal_entry_update BEFORE UPDATE ON journal_entry
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_journal_entry_delete BEFORE DELETE ON journal_entry
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_cash_row_insert BEFORE INSERT ON cash_row
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_cash_row_update BEFORE UPDATE ON cash_row
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_cash_row_delete BEFORE DELETE ON cash_row
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_document_insert BEFORE INSERT ON document
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_document_update BEFORE UPDATE ON document
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_document_delete BEFORE DELETE ON document
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_receipt_insert BEFORE INSERT ON receipt
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_receipt_update BEFORE UPDATE ON receipt
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_receipt_delete BEFORE DELETE ON receipt
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_credit_note_insert BEFORE INSERT ON credit_note
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_credit_note_update BEFORE UPDATE ON credit_note
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_credit_note_delete BEFORE DELETE ON credit_note
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_deposit_insert BEFORE INSERT ON deposit
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_deposit_update BEFORE UPDATE ON deposit
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_deposit_delete BEFORE DELETE ON deposit
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_expense_invoice_insert BEFORE INSERT ON expense_invoice
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_expense_invoice_update BEFORE UPDATE ON expense_invoice
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_expense_invoice_delete BEFORE DELETE ON expense_invoice
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_supplier_payment_insert BEFORE INSERT ON supplier_payment
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_supplier_payment_update BEFORE UPDATE ON supplier_payment
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_supplier_payment_delete BEFORE DELETE ON supplier_payment
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_purchase_document_insert BEFORE INSERT ON purchase_document
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_purchase_document_update BEFORE UPDATE ON purchase_document
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_purchase_document_delete BEFORE DELETE ON purchase_document
WHEN EXISTS (SELECT 1 FROM closed_period WHERE OLD.date >= first_day AND OLD.date < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_journal_line_insert BEFORE INSERT ON journal_line
WHEN EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM journal_entry p WHERE p.id = NEW.entry_id) >= first_day AND (SELECT p.date FROM journal_entry p WHERE p.id = NEW.entry_id) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_journal_line_update BEFORE UPDATE ON journal_line
WHEN EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM journal_entry p WHERE p.id = OLD.entry_id) >= first_day AND (SELECT p.date FROM journal_entry p WHERE p.id = OLD.entry_id) < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM journal_entry p WHERE p.id = NEW.entry_id) >= first_day AND (SELECT p.date FROM journal_entry p WHERE p.id = NEW.entry_id) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_journal_line_delete BEFORE DELETE ON journal_line
WHEN EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM journal_entry p WHERE p.id = OLD.entry_id) >= first_day AND (SELECT p.date FROM journal_entry p WHERE p.id = OLD.entry_id) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_receipt_line_insert BEFORE INSERT ON receipt_line
WHEN EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM receipt p WHERE p.number = NEW.receipt_number) >= first_day AND (SELECT p.date FROM receipt p WHERE p.number = NEW.receipt_number) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_receipt_line_update BEFORE UPDATE ON receipt_line
WHEN EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM receipt p WHERE p.number = OLD.receipt_number) >= first_day AND (SELECT p.date FROM receipt p WHERE p.number = OLD.receipt_number) < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM receipt p WHERE p.number = NEW.receipt_number) >= first_day AND (SELECT p.date FROM receipt p WHERE p.number = NEW.receipt_number) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_receipt_line_delete BEFORE DELETE ON receipt_line
WHEN EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM receipt p WHERE p.number = OLD.receipt_number) >= first_day AND (SELECT p.date FROM receipt p WHERE p.number = OLD.receipt_number) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_document_cancellation_insert BEFORE INSERT ON document_cancellation
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE (SELECT date FROM document WHERE id = NEW.document_id) >= first_day AND (SELECT date FROM document WHERE id = NEW.document_id) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_receipt_cancellation_insert BEFORE INSERT ON receipt_cancellation
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE (SELECT date FROM receipt WHERE number = NEW.receipt_number) >= first_day AND (SELECT date FROM receipt WHERE number = NEW.receipt_number) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_deposit_cancellation_insert BEFORE INSERT ON deposit_cancellation
WHEN EXISTS (SELECT 1 FROM closed_period WHERE NEW.date >= first_day AND NEW.date < next_day)
  OR EXISTS (SELECT 1 FROM closed_period WHERE (SELECT date FROM deposit WHERE kind = NEW.kind AND number = NEW.number) >= first_day AND (SELECT date FROM deposit WHERE kind = NEW.kind AND number = NEW.number) < next_day)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


CREATE TRIGGER closed_opening_balance_insert BEFORE INSERT ON opening_balance
WHEN EXISTS (SELECT 1 FROM closed_year WHERE year = NEW.year)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_opening_balance_update BEFORE UPDATE ON opening_balance
WHEN EXISTS (SELECT 1 FROM closed_year WHERE year = OLD.year)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;

CREATE TRIGGER closed_opening_balance_delete BEFORE DELETE ON opening_balance
WHEN EXISTS (SELECT 1 FROM closed_year WHERE year = OLD.year)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;


-- Moving the start of the fiscal year would move the locked dates.
CREATE TRIGGER closed_fiscal_start_update BEFORE UPDATE OF fiscal_start_month ON book_settings
WHEN NEW.fiscal_start_month <> OLD.fiscal_start_month AND EXISTS (SELECT 1 FROM closed_year)
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;
