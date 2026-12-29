-- Who really acted and through which program. NULL on rows written before this migration.
ALTER TABLE security_audit ADD COLUMN os_user TEXT;
ALTER TABLE security_audit ADD COLUMN channel TEXT;
ALTER TABLE audit_log ADD COLUMN os_user TEXT;
ALTER TABLE audit_log ADD COLUMN channel TEXT;
ALTER TABLE edit_audit ADD COLUMN os_user TEXT;
ALTER TABLE edit_audit ADD COLUMN channel TEXT;
ALTER TABLE cash_audit ADD COLUMN os_user TEXT;
ALTER TABLE cash_audit ADD COLUMN channel TEXT;
ALTER TABLE cheque_audit ADD COLUMN os_user TEXT;
ALTER TABLE cheque_audit ADD COLUMN channel TEXT;
ALTER TABLE bank_match_audit ADD COLUMN os_user TEXT;
ALTER TABLE bank_match_audit ADD COLUMN channel TEXT;
ALTER TABLE year_audit ADD COLUMN os_user TEXT;
ALTER TABLE year_audit ADD COLUMN channel TEXT;
