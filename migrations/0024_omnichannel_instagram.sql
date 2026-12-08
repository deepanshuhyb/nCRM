-- Phase E: Omnichannel Instagram DMs (nullable conversation phone, channel identity,
-- lead linking, IG user matching on studio_leads, and optional IG token/username).
-- Follows the checklist in docs/TENANCY.md.

ALTER TABLE organizations
    ADD COLUMN ig_username text CHECK (ig_username IS NULL OR length(btrim(ig_username)) BETWEEN 1 AND 128),
    ADD COLUMN ig_access_token_enc bytea;

-- Note: ncrm_app does not receive UPDATE on meta_page_id, ig_account_id,
-- ig_username, or ig_access_token_enc (protected against tenant tampering).

ALTER TABLE studio_leads
    ADD COLUMN ig_user_id text CHECK (ig_user_id IS NULL OR length(btrim(ig_user_id)) BETWEEN 1 AND 128);

CREATE UNIQUE INDEX studio_leads_org_ig_user_uidx
    ON studio_leads (org_id, ig_user_id)
    WHERE ig_user_id IS NOT NULL;

ALTER TABLE conversations
    ALTER COLUMN phone DROP NOT NULL,
    ADD COLUMN channel text NOT NULL DEFAULT 'whatsapp'
        CHECK (channel IN ('whatsapp', 'instagram')),
    ADD COLUMN external_user_id text
        CHECK (external_user_id IS NULL OR length(btrim(external_user_id)) BETWEEN 1 AND 128),
    ADD COLUMN external_handle text
        CHECK (external_handle IS NULL OR length(btrim(external_handle)) BETWEEN 1 AND 128),
    ADD COLUMN lead_id uuid,
    ADD FOREIGN KEY (org_id, lead_id) REFERENCES studio_leads (org_id, id) ON DELETE SET NULL;

ALTER TABLE conversations DROP CONSTRAINT IF EXISTS conversations_org_id_phone_key;

ALTER TABLE conversations ADD CONSTRAINT conversations_channel_identity_check CHECK (
    (channel = 'whatsapp' AND phone IS NOT NULL)
    OR (channel = 'instagram' AND external_user_id IS NOT NULL)
);

CREATE UNIQUE INDEX conversations_org_wa_phone_uidx
    ON conversations (org_id, phone)
    WHERE channel = 'whatsapp' AND phone IS NOT NULL;

CREATE UNIQUE INDEX conversations_org_ig_user_uidx
    ON conversations (org_id, external_user_id)
    WHERE channel = 'instagram' AND external_user_id IS NOT NULL;

CREATE INDEX conversations_org_lead_idx
    ON conversations (org_id, lead_id)
    WHERE lead_id IS NOT NULL;
