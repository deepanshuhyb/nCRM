-- Phase D: saved quick-reply handover library & local/outbound media blob cache.
-- Follows the checklist in docs/TENANCY.md.

CREATE TABLE quick_replies (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    title       text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 80),
    category    text NOT NULL DEFAULT 'general'
                CHECK (category IN ('fees', 'trial', 'schedule', 'general')),
    body        text NOT NULL CHECK (length(btrim(body)) BETWEEN 1 AND 1000),
    sort_order  integer NOT NULL DEFAULT 0,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id)
);

CREATE INDEX quick_replies_org_order_idx
    ON quick_replies (org_id, sort_order, lower(title));

ALTER TABLE quick_replies ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON quick_replies
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE, DELETE ON quick_replies TO ncrm_app;

-- Stores outbound uploaded media bytes (<= 2 MiB) until sent to Meta Graph API
-- and as a fallback in local TestMode so GET /inbox/media/{id} works offline.
CREATE TABLE outbound_media_blobs (
    message_id  uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    bytes       bytea NOT NULL CHECK (octet_length(bytes) BETWEEN 1 AND 2097152),
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, message_id),
    FOREIGN KEY (org_id, message_id) REFERENCES messages (org_id, id) ON DELETE CASCADE
);

ALTER TABLE outbound_media_blobs ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON outbound_media_blobs
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE, DELETE ON outbound_media_blobs TO ncrm_app;
