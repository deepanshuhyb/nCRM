-- Phase 7: Self-serve signup & Meta embedded signup, subscription billing,
-- lead capture (forms / Instagram / Meta lead ads), accounting GST & Sheets
-- export, scoped public API keys, and signed outbound webhooks.
--
-- Follows the checklist in docs/TENANCY.md.

-- ---------------------------------------------------------------------------
-- organizations extensions: Meta Page/IG handles, embedded WABA token, GSTIN.
-- Note: Only gstin and gst_rate_bps are granted UPDATE to ncrm_app. Channel
-- identifiers remain protected against arbitrary dashboard modification.
-- ---------------------------------------------------------------------------
ALTER TABLE organizations
    ADD COLUMN meta_page_id text,
    ADD COLUMN ig_account_id text,
    ADD COLUMN wa_waba_id text,
    ADD COLUMN wa_access_token_encrypted bytea,
    ADD COLUMN gstin text CHECK (gstin IS NULL OR gstin ~ '^[0-9A-Z]{15}$'),
    ADD COLUMN gst_rate_bps integer NOT NULL DEFAULT 0 CHECK (gst_rate_bps BETWEEN 0 AND 5000);

CREATE UNIQUE INDEX organizations_meta_page_unique
    ON organizations (meta_page_id) WHERE meta_page_id IS NOT NULL;
CREATE UNIQUE INDEX organizations_ig_account_unique
    ON organizations (ig_account_id) WHERE ig_account_id IS NOT NULL;

GRANT UPDATE (gstin, gst_rate_bps) ON organizations TO ncrm_app;

-- ---------------------------------------------------------------------------
-- subscriptions & billing_invoices: test-mode SaaS studio billing.
-- ---------------------------------------------------------------------------
CREATE TABLE subscriptions (
    id                      uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id                  uuid NOT NULL UNIQUE REFERENCES organizations (id) ON DELETE CASCADE,
    plan_code               text NOT NULL DEFAULT 'trial'
                            CHECK (plan_code IN ('trial', 'starter', 'growth', 'pro')),
    status                  text NOT NULL DEFAULT 'trialing'
                            CHECK (status IN ('trialing', 'active', 'past_due', 'cancelled')),
    price_paise             bigint NOT NULL DEFAULT 0 CHECK (price_paise >= 0),
    current_period_start    timestamptz NOT NULL DEFAULT now(),
    current_period_end      timestamptz NOT NULL DEFAULT (now() + interval '14 days'),
    cancel_at_period_end    boolean NOT NULL DEFAULT false,
    gateway_subscription_id text,
    created_at              timestamptz NOT NULL DEFAULT now(),
    updated_at              timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id)
);

ALTER TABLE subscriptions ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON subscriptions
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON subscriptions TO ncrm_app;

INSERT INTO subscriptions (org_id)
SELECT id FROM organizations
ON CONFLICT (org_id) DO NOTHING;

CREATE FUNCTION organizations_init_subscription() RETURNS trigger
    LANGUAGE plpgsql
    SECURITY DEFINER
AS $$
BEGIN
    INSERT INTO subscriptions (org_id)
    VALUES (NEW.id)
    ON CONFLICT (org_id) DO NOTHING;
    RETURN NEW;
END
$$;

CREATE TRIGGER organizations_init_subscription
    AFTER INSERT ON organizations
    FOR EACH ROW EXECUTE FUNCTION organizations_init_subscription();

CREATE TABLE billing_invoices (
    id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id             uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    invoice_no         text NOT NULL CHECK (length(btrim(invoice_no)) BETWEEN 1 AND 40),
    plan_code          text NOT NULL CHECK (plan_code IN ('trial', 'starter', 'growth', 'pro')),
    amount_paise       bigint NOT NULL CHECK (amount_paise >= 0),
    gst_paise          bigint NOT NULL DEFAULT 0 CHECK (gst_paise >= 0),
    total_paise        bigint NOT NULL CHECK (total_paise = amount_paise + gst_paise),
    status             text NOT NULL DEFAULT 'paid' CHECK (status IN ('open', 'paid', 'void')),
    gateway_payment_id text,
    test_mode          boolean NOT NULL DEFAULT true,
    paid_at            timestamptz,
    created_at         timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    UNIQUE (org_id, invoice_no)
);

