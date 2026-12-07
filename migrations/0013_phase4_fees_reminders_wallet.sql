-- Phase 4: part waivers & discounts, mid-year month backfill support, Razorpay
-- payment links & webhook matching, fee reminder schedules + fallback logs, and
-- per-studio message wallet metering.
--
-- Follows the checklist in docs/TENANCY.md and ledger invariants in 0007_fees.sql.

-- ---------------------------------------------------------------------------
-- charge_adjustments: append-only discounts and part waivers on a charge.
-- ---------------------------------------------------------------------------
CREATE TYPE adjustment_kind AS ENUM ('discount', 'waiver');

CREATE TABLE charge_adjustments (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    student_id   uuid NOT NULL,
    charge_id    uuid NOT NULL,
    kind         adjustment_kind NOT NULL,
    amount_paise bigint NOT NULL CHECK (amount_paise BETWEEN 1 AND 100000000),
    reason       text NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 200),
    created_by   uuid NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, student_id, charge_id) REFERENCES charges (org_id, student_id, id),
    FOREIGN KEY (org_id, created_by) REFERENCES staff (org_id, id)
);

CREATE INDEX charge_adjustments_charge_idx ON charge_adjustments (org_id, charge_id);
CREATE INDEX charge_adjustments_student_idx ON charge_adjustments (org_id, student_id);

ALTER TABLE charge_adjustments ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON charge_adjustments
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT ON charge_adjustments TO ncrm_app;

-- Keep paid + waived within charge amount, under the per-student fee lock.
CREATE FUNCTION charge_adjustments_stay_in_bounds() RETURNS trigger
    LANGUAGE plpgsql
AS $$
DECLARE
    charge_amount bigint;
    charge_voided timestamptz;
    charge_paid   bigint;
    charge_waived bigint;
BEGIN
    PERFORM pg_advisory_xact_lock(
        hashtextextended('ncrm:fees:' || NEW.student_id::text || ':' || NEW.org_id::text, 0));

    SELECT amount_paise, voided_at INTO charge_amount, charge_voided
      FROM charges WHERE org_id = NEW.org_id AND id = NEW.charge_id;
    IF charge_amount IS NULL THEN
        RETURN NEW;
    END IF;
    IF charge_voided IS NOT NULL THEN
        RAISE EXCEPTION 'adjustment on a voided charge'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'charge_adjustments_voided';
    END IF;

    SELECT coalesce(sum(amount_paise), 0) INTO charge_paid
      FROM payment_allocations WHERE org_id = NEW.org_id AND charge_id = NEW.charge_id;
    SELECT coalesce(sum(amount_paise), 0) INTO charge_waived
      FROM charge_adjustments WHERE org_id = NEW.org_id AND charge_id = NEW.charge_id;

    IF charge_paid + charge_waived + NEW.amount_paise > charge_amount THEN
        RAISE EXCEPTION 'adjustment of % exceeds remaining open amount (% paid, % waived of %)',
                NEW.amount_paise, charge_paid, charge_waived, charge_amount
            USING ERRCODE = 'check_violation', CONSTRAINT = 'charge_adjustments_bounds';
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER charge_adjustments_stay_in_bounds
    BEFORE INSERT ON charge_adjustments
    FOR EACH ROW EXECUTE FUNCTION charge_adjustments_stay_in_bounds();

-- Update payment allocation bounds trigger so allocations also respect waived amounts.
CREATE OR REPLACE FUNCTION payment_allocations_stay_in_bounds() RETURNS trigger
    LANGUAGE plpgsql
AS $$
DECLARE
    pay_amount    bigint;
    pay_voided    timestamptz;
    charge_amount bigint;
    charge_voided timestamptz;
    pay_used      bigint;
    charge_paid   bigint;
    charge_waived bigint;
