# Re-Questioning Checklist for `ncrm`

Use this checklist in **Gate 0** (before designing/coding) and **Gate 2**
(adversarial review of your finished `git diff`).

---

## 1. Challenge the Requirement & Scope
- Is this solving a real problem for a studio right now, or speculative scope?
- Does `ncrm-core` already implement part of it (e.g., `orgs::rename`,
  `WhatsApp::send_template`) that just isn't wired up, or vice versa?
- Are we leaking a phase 6/7 shortcut (dev-only helper, hardcoded single studio,
  manual SQL) into production code?
- If the task changes an API shape, does it follow whole-object `PUT` semantics
  instead of ambiguous `PATCH` (`null` vs omitted)?
- If the task touches external services (Meta WhatsApp, Anthropic, Razorpay),
  what happens when keys are absent, wrong, expired, rate-limited, or timed out?

## 2. Database, Multi-Tenancy & Concurrency
- **Tenant boundary:** Does every studio-scoped function take `&mut TenantTx`?
  Can anything touch a plain `&PgPool` outside the documented cross-studio list
  in `docs/ARCHITECTURE.md`?
- **New tables & migrations:**
  - `org_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE`?
  - `UNIQUE (org_id, id)` and composite foreign keys `(org_id, parent_id)`?
  - `ALTER TABLE ... ENABLE ROW LEVEL SECURITY` + `tenant_isolation` policy
    for `ncrm_app`?
  - Least-privilege `GRANT`s on `ncrm_app` (no `DELETE` on historical/money
    tables; column-level `GRANT UPDATE (...)` where rows have protected columns
    like `organizations.wa_phone_number_id` or `messages`)?
  - Does `every_table_is_protected_by_row_level_security` still pass?
- **Money & credits immutability:** Can any bug or role edit amounts, dates, or
  receipt numbers, or spend a credit twice? Are sums cast (`::bigint`) cleanly?
- **Concurrency:** What happens if two browser tabs, two front-desk phones, or
  API + worker hit this simultaneously? Is there an advisory lock
  (`TenantTx::lock_studio` / per-entity lock), `SELECT ... FOR UPDATE`, `SKIP
  LOCKED`, or unique index protecting the invariant? Did a test race two
  concurrent transactions?
- **Timestamps & ordering:** Does transaction `now()` break message or event
  ordering (`clock_timestamp()` needed)? Are calendar dates using
  `TenantTx::studio_today()` / `studio_now()` instead of server UTC?

## 3. Auth, Capabilities & Privilege Escalation
- Does **both** the Axum handler (`staff.require(...)`) **and** the core
  function (`actor.require(...)`) check the exact `Capability`?
- Can an instructor read another teacher's roster, set themselves as
  substitute, view fees/dues, or view the full student directory?
- Can front desk void payments/charges (`AdjustFees`), change prices/give free
  credits (`ManageClasses`), or view full-month financial totals
  (`ViewFinancials`)?
- Can a manager edit or demote an owner, or can an owner deactivate/demote the
  last active owner?
- Does a missing or cross-studio UUID return the exact same `Error::NotFound`
  (`404`)?
- For unauthenticated webhooks (Meta, Razorpay), is signature verification
  performed over **raw request bytes** (`Bytes`, not re-serialized JSON) in
  constant time, with idempotent replay protection?

## 4. Privacy, Secrets & Logging
- Could any parent/student phone number, message body, sign-in OTP, session
  token, API key, webhook secret, or payment reference reach:
  - `tracing::*`, `println!`, `eprintln!`
  - `fmt::Debug` on config/state structs
  - HTTP error responses (`ApiError`)
  - `audit_log.detail`
- For AI features: does the prompt receive **only** what the sender is already
  allowed to see (no tools, no cross-student or cross-studio data, fallback to
  deterministic menu if AI fails)?
- Are outbound HTTP clients built with timeouts and `Policy::none()` redirects
  so bearer tokens/keys cannot be forwarded?

## 5. Dashboard, BFF & UI Craft (`web/`)
- **Gateway & security:**
  - Does browser code call only `/api/...` (`api-client.ts`) and server pages
    call only `api-server.ts`?
  - Is any new top-level API path added to `ALLOWED_PREFIXES` in
    `web/src/lib/bff.ts` and covered in `web/src/lib/security.test.ts`?
  - Does upload size need an override in `maxBodyBytes` and `DefaultBodyLimit`?
  - No third-party scripts/fonts/origins that violate CSP (`src/lib/csp.ts`)?
- **Next.js 16 & state:**
  - Every `(app)` route has a `loading.tsx` skeleton without duplicating `<main>`?
  - Client forms hold only unsaved user input, calling `router.refresh()` inside
    `startTransition` after saves?
  - Any `history.replaceState` call passes `null` (never `history.state`) so URL
    fragments survive `router.refresh()`?
  - Timestamps displayed in UI come pre-converted from the API in studio local
    date/time (`on_date`, `at_time`), not formatted in browser/UTC?
- **Visual & responsive rules (`docs/DESIGN.md`, `docs/UI_AUDIT.md`):**
  - Works cleanly at 390px, 820px, and 1400px with zero horizontal scroll?
  - No `sr-only` directly on a `<table>` (wrap in `<div className="sr-only">`)?
  - Touch targets >= 44px on mobile; font size >= 12px; WCAG contrast >= 4.5:1
    (3:1 large text) in both Daylight and Emerald themes?
  - Coral attention colour always paired with a word ("Full", "Overdue", etc.)?
  - New CSS component rules placed inside `@layer components` in `globals.css`?

## 6. Deployment & Operations (`deploy/`)
- Are new environment variables added to `.env.example`, `deploy/.env.example`,
  `deploy/docker-compose.yml` (both `api` and `worker` if needed), and
  `docs/ARCHITECTURE.md` / `docs/DEPLOY.md`?
- Does startup fail loudly with a clear message if required production config is
  half-configured?
- Are new migrations strictly additive (never dropping columns/tables in use)?
