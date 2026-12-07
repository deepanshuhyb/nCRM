-- Phase 5: daily studio analytics rollup table and morning WhatsApp summary
-- settings/idempotency guard.
--
-- Follows the checklist in docs/TENANCY.md.

ALTER TABLE organizations
    ADD COLUMN morning_summary_enabled boolean NOT NULL DEFAULT false,
    ADD COLUMN morning_summary_sent_on date;

REVOKE UPDATE ON organizations FROM ncrm_app;
GRANT UPDATE (
    name, timezone, fees_from, fee_due_day, bot_mode,
    ai_provider, ai_model, ai_base_url, ai_api_key_enc,
    rzp_key_id, rzp_key_secret_enc, rzp_webhook_secret_enc,
    reminders_enabled, reminder_upcoming_days, reminder_overdue_days, reminder_escalate_days,
    morning_summary_enabled, morning_summary_sent_on
) ON organizations TO ncrm_app;

-- ---------------------------------------------------------------------------
-- daily_studio_rollups: per-studio per-day cached counts and collection totals.
-- ---------------------------------------------------------------------------
CREATE TABLE daily_studio_rollups (
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    on_date         date NOT NULL,
    came            bigint NOT NULL DEFAULT 0,
    away            bigint NOT NULL DEFAULT 0,
    collected_paise bigint NOT NULL DEFAULT 0,
    payments_count  bigint NOT NULL DEFAULT 0,
    joined_count    bigint NOT NULL DEFAULT 0,
    left_count      bigint NOT NULL DEFAULT 0,
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, on_date)
);

ALTER TABLE daily_studio_rollups ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON daily_studio_rollups
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON daily_studio_rollups TO ncrm_app;
