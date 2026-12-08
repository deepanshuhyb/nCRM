-- Phase C: allow ncrm_app (subject to tenant_isolation RLS and core capability checks)
-- to delete teacher leave entries from /attendance/teachers.

GRANT DELETE ON staff_leaves TO ncrm_app;
