-- Phase 3: multi-child bot state, rich media metadata, approved WhatsApp
-- templates, teacher leave notifications, and per-studio encrypted AI keys.
--
-- Follows the checklist in docs/TENANCY.md.

ALTER TABLE organizations
    ADD COLUMN ai_provider text NOT NULL DEFAULT 'platform'
        CHECK (ai_provider IN ('platform', 'anthropic', 'openai', 'openai_compatible')),
    ADD COLUMN ai_model text CHECK (ai_model IS NULL OR length(btrim(ai_model)) BETWEEN 1 AND 80),
    ADD COLUMN ai_base_url text CHECK (ai_base_url IS NULL OR length(btrim(ai_base_url)) BETWEEN 1 AND 200),
    ADD COLUMN ai_api_key_enc bytea;

REVOKE UPDATE ON organizations FROM ncrm_app;
GRANT UPDATE (
    name, timezone, fees_from, fee_due_day, bot_mode,
    ai_provider, ai_model, ai_base_url, ai_api_key_enc
) ON organizations TO ncrm_app;

ALTER TABLE conversations
    ADD COLUMN bot_state jsonb;

ALTER TABLE messages
    ADD COLUMN media_id text CHECK (media_id IS NULL OR length(media_id) BETWEEN 1 AND 200),
    ADD COLUMN media_mime text CHECK (media_mime IS NULL OR length(media_mime) BETWEEN 1 AND 120),
    ADD COLUMN media_filename text CHECK (media_filename IS NULL OR length(media_filename) BETWEEN 1 AND 160),
    ADD COLUMN template_language text CHECK (template_language IS NULL OR length(template_language) BETWEEN 2 AND 16);

-- ---------------------------------------------------------------------------
-- wa_templates: studio-approved WhatsApp templates for opening 24h-closed threads.
-- ---------------------------------------------------------------------------
CREATE TABLE wa_templates (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name        text NOT NULL CHECK (name ~ '^[a-z0-9_]{1,128}$'),
    language    text NOT NULL DEFAULT 'en' CHECK (length(btrim(language)) BETWEEN 2 AND 16),
    category    text NOT NULL CHECK (category IN ('utility', 'marketing', 'authentication')),
    body        text NOT NULL CHECK (length(btrim(body)) BETWEEN 1 AND 1024),
    param_count smallint NOT NULL DEFAULT 0 CHECK (param_count BETWEEN 0 AND 10),
    approved    boolean NOT NULL DEFAULT true,
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    UNIQUE (org_id, name, language)
);

ALTER TABLE wa_templates ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON wa_templates
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE, DELETE ON wa_templates TO ncrm_app;

-- ---------------------------------------------------------------------------
-- staff_leaves: teacher leave notices reported via WhatsApp or dashboard.
-- ---------------------------------------------------------------------------
CREATE TYPE leave_status AS ENUM ('reported', 'covered', 'resolved');

CREATE TABLE staff_leaves (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    staff_id   uuid NOT NULL,
    session_id uuid,
    leave_date date NOT NULL,
    reason     text CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 200),
    status     leave_status NOT NULL DEFAULT 'reported',
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, staff_id) REFERENCES staff (org_id, id),
    FOREIGN KEY (org_id, session_id) REFERENCES sessions (org_id, id) ON DELETE SET NULL
);

CREATE INDEX staff_leaves_date_idx
    ON staff_leaves (org_id, leave_date)
    WHERE status = 'reported';

ALTER TABLE staff_leaves ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON staff_leaves
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON staff_leaves TO ncrm_app;

-- Allow parent self-reported excused absences without inventing a staff_id.
ALTER TABLE attendance
    ALTER COLUMN marked_by DROP NOT NULL,
    ADD COLUMN self_reported boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT attendance_actor_check CHECK (marked_by IS NOT NULL OR self_reported);
