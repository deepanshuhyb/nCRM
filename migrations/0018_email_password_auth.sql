-- Email & password authentication, email verification, and password reset.
--
-- Credentials live in the `platform` schema (keyed by the person's canonical
-- E.164 phone, matching `platform.sessions` and multi-studio membership).
-- Studio-scoped role `ncrm_app` has NO privileges on `platform`, so one
-- studio can never read or alter another studio user's email or password hash.

CREATE TABLE platform.accounts (
    phone                    text PRIMARY KEY CHECK (phone ~ '^\+[1-9][0-9]{7,14}$'),
    email                    text CHECK (email IS NULL OR (length(email) BETWEEN 3 AND 254 AND email !~ '[\r\n\s]')),
    email_verified_at        timestamptz,
    password_hash            text,
    failed_password_attempts integer NOT NULL DEFAULT 0 CHECK (failed_password_attempts >= 0),
    locked_until             timestamptz,
    created_at               timestamptz NOT NULL DEFAULT now(),
    updated_at               timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX accounts_email_lower_uq
    ON platform.accounts (lower(email))
    WHERE email IS NOT NULL;

ALTER TABLE platform.accounts ENABLE ROW LEVEL SECURITY;
-- No policies on purpose: ncrm_app sees nothing.

CREATE TABLE platform.email_tokens (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    phone       text NOT NULL REFERENCES platform.accounts (phone) ON DELETE CASCADE,
    email       text NOT NULL,
    purpose     text NOT NULL CHECK (purpose IN ('verify_email', 'password_reset', 'login_code')),
    -- HMAC-SHA256 of the URL token (token_hash) and 6-digit fallback code (code_hash),
    -- keyed with AUTH_SECRET. Raw tokens are never stored.
    token_hash  bytea NOT NULL UNIQUE,
    code_hash   bytea NOT NULL,
    attempts    integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    consumed_at timestamptz
);

CREATE INDEX email_tokens_email_purpose_created_idx
    ON platform.email_tokens (lower(email), purpose, created_at DESC);

CREATE INDEX email_tokens_phone_purpose_created_idx
    ON platform.email_tokens (phone, purpose, created_at DESC);

ALTER TABLE platform.email_tokens ENABLE ROW LEVEL SECURITY;
-- No policies on purpose: ncrm_app sees nothing.

-- Optional work email stored on studio staff rows for directory & team invites.
-- Studio-scoped RLS on `staff` protects visibility per studio.
ALTER TABLE staff ADD COLUMN email text
    CHECK (email IS NULL OR (length(email) BETWEEN 3 AND 254 AND email !~ '[\r\n\s]'));
