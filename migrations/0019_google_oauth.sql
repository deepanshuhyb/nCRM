-- Google OAuth / OIDC login, auto-linking to verified emails, and single-use signup tickets.
-- Platform-scoped tables remain inaccessible to the RLS-constrained `ncrm_app` role.

ALTER TABLE platform.accounts
    ADD COLUMN google_sub text;

CREATE UNIQUE INDEX accounts_google_sub_uidx
    ON platform.accounts (google_sub)
    WHERE google_sub IS NOT NULL;

CREATE TABLE platform.google_oauth_states (
    state_hash text PRIMARY KEY,
    pkce_verifier text NOT NULL,
    redirect_uri text NOT NULL,
    next_path text NOT NULL,
    expires_at timestamptz NOT NULL
);

ALTER TABLE platform.google_oauth_states ENABLE ROW LEVEL SECURITY;

CREATE TABLE platform.google_signup_tokens (
    token_hash text PRIMARY KEY,
    google_sub text NOT NULL,
    email text NOT NULL,
    display_name text NOT NULL,
    expires_at timestamptz NOT NULL,
    consumed_at timestamptz
);

ALTER TABLE platform.google_signup_tokens ENABLE ROW LEVEL SECURITY;
