-- Phase A (Nrityoddha CRM): 7-stage lead pipeline, extended lead & student
-- fields (opportunity name, email, expected revenue, priority, residential
-- society, source tag, trial session link), inbound Email-to-Lead capture,
-- and nullable lead phones for email-only inquiries.
--
-- Follows docs/TENANCY.md: org_id on every studio table, RLS enabled,
-- composite (org_id, id) FKs, narrow grants.

-- ---------------------------------------------------------------------------
-- 1. Expand studio_leads statuses, sources, and CRM fields
-- ---------------------------------------------------------------------------
ALTER TABLE studio_leads
    DROP CONSTRAINT studio_leads_phone_check,
    DROP CONSTRAINT studio_leads_source_check,
    DROP CONSTRAINT studio_leads_status_check;

UPDATE studio_leads SET status = 'qualified' WHERE status = 'contacted';
UPDATE studio_leads SET status = 'trial_booked' WHERE status = 'trial_scheduled';

ALTER TABLE studio_leads
    ALTER COLUMN phone DROP NOT NULL,
    ADD COLUMN opportunity_name text
        CHECK (opportunity_name IS NULL OR length(btrim(opportunity_name)) BETWEEN 1 AND 120),
    ADD COLUMN email text
        CHECK (email IS NULL OR length(btrim(email)) BETWEEN 3 AND 160),
    ADD COLUMN expected_revenue_paise bigint
        CHECK (expected_revenue_paise IS NULL OR expected_revenue_paise >= 0),
    ADD COLUMN priority smallint NOT NULL DEFAULT 2
        CHECK (priority BETWEEN 1 AND 5),
    ADD COLUMN society text
        CHECK (society IS NULL OR length(btrim(society)) BETWEEN 1 AND 120),
    ADD COLUMN source_tag text
        CHECK (source_tag IS NULL OR length(btrim(source_tag)) BETWEEN 1 AND 80),
    ADD COLUMN trial_session_id uuid,
    ADD COLUMN converted_at timestamptz,
    ADD CONSTRAINT studio_leads_phone_check
        CHECK (phone IS NULL OR phone ~ '^\+[1-9][0-9]{7,14}$'),
    ADD CONSTRAINT studio_leads_contact_check
        CHECK (phone IS NOT NULL OR email IS NOT NULL OR external_lead_id IS NOT NULL),
    ADD CONSTRAINT studio_leads_source_check
        CHECK (source IN ('form', 'instagram', 'meta_lead_ad', 'whatsapp', 'walk_in', 'call', 'email')),
    ADD CONSTRAINT studio_leads_status_check
        CHECK (status IN ('new', 'qualified', 'trial_booked', 'trial_attended', 'follow_up', 'converted', 'lost')),
    ADD CONSTRAINT studio_leads_trial_session_fkey
        FOREIGN KEY (org_id, trial_session_id) REFERENCES sessions (org_id, id) ON DELETE SET NULL;

CREATE INDEX studio_leads_email_idx
    ON studio_leads (org_id, lower(email))
    WHERE email IS NOT NULL;

-- ---------------------------------------------------------------------------
-- 2. Extend students & contacts with optional email and residential society
-- ---------------------------------------------------------------------------
ALTER TABLE students
    ADD COLUMN email text CHECK (email IS NULL OR length(btrim(email)) BETWEEN 3 AND 160),
    ADD COLUMN society text CHECK (society IS NULL OR length(btrim(society)) BETWEEN 1 AND 120);

ALTER TABLE contacts
    ADD COLUMN email text CHECK (email IS NULL OR length(btrim(email)) BETWEEN 3 AND 160);

-- ---------------------------------------------------------------------------
-- 3. Inbound Email-to-Lead studio routing & delivery deduplication
-- ---------------------------------------------------------------------------
-- Note: inbound_email_address is intentionally NOT in ncrm_app UPDATE grants
-- (matches wa_phone_number_id / ig_account_id) so one studio cannot hijack
-- another studio's email routing address.
ALTER TABLE organizations
    ADD COLUMN inbound_email_address text
        CHECK (inbound_email_address IS NULL OR length(btrim(inbound_email_address)) BETWEEN 3 AND 160);

CREATE UNIQUE INDEX organizations_inbound_email_unique
    ON organizations (lower(inbound_email_address))
    WHERE inbound_email_address IS NOT NULL;

CREATE TABLE inbound_email_events (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    message_id text NOT NULL CHECK (length(btrim(message_id)) BETWEEN 1 AND 255),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    UNIQUE (org_id, message_id)
);

ALTER TABLE inbound_email_events ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON inbound_email_events
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT ON inbound_email_events TO ncrm_app;
