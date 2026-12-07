-- Phase L4: Live SaaS subscription checkout, idempotent billing webhook log,
-- and self-serve paid message wallet top-ups.
-- Follows docs/TENANCY.md.

-- Platform-level idempotency ledger for verified SaaS billing webhooks.
-- Lives in `platform` schema (never reachable by ncrm_app directly).
CREATE TABLE platform.billing_webhook_events (
    event_id    text PRIMARY KEY CHECK (length(btrim(event_id)) BETWEEN 1 AND 200),
    event_type  text NOT NULL CHECK (length(btrim(event_type)) BETWEEN 1 AND 120),
    received_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE platform.billing_webhook_events ENABLE ROW LEVEL SECURITY;

-- Store Razorpay hosted subscription URL & enforce uniqueness per gateway ID.
ALTER TABLE subscriptions
    ADD COLUMN gateway_checkout_url text;

CREATE UNIQUE INDEX subscriptions_gateway_sub_unique
    ON subscriptions (gateway_subscription_id)
    WHERE gateway_subscription_id IS NOT NULL;

CREATE UNIQUE INDEX billing_invoices_gateway_pay_unique
    ON billing_invoices (org_id, gateway_payment_id)
    WHERE gateway_payment_id IS NOT NULL;

-- Allow wallet credit pack purchases to appear in billing_invoices alongside SaaS tiers.
ALTER TABLE billing_invoices
    DROP CONSTRAINT billing_invoices_plan_code_check,
    ADD CONSTRAINT billing_invoices_plan_code_check
        CHECK (plan_code IN ('trial', 'starter', 'growth', 'pro', 'wallet_topup'));

-- Self-serve WhatsApp message credit top-up orders (credited via webhook only).
CREATE TABLE wallet_topups (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    staff_id         uuid NOT NULL,
    credits          integer NOT NULL CHECK (credits BETWEEN 1 AND 50000),
    amount_paise     bigint NOT NULL CHECK (amount_paise > 0),
    gst_paise        bigint NOT NULL DEFAULT 0 CHECK (gst_paise >= 0),
    total_paise      bigint NOT NULL CHECK (total_paise = amount_paise + gst_paise),
    provider_link_id text UNIQUE,
    short_url        text,
    status           text NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'paid', 'cancelled')),
    paid_at          timestamptz,
    created_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, staff_id) REFERENCES staff (org_id, id)
);

CREATE INDEX wallet_topups_org_idx ON wallet_topups (org_id, created_at DESC);

ALTER TABLE wallet_topups ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON wallet_topups
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE (status, paid_at) ON wallet_topups TO ncrm_app;
