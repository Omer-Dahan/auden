-- Explicit due date of a document. NULL means the customer's payment terms apply.
ALTER TABLE document ADD COLUMN due_date TEXT;
