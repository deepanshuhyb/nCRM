-- Phase F: Cloud Telephony (Click-to-Call, Bulk Outbound Calling Campaigns,
-- Inbound Call Pop-ups & WhatsApp Calling Hooks) + DND controls.
-- Follows the checklist in docs/TENANCY.md.

ALTER TABLE studio_leads
    ADD COLUMN do_not_call boolean NOT NULL DEFAULT false;

ALTER TABLE contacts
    ADD COLUMN do_not_call boolean NOT NULL DEFAULT false;

CREATE TABLE telephony_configs (
    org_id              uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    provider            text NOT NULL DEFAULT 'test_mode'
                        CHECK (provider IN ('test_mode', 'twilio', 'exotel', 'ozonetel')),
    account_sid         text CHECK (account_sid IS NULL OR length(btrim(account_sid)) BETWEEN 1 AND 128),
    api_base            text CHECK (api_base IS NULL OR length(btrim(api_base)) BETWEEN 1 AND 240),
    auth_token_enc      bytea,
    webhook_secret_enc  bytea,
    caller_id           text CHECK (caller_id IS NULL OR caller_id ~ '^\+[1-9][0-9]{7,14}$'),
    calling_hours_start smallint NOT NULL DEFAULT 9 CHECK (calling_hours_start BETWEEN 0 AND 23),
    calling_hours_end   smallint NOT NULL DEFAULT 21
                        CHECK (calling_hours_end BETWEEN 1 AND 24 AND calling_hours_end > calling_hours_start),
    updated_at          timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE telephony_configs ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON telephony_configs
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON telephony_configs TO ncrm_app;

CREATE TABLE call_campaigns (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name            text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 120),
    filter_json     jsonb NOT NULL DEFAULT '{}'::jsonb,
    status          text NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft', 'running', 'paused', 'completed', 'cancelled')),
    total_items     integer NOT NULL DEFAULT 0 CHECK (total_items >= 0),
    completed_items integer NOT NULL DEFAULT 0 CHECK (completed_items >= 0),
    answered_items  integer NOT NULL DEFAULT 0 CHECK (answered_items >= 0),
    failed_items    integer NOT NULL DEFAULT 0 CHECK (failed_items >= 0),
    calls_per_minute integer NOT NULL DEFAULT 20 CHECK (calls_per_minute BETWEEN 1 AND 120),
    agent_phone     text CHECK (agent_phone IS NULL OR agent_phone ~ '^\+[1-9][0-9]{7,14}$'),
    created_by      uuid,
    started_at      timestamptz,
    completed_at    timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, created_by) REFERENCES staff (org_id, id)
);

CREATE INDEX call_campaigns_org_status_idx
    ON call_campaigns (org_id, status, created_at DESC);

ALTER TABLE call_campaigns ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON call_campaigns
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON call_campaigns TO ncrm_app;

CREATE TABLE call_campaign_items (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    campaign_id  uuid NOT NULL,
    lead_id      uuid,
    student_id   uuid,
    target_name  text NOT NULL CHECK (length(btrim(target_name)) BETWEEN 1 AND 120),
    target_phone text NOT NULL CHECK (target_phone ~ '^\+[1-9][0-9]{7,14}$'),
    status       text NOT NULL DEFAULT 'pending'
                 CHECK (status IN ('pending', 'dialing', 'completed', 'failed', 'skipped')),
    attempts     smallint NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    error        text CHECK (error IS NULL OR length(error) <= 300),
    created_at   timestamptz NOT NULL DEFAULT now(),
    dialed_at    timestamptz,
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, campaign_id) REFERENCES call_campaigns (org_id, id) ON DELETE CASCADE,
    FOREIGN KEY (org_id, lead_id) REFERENCES studio_leads (org_id, id) ON DELETE SET NULL,
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id) ON DELETE SET NULL
);

CREATE INDEX call_campaign_items_pending_idx
    ON call_campaign_items (org_id, campaign_id, created_at)
    WHERE status = 'pending';

ALTER TABLE call_campaign_items ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON call_campaign_items
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON call_campaign_items TO ncrm_app;

CREATE TABLE call_logs (
    id                uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    direction         text NOT NULL CHECK (direction IN ('outbound', 'inbound')),
    channel           text NOT NULL DEFAULT 'pstn' CHECK (channel IN ('pstn', 'whatsapp_voice')),
    provider          text NOT NULL CHECK (length(btrim(provider)) BETWEEN 1 AND 32),
    provider_call_sid text CHECK (provider_call_sid IS NULL OR length(provider_call_sid) <= 160),
    from_phone        text CHECK (from_phone IS NULL OR from_phone ~ '^\+[1-9][0-9]{7,14}$'),
    to_phone          text CHECK (to_phone IS NULL OR to_phone ~ '^\+[1-9][0-9]{7,14}$'),
    agent_phone       text CHECK (agent_phone IS NULL OR agent_phone ~ '^\+[1-9][0-9]{7,14}$'),
    staff_id          uuid,
    lead_id           uuid,
    student_id        uuid,
    contact_id        uuid,
    campaign_item_id  uuid,
    caller_name       text CHECK (caller_name IS NULL OR length(btrim(caller_name)) <= 120),
    status            text NOT NULL DEFAULT 'initiated'
                      CHECK (status IN ('initiated', 'ringing', 'in_progress', 'answered', 'completed', 'missed', 'busy', 'failed', 'no_answer')),
    duration_secs     integer CHECK (duration_secs IS NULL OR duration_secs >= 0),
    disposition       text CHECK (disposition IS NULL OR length(btrim(disposition)) BETWEEN 1 AND 80),
    notes             text CHECK (notes IS NULL OR length(btrim(notes)) BETWEEN 1 AND 500),
    recording_ref     text CHECK (recording_ref IS NULL OR length(recording_ref) <= 240),
    started_at        timestamptz NOT NULL DEFAULT now(),
    ended_at          timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, staff_id) REFERENCES staff (org_id, id),
    FOREIGN KEY (org_id, lead_id) REFERENCES studio_leads (org_id, id) ON DELETE SET NULL,
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id) ON DELETE SET NULL,
    FOREIGN KEY (org_id, contact_id) REFERENCES contacts (org_id, id) ON DELETE SET NULL,
    FOREIGN KEY (org_id, campaign_item_id) REFERENCES call_campaign_items (org_id, id) ON DELETE SET NULL
);

CREATE UNIQUE INDEX call_logs_provider_sid_uidx
    ON call_logs (org_id, provider_call_sid)
    WHERE provider_call_sid IS NOT NULL;

CREATE INDEX call_logs_ringing_idx
    ON call_logs (org_id, started_at DESC)
    WHERE status IN ('ringing', 'in_progress');

CREATE INDEX call_logs_recent_idx
    ON call_logs (org_id, created_at DESC);

ALTER TABLE call_logs ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON call_logs
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON call_logs TO ncrm_app;
