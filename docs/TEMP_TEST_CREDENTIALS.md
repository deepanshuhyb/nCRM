# Temporary Test Credentials (MUST REMOVE BEFORE PRODUCTION)

> [!CAUTION]
> **TEMPORARY TESTING CREDENTIALS — WE MUST REMOVE THIS BEFORE PRODUCTION!**
> Never deploy with `ENABLE_TEMP_TEST_ACCOUNT=true` in production. Remove the temporary test account code, environment flags, seed hook, and database records (checklist below) before production cutover.

## Temporary Test Account

When enabled, you can sign in on `/sign-in` using the normal **Email or phone + Password** form (or verified email OTP):

| Field | Value |
|---|---|
| **Email ID** | `temp@ncrm.test` |
| **Phone ID** | `+916000000099` (or `6000000099`) |
| **Password** | `TempTest#2026!` |
| **Role** | `owner` |
| **Studio (env-gated bootstrap)** | `temp-test-studio` (*Temp Test Studio*, Pro test plan, 2 branches, 4 classes, 12 students, 14 days attendance, fees/payments, 4 leads, 2 events, 3 inbox chats) |
| **Studio (local `ncrm-dev-seed`)** | `rhythm-house` (*Rhythm House*, seeded demo data) |

## How It Is Enabled (Off by Default)

### 1. Local Development (`./scripts/dev.sh` / `ncrm-dev-seed`)

Running `ncrm-dev-seed` (or `./scripts/dev.sh <phone> "<Name>"`) requires `COOKIE_SECURE=0` and automatically ensures `temp@ncrm.test` / `+916000000099` is an active owner in **Rhythm House** with password `TempTest#2026!` unless a conflicting real account already exists.

### 2. Staging / Preview Environments (`ENABLE_TEMP_TEST_ACCOUNT`)

By default, `ENABLE_TEMP_TEST_ACCOUNT` is **`false`** (disabled). To auto-provision the temporary test studio and credentials at `ncrm-api` startup in a temporary staging/QA environment, set:

```sh
ENABLE_TEMP_TEST_ACCOUNT=true
```

Optional overrides (in `.env` or `deploy/.env`):

- `TEMP_TEST_EMAIL` (default `temp@ncrm.test`)
- `TEMP_TEST_PHONE` (default `+916000000099`)
- `TEMP_TEST_PASSWORD` (default `TempTest#2026!`)
- `TEMP_TEST_STUDIO_SLUG` (default `temp-test-studio`)
- `TEMP_TEST_STUDIO_NAME` (default `Temp Test Studio`)
- `TEMP_TEST_OWNER_NAME` (default `Temp Test Owner`)

Safety rules enforced by `auth::ensure_temp_test_account`:
- Disabled unless `ENABLE_TEMP_TEST_ACCOUNT=true` (or `1` / `yes` / `on`).
- Refuses to hijack any pre-existing `platform.accounts` phone/email, any studio owned by a different owner, or a deactivated staff record.
- Never prints the email, phone, or password to server `tracing` logs.

## Mandatory Pre-Production Removal Checklist

Complete **every step below** before going live in production:

1. **Disable immediately in all server `.env` / `deploy/.env` files:**
   - Remove `ENABLE_TEMP_TEST_ACCOUNT` and all `TEMP_TEST_*` variables (or verify `ENABLE_TEMP_TEST_ACCOUNT=false`).
2. **Purge temporary records from any staging/reused Postgres database:**
   ```sql
   DELETE FROM platform.sessions WHERE phone = '+916000000099';
   DELETE FROM platform.email_tokens WHERE phone = '+916000000099';
   DELETE FROM platform.login_codes WHERE phone = '+916000000099';
   DELETE FROM platform.accounts WHERE phone = '+916000000099' OR lower(email) = 'temp@ncrm.test';
   DELETE FROM organizations WHERE slug = 'temp-test-studio';
   -- If rhythm-house exists in a non-local DB, drop it or deactivate +916000000099 there too.
   ```
3. **Remove the temporary bootstrap code before production release:**
   - Remove `TempTestAccountConfig`, `TempTestSeedOutcome`, `DEFAULT_TEMP_TEST_*`, `upsert_temp_account_credentials`, and `ensure_temp_test_account` from `crates/ncrm-core/src/auth.rs`.
   - Remove `crates/ncrm-core/src/demo_seed.rs` (and `pub mod demo_seed;` from `crates/ncrm-core/src/lib.rs`).
   - Remove the `TempTestAccountConfig` startup hook from `crates/ncrm-api/src/main.rs`.
   - Remove `ensure_dev_temp_owner` and `demo_seed::ensure_dev_extras` from `crates/ncrm-api/src/bin/ncrm-dev-seed.rs` (if not wanted in local dev).
   - Remove `ENABLE_TEMP_TEST_ACCOUNT` / `TEMP_TEST_*` from `.env.example`, `deploy/.env.example`, `deploy/docker-compose.yml`, `deploy/test_agent37_deploy.py`, `docs/ARCHITECTURE.md`, and `docs/DEPLOY.md`.
   - Remove `crates/ncrm-core/tests/temp_test_account.rs`, `crates/ncrm-api/tests/temp_test_account_api.rs`, and this file (`docs/TEMP_TEST_CREDENTIALS.md`).
4. **Re-run `./.agents/skills/test-based-phases/scripts/verify-phase.sh`** after removal and verify `ENABLE_TEMP_TEST_ACCOUNT` returns zero matches in the repo.
