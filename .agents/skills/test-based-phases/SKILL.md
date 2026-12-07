---
name: test-based-phases
description: >-
  Enforces test-first (TDD) development, adversarial re-questioning of every
  requirement and diff, and full-suite phase-exit testing in ncrm. Use whenever
  planning, designing, building, modifying, fixing, or reviewing any feature,
  migration, API endpoint, dashboard screen, deployment config, or milestone phase.
---

# Test-Based Work, Re-Questioning, and Full Phase Gates

Never accept a requirement, design, or your own implementation at face value.
In `ncrm`, every change goes through four gates: **re-question before coding**,
**write failing tests first**, **re-question the finished diff**, and **pass
the full phase-exit suite** before anything is marked done.

Read [the repo rules](../../../CLAUDE.md), [the tenancy rules](../../../docs/TENANCY.md),
[the architecture doc](../../../docs/ARCHITECTURE.md), and [web's Next.js rules](../../../web/AGENTS.md)
before touching code.

## Gate 0: Re-Question Before Designing or Coding

Before writing code or tests, challenge the task itself using
[the interrogation checklist](./references/interrogation-checklist.md). Answer
these four questions explicitly:

1. **Should this be built this way right now?** Does `ncrm-core` already have
   part of it? Does a simpler invariant or existing primitive already cover it?
   What real studio workflow breaks without it?
2. **How can someone break or abuse this?** Check cross-tenant isolation,
   role/privilege escalation (especially instructor vs front desk vs owner),
   concurrent saves/double clicks, backdating/voiding/cancellations, timezone
   drift (`UTC` vs `studio_today()`), and PII/secret leaks.
3. **What are all the refusal paths?** Every feature must specify how it
   refuses wrong studio, wrong role, bad input, invalid state transitions, and
   non-existent/foreign IDs.
4. **What is real vs a stand-in?** If external providers (Meta WhatsApp,
   Anthropic, Razorpay) or infra (`deploy/` Docker/nginx) cannot be hit live,
   name the exact boundary that remains unproven by local mocks.

If the prompt leaves a safety, tenancy, money, or workflow ambiguity open,
surface it and ask rather than guessing silently.

## Gate 1: Test-First Work (Red -> Green)

Write the failing tests **before** writing the production implementation,
targeting every layer the change touches:

1. **Database & Core (`crates/ncrm-core`)**
   - Write `#[sqlx::test(migrator = "MIGRATOR")]` integration tests against a
     real PostgreSQL instance (never mock Postgres).
   - Cover: happy path, cross-studio isolation via `TenantTx`, composite
     `(org_id, id)` FK rejection, `Actor::require` capability refusal, DB
     trigger/column-grant refusals as `ncrm_app`, and two-transaction
     concurrency races wherever locks or uniqueness invariants protect state.
   - Any new table must keep `every_table_is_protected_by_row_level_security`
     passing (see `docs/TENANCY.md`).
2. **HTTP API (`crates/ncrm-api/tests/`)**
   - Use `common::TestApp` (and `TestApp::with_state` for mock external HTTP
     servers when testing outbound clients/webhooks).
   - Assert exact status codes and JSON error codes (`not_signed_in` 401,
     `not_allowed` 403, `bad_origin` 403, `not_found` 404 indistinguishable
     between missing and cross-studio IDs, `invalid_input` 400, `conflict` 409,
     `too_large` 413, `too_many_requests` 429) plus security headers (`no-store`).
3. **Web / BFF (`web/`)**
   - Add Vitest unit tests in `web/src/lib/` whenever touching `bff.ts`
     allowlist prefixes/limits, `csp.ts`, `safe-redirect.ts`, `format.ts`, or
     client/server helpers.
   - Whenever adding or modifying dashboard routes, flows, or layout, add or
     update checks in `scripts/ui-audit/audit.py` and `scripts/ui-audit/flows.py`.

Workflow per unit of work:
1. Write the test(s) covering happy path + all refusal/edge cases.
2. Run the targeted test and verify it **fails for the expected reason** (Red).
3. Implement the minimal, clean code matching repo patterns.
4. Re-run the test until it passes (Green), then refactor cleanly.

## Gate 2: Re-Question What You Just Built

After tests pass, review `git diff` adversarially before calling the work done.
Walk through [the interrogation checklist](./references/interrogation-checklist.md)
and try to break your own change:

- **Silent failures & swallowed errors:** Could a fallback hide a real bug? Are
  `rows_affected()` and transaction commits checked?
- **Locks & time:** Are simultaneous saves serialized (`FOR UPDATE` /
  `TenantTx::lock_studio`)? Should timestamps use `clock_timestamp()` instead
  of transaction-scoped `now()`? Are all dates studio-local (`studio_today()`)?
- **Privacy & logs:** Could any phone number, message body, OTP code, bearer
  token, webhook secret, or payment reference appear in `tracing`, `eprintln!`,
  `Debug`, errors, or `audit_log`?
- **BFF & Next.js traps:** Is any new top-level API path added to
  `web/src/lib/bff.ts`? Does any `replaceState` pass `null` (never
  `history.state`)? Is there a `loading.tsx` skeleton? Are CSS rules inside
  `@layer`? Is coral always paired with text for colour-blind readers?
- **Test honesty:** Did the tests only confirm the happy path, or did they
  actually exercise every refusal case and failure mode?

Fix any gap found, add a regression test for it, and repeat Gate 2.

## Gate 3: Full Tests After Each Phase

After the **final** edit of every milestone/phase (and before ticking
`docs/PLAN.md` or declaring the phase complete):

1. Run the full verification script (never a filtered test subset):
   ```sh
   ./.agents/skills/test-based-phases/scripts/verify-phase.sh
   ```
   Pass `--audit` whenever `Cargo.toml`, `Cargo.lock`, `package.json`, or
   `pnpm-lock.yaml` changed:
   ```sh
   ./.agents/skills/test-based-phases/scripts/verify-phase.sh --audit
   ```
2. **If UI routes, components, CSS, or BFF changed**, run the built app and
   execute the browser checks:
   ```sh
   ./scripts/dev.sh --fast <owner-phone> "<Name>" 2>&1 | tee /tmp/ncrm-dev.log
   # In another terminal:
   python3 scripts/ui-audit/audit.py <owner-phone> shots
   python3 scripts/ui-audit/flows.py
   ```
   Inspect the failure summary and screenshots (`/tmp/ncrm-audit`) across
   390px, 820px, 1400px, Daylight/Emerald themes, and roles.
3. **If `deploy/`, Dockerfiles, nginx, binaries, or env vars changed**, test
   building and booting the `deploy/docker-compose.yml` stack (or state
   explicitly that Docker verification was not run).
4. **Update docs in the same commit** per `CLAUDE.md`:
   - `docs/ARCHITECTURE.md` for new components, endpoints, tables, env vars, or
     cross-studio queries.
   - `docs/NOTES.md` for any trade-off, non-obvious decision, or bug cause.
   - `docs/TENANCY.md` if tenancy/table/column rules changed.
   - `docs/PLAN.md` **only after** every applicable gate above has passed.

### Reporting Honesty

- Report a check as passing **only** if you ran it in full **after your final
  edit** and observed every test pass without skipped or relaxed assertions.
- If a sandbox or missing local service blocks a gate (e.g., no Postgres, no
  Docker, no network for `cargo audit` or crate downloads), report that gate as
  **not run / blocked** with the exact command for the user to run locally.