CREATE INDEX billing_invoices_created_idx ON billing_invoices (org_id, created_at DESC);

ALTER TABLE billing_invoices ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON billing_invoices
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE (status, gateway_payment_id, paid_at) ON billing_invoices TO ncrm_app;

-- ---------------------------------------------------------------------------
-- studio_leads: inquiries from website forms, Instagram DMs & Meta lead ads.
-- ---------------------------------------------------------------------------
CREATE TABLE studio_leads (
    id                   uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id               uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    branch_id            uuid,
    name                 text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 120),
    phone                text NOT NULL CHECK (phone ~ '^\+[1-9][0-9]{7,14}$'),
    source               text NOT NULL CHECK (source IN ('form', 'instagram', 'meta_lead_ad', 'whatsapp', 'walk_in')),
    interested_style     text CHECK (interested_style IS NULL OR length(btrim(interested_style)) BETWEEN 1 AND 80),
    notes                text CHECK (notes IS NULL OR length(btrim(notes)) BETWEEN 1 AND 500),
    external_lead_id     text CHECK (external_lead_id IS NULL OR length(btrim(external_lead_id)) BETWEEN 1 AND 120),
    status               text NOT NULL DEFAULT 'new'
                         CHECK (status IN ('new', 'contacted', 'trial_scheduled', 'converted', 'lost')),
    converted_student_id uuid,
    created_at           timestamptz NOT NULL DEFAULT now(),
    updated_at           timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, branch_id) REFERENCES branches (org_id, id),
    FOREIGN KEY (org_id, converted_student_id) REFERENCES students (org_id, id)
);

CREATE UNIQUE INDEX studio_leads_ext_idx
    ON studio_leads (org_id, source, external_lead_id)
    WHERE external_lead_id IS NOT NULL;
CREATE INDEX studio_leads_status_idx ON studio_leads (org_id, status, created_at DESC);

ALTER TABLE studio_leads ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON studio_leads
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON studio_leads TO ncrm_app;

-- ---------------------------------------------------------------------------
-- api_keys: hashed studio bearer keys for /v1/* public API access.
-- ---------------------------------------------------------------------------
CREATE TABLE api_keys (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name         text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 80),
    key_prefix   text NOT NULL CHECK (length(key_prefix) BETWEEN 8 AND 20),
    key_hash     text NOT NULL UNIQUE CHECK (key_hash ~ '^[0-9a-f]{64}$'),
    scopes       text[] NOT NULL,
    created_by   uuid NOT NULL,
    last_used_at timestamptz,
    revoked_at   timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, created_by) REFERENCES staff (org_id, id)
);

ALTER TABLE api_keys ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON api_keys
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE (revoked_at) ON api_keys TO ncrm_app;

-- ---------------------------------------------------------------------------
-- studio_webhooks & webhook_deliveries: HMAC-signed event notifications.
-- ---------------------------------------------------------------------------
CREATE TABLE studio_webhooks (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    url              text NOT NULL CHECK (length(btrim(url)) BETWEEN 8 AND 500),
    events           text[] NOT NULL,
    secret_encrypted bytea NOT NULL,
    active           boolean NOT NULL DEFAULT true,
    created_by       uuid NOT NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, created_by) REFERENCES staff (org_id, id)
);

ALTER TABLE studio_webhooks ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON studio_webhooks
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE (active, events), DELETE ON studio_webhooks TO ncrm_app;

CREATE TABLE webhook_deliveries (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    webhook_id       uuid NOT NULL,
    event_type       text NOT NULL CHECK (length(btrim(event_type)) BETWEEN 1 AND 80),
    payload          jsonb NOT NULL,
    status           text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'delivered', 'failed')),
    attempts         integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at  timestamptz NOT NULL DEFAULT now(),
    last_status_code integer,
    delivered_at     timestamptz,
    created_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, webhook_id) REFERENCES studio_webhooks (org_id, id) ON DELETE CASCADE
);

CREATE INDEX webhook_deliveries_due_idx ON webhook_deliveries (org_id, status, next_attempt_at);

ALTER TABLE webhook_deliveries ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON webhook_deliveries
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE (status, attempts, next_attempt_at, last_status_code, delivered_at) ON webhook_deliveries TO ncrm_app;