BEGIN
    PERFORM pg_advisory_xact_lock(
        hashtextextended('ncrm:fees:' || NEW.student_id::text || ':' || NEW.org_id::text, 0));

    SELECT amount_paise, voided_at INTO pay_amount, pay_voided
      FROM payments WHERE org_id = NEW.org_id AND id = NEW.payment_id;
    SELECT amount_paise, voided_at INTO charge_amount, charge_voided
      FROM charges WHERE org_id = NEW.org_id AND id = NEW.charge_id;
    IF pay_amount IS NULL OR charge_amount IS NULL THEN
        RETURN NEW;
    END IF;

    IF pay_voided IS NOT NULL OR charge_voided IS NOT NULL THEN
        RAISE EXCEPTION 'allocation to a voided payment or charge'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'payment_allocations_voided';
    END IF;

    SELECT coalesce(sum(amount_paise), 0) INTO pay_used
      FROM payment_allocations WHERE org_id = NEW.org_id AND payment_id = NEW.payment_id;
    SELECT coalesce(sum(amount_paise), 0) INTO charge_paid
      FROM payment_allocations WHERE org_id = NEW.org_id AND charge_id = NEW.charge_id;
    SELECT coalesce(sum(amount_paise), 0) INTO charge_waived
      FROM charge_adjustments WHERE org_id = NEW.org_id AND charge_id = NEW.charge_id;

    IF pay_used + NEW.amount_paise > pay_amount
       OR charge_paid + charge_waived + NEW.amount_paise > charge_amount THEN
        RAISE EXCEPTION 'allocation of % exceeds payment (% of %) or charge (% paid + % waived of %)',
                NEW.amount_paise, pay_used, pay_amount, charge_paid, charge_waived, charge_amount
            USING ERRCODE = 'check_violation', CONSTRAINT = 'payment_allocations_bounds';
    END IF;
    RETURN NEW;
END
$$;

-- ---------------------------------------------------------------------------
-- Studio Razorpay keys (encrypted at rest) and reminder schedule settings.
-- ---------------------------------------------------------------------------
ALTER TABLE organizations
    ADD COLUMN rzp_key_id text CHECK (rzp_key_id IS NULL OR length(btrim(rzp_key_id)) BETWEEN 4 AND 80),
    ADD COLUMN rzp_key_secret_enc bytea,
    ADD COLUMN rzp_webhook_secret_enc bytea,
    ADD COLUMN reminders_enabled boolean NOT NULL DEFAULT false,
    ADD COLUMN reminder_upcoming_days smallint NOT NULL DEFAULT 3 CHECK (reminder_upcoming_days BETWEEN 0 AND 30),
    ADD COLUMN reminder_overdue_days smallint NOT NULL DEFAULT 3 CHECK (reminder_overdue_days BETWEEN 1 AND 30),
    ADD COLUMN reminder_escalate_days smallint NOT NULL DEFAULT 7 CHECK (reminder_escalate_days BETWEEN 1 AND 90);

REVOKE UPDATE ON organizations FROM ncrm_app;
GRANT UPDATE (
    name, timezone, fees_from, fee_due_day, bot_mode,
    ai_provider, ai_model, ai_base_url, ai_api_key_enc,
    rzp_key_id, rzp_key_secret_enc, rzp_webhook_secret_enc,
    reminders_enabled, reminder_upcoming_days, reminder_overdue_days, reminder_escalate_days
) ON organizations TO ncrm_app;

-- ---------------------------------------------------------------------------
-- payment_links: Razorpay payment links tracked per student & matched once.
-- ---------------------------------------------------------------------------
CREATE TABLE payment_links (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    student_id       uuid NOT NULL,
    amount_paise     bigint NOT NULL CHECK (amount_paise BETWEEN 100 AND 100000000),
    description      text NOT NULL CHECK (length(btrim(description)) BETWEEN 1 AND 200),
    provider         text NOT NULL DEFAULT 'razorpay',
    provider_link_id text NOT NULL,
    short_url        text NOT NULL,
    status           text NOT NULL DEFAULT 'created' CHECK (status IN ('created', 'paid', 'expired', 'cancelled')),
    payment_id       uuid,
    created_by       uuid NOT NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    paid_at          timestamptz,
    UNIQUE (org_id, id),
    UNIQUE (org_id, provider_link_id),
    UNIQUE (provider_link_id),
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id),
    FOREIGN KEY (org_id, payment_id) REFERENCES payments (org_id, id),
    FOREIGN KEY (org_id, created_by) REFERENCES staff (org_id, id)
);

