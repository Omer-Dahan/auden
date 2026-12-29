-- The unit cost of the item when the document was issued, in agorot. NULL when there is none:
-- a draft, a free text line, an item without a cost or a document issued before this column.
ALTER TABLE document_line ADD COLUMN cost INTEGER CHECK (cost > 0);
