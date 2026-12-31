-- A cheque is often postponed after the month of its receipt was closed. The due date is in no
-- journal entry, so it alone may change there. Written so that it can run again.
DROP TRIGGER IF EXISTS closed_receipt_line_update;
CREATE TRIGGER closed_receipt_line_update BEFORE UPDATE ON receipt_line
WHEN (NEW.receipt_number IS NOT OLD.receipt_number OR NEW.line_no IS NOT OLD.line_no
    OR NEW.method IS NOT OLD.method OR NEW.amount IS NOT OLD.amount
    OR NEW.bank IS NOT OLD.bank OR NEW.branch IS NOT OLD.branch
    OR NEW.cheque_number IS NOT OLD.cheque_number OR NEW.reference IS NOT OLD.reference)
  AND (EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM receipt p WHERE p.number = OLD.receipt_number) >= first_day AND (SELECT p.date FROM receipt p WHERE p.number = OLD.receipt_number) < next_day)
    OR EXISTS (SELECT 1 FROM closed_period WHERE (SELECT p.date FROM receipt p WHERE p.number = NEW.receipt_number) >= first_day AND (SELECT p.date FROM receipt p WHERE p.number = NEW.receipt_number) < next_day))
BEGIN SELECT RAISE(ABORT, 'אי אפשר לרשום, לתקן, לבטל או למחוק בתאריך שבשנת מס סגורה. יש לפתוח את השנה מחדש עם opening reopen'); END;