CREATE INDEX payment_links_student_idx ON payment_links (org_id, student_id, created_at DESC);

ALTER TABLE payment_links ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON payment_links
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT ON payment_links TO ncrm_app;
GRANT UPDATE (status, payment_id, paid_at) ON payment_links TO ncrm_app;

-- ---------------------------------------------------------------------------
-- fee_reminder_logs: idempotent multi-stage reminders + desk fallbacks.
-- ---------------------------------------------------------------------------
CREATE TABLE fee_reminder_logs (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    student_id uuid NOT NULL,
    charge_id  uuid NOT NULL,
    stage      smallint NOT NULL CHECK (stage BETWEEN 1 AND 4),
    channel    text NOT NULL CHECK (channel IN ('whatsapp_text', 'whatsapp_template', 'desk_fallback')),
    message_id uuid,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    UNIQUE (org_id, charge_id, stage),
    FOREIGN KEY (org_id, student_id, charge_id) REFERENCES charges (org_id, student_id, id),
    FOREIGN KEY (org_id, message_id) REFERENCES messages (org_id, id)
);

CREATE INDEX fee_reminder_logs_fallback_idx
    ON fee_reminder_logs (org_id, created_at DESC)
    WHERE channel = 'desk_fallback';

ALTER TABLE fee_reminder_logs ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON fee_reminder_logs
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT ON fee_reminder_logs TO ncrm_app;

-- ---------------------------------------------------------------------------
-- message_wallets & wallet_entries: per-studio WhatsApp message metering.
-- ---------------------------------------------------------------------------
CREATE TABLE message_wallets (
    org_id          uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    credits_balance integer NOT NULL DEFAULT 250 CHECK (credits_balance >= 0),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE message_wallets ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON message_wallets
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE (credits_balance, updated_at) ON message_wallets TO ncrm_app;

CREATE TABLE wallet_entries (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    kind       text NOT NULL CHECK (kind IN ('starter', 'top_up', 'usage', 'refund')),
    credits    integer NOT NULL CHECK (credits <> 0),
    category   text CHECK (category IS NULL OR category IN ('utility', 'marketing', 'authentication', 'service')),
    message_id uuid,
    note       text CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 200),
    created_by uuid,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, message_id) REFERENCES messages (org_id, id),
    FOREIGN KEY (org_id, created_by) REFERENCES staff (org_id, id)
);

CREATE UNIQUE INDEX wallet_entries_message_idx
    ON wallet_entries (org_id, message_id)
    WHERE message_id IS NOT NULL;
CREATE INDEX wallet_entries_created_idx ON wallet_entries (org_id, created_at DESC);

ALTER TABLE wallet_entries ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON wallet_entries
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT ON wallet_entries TO ncrm_app;

-- Seed wallet rows for existing studios and auto-create on new studio inserts.
INSERT INTO message_wallets (org_id, credits_balance)
SELECT id, 250 FROM organizations
ON CONFLICT (org_id) DO NOTHING;

CREATE FUNCTION organizations_init_wallet() RETURNS trigger
    LANGUAGE plpgsql
    SECURITY DEFINER
AS $$
BEGIN
    INSERT INTO message_wallets (org_id, credits_balance)
    VALUES (NEW.id, 250)
    ON CONFLICT (org_id) DO NOTHING;
    RETURN NEW;
END
$$;

CREATE TRIGGER organizations_init_wallet
    AFTER INSERT ON organizations
    FOR EACH ROW EXECUTE FUNCTION organizations_init_wallet();
