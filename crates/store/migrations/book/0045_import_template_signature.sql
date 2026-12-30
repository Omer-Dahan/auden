-- The header signature by which a later file of the same shape finds its template.
ALTER TABLE import_template ADD COLUMN signature TEXT;
CREATE UNIQUE INDEX import_template_signature ON import_template (signature);
