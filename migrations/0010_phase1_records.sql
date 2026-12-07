-- Phase 1 records: contact merge safety.
--
-- Merging two contacts moves every student_contacts link from the duplicate
-- onto the surviving contact, then removes the now-unlinked duplicate.
-- Granting unrestricted DELETE on contacts would risk cascading away active
-- parent links if application code forgot to move them, so a trigger blocks
-- deletion by `ncrm_app` while any student_contacts row still points at it.

CREATE FUNCTION contacts_require_unlinked_before_delete() RETURNS trigger
    LANGUAGE plpgsql
AS $$
BEGIN
    IF current_user = 'ncrm_app' AND EXISTS (
        SELECT 1 FROM student_contacts sc
         WHERE sc.org_id = OLD.org_id AND sc.contact_id = OLD.id
    ) THEN
        RAISE EXCEPTION 'contact is still linked to a student'
            USING ERRCODE = 'check_violation',
                  CONSTRAINT = 'contacts_unlinked_before_delete';
    END IF;
    RETURN OLD;
END
$$;

CREATE TRIGGER contacts_delete_only_unlinked
    BEFORE DELETE ON contacts
    FOR EACH ROW EXECUTE FUNCTION contacts_require_unlinked_before_delete();

GRANT DELETE ON contacts TO ncrm_app;
