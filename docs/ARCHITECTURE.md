# ncrm architecture

How the system is put together, how its parts connect, and how a request
travels through it. Things marked *(planned)* are designed but not built.

## The big picture

```
                         ┌───────────────────────────────────────────┐
  Owner / staff          │ nginx (TLS, X-Real-IP)          (planned) │
  browser ── HTTPS ─────▶│ the only thing exposed to the internet    │
                         └──────────────────┬────────────────────────┘
                                            │
                         ┌──────────────────▼────────────────────────┐
                         │ Dashboard: Next.js 16 (web/)              │
                         │  pages: server-rendered per request, CSP  │
                         │  /api/*: same-origin gateway to the API   │
                         └──────────────────┬────────────────────────┘
                                            │ HTTP on the private network
                                            │ (cookie, Origin, X-Real-IP)
                         ┌──────────────────▼────────────────────────┐        ┌───────────────────┐
  Meta WhatsApp ────────▶│ ncrm-api (Rust, Axum)                     │◀──────▶│ PostgreSQL 16     │
  (signed deliveries     │  /webhooks/whatsapp: the one path nginx   │  SQL   │  public: studio   │
   to one path)          │  passes straight to the API               │        │    data, RLS      │
                         └───────┬───────────────────────────────────┘        │  platform:        │
                                 │ HTTPS out: WhatsApp Cloud API,             │    sign-in data   │
                                 │ and the AI provider (bot's AI mode)        │  messages table   │
                         ┌───────┴───────────────────────────────────┐        │    is the outbox  │
                         │ ncrm-worker (Rust)                        │◀──────▶│                   │
                         │ upkeep; re-sends queued WhatsApp messages │  SQL   │                   │
                         └─────────────────────┬─────────────────────┘        └───────────────────┘
                                               │ HTTPS out
                                               ▼
                                       WhatsApp Cloud API
```

| Process | What it does | Talks to |
|---|---|---|
| Dashboard (`web/`) | The owner and staff interface. Renders pages on the server and forwards `/api/*` calls to the API. Holds no data and no secrets of its own. | `ncrm-api` only |
| `ncrm-api` | Every API request: sign-in, studio data, and WhatsApp's webhook. Answers fast; the bot's reply and sending happen after the response. | Postgres, WhatsApp Cloud API, the AI provider (only if AI mode is used) |
| `ncrm-worker` | Background work: upkeep every few minutes, and every 20 seconds any WhatsApp message still waiting to go out. | Postgres, WhatsApp Cloud API |
| `ncrm-admin` | A command-line tool for whoever runs the server: which WhatsApp number belongs to which studio. | Postgres |

The API and the worker never call each other. They coordinate through
Postgres: the API writes rows (a message to send, a job to run) and the
worker picks them up. A crash in one never loses work for the other.

## Code layout

```
crates/
  ncrm-core/    domain logic and ALL database access; no HTTP
    src/db.rs        connection pool, migrations, TenantTx
    src/auth.rs      sign-in: codes, sessions, studio switching
    src/access.rs    what each role may do
    src/orgs.rs, branches.rs, audit.rs   studio data
    src/staff.rs     the team: hire, change role/phone/branch, deactivate
    src/students.rs  students, their contacts, search
    src/rooms.rs     rooms inside a branch
    src/batches.rs   classes and their weekly slots; clash checks
    src/plans.rs     prices: monthly fees, packs, drop-ins
    src/enrollments.rs  putting students in classes and taking them out
    src/credits.rs   class credits from packs and drop-ins
    src/attendance.rs  sessions (one meeting of a class), marks, teacher
                     check-in, cancelling, alerts
    src/fees.rs      charges, payments and how they settle, receipts, dues,
                     monthly fees
    src/reports.rs   counts and sums for the dashboard's graphs
    src/jobs.rs      what the worker does for every studio
    src/whatsapp.rs  the client for Meta's WhatsApp Cloud API (sign-in codes,
                     text, templates, capped media downloads), and checking
                     and reading its webhook (text and inbound media)
    src/messaging.rs conversations and messages: the inbox, approved templates,
                     per-studio encrypted AI provider config, outbox & sending
    src/bot.rs       what the bot may say to whom: multi-child menu & booking/
                     absence, teacher attendance/leave via WhatsApp, and AI
                     mode (Anthropic, OpenAI, or OpenAI-compatible)
    src/crypto.rs    AEAD envelope encryption (AES-256-GCM via `ring`) with
                     per-studio `(org_id, purpose)` AAD
    src/import.rs    student lists from .xlsx/.csv: safe reading, preview, commit
    src/validate.rs  shared input checks with plain messages
    src/phone.rs     phone number normalization
  ncrm-api/     HTTP layer (Axum)
    src/lib.rs       routes and protective layers (headers, limits, timeout)
    src/security.rs  origin check, per-IP rate limits, client address
    src/extract.rs   cookie → session → studio context
    src/error.rs     the one JSON error format
    src/sign_in.rs   /auth/*
    src/branches.rs  /branches, the pattern for studio-scoped routes
    src/team.rs      /staff
    src/students.rs  /students and their contacts
    src/summary.rs   /summary, the counts on the home page
    src/classes.rs   /rooms, /batches
    src/plans.rs     /plans
    src/enrollments.rs  /students/{id}/enrollments, /enrollments, credits
    src/import.rs    /students/import: raw file uploads with their own size limit
    src/attendance.rs  /sessions, /attendance/alerts, /students/{id}/attendance
    src/fees.rs      /fees/..., /payments, /charges, /students/{id}/fees
    src/reports.rs   /reports/..., /batches/{id}/history
    src/inbox.rs     /inbox/..., /inbox/media/{id}, /messaging/settings, /messaging/ai, /messaging/templates
    src/webhook.rs   /webhooks/whatsapp: Meta's deliveries, signature-checked
    src/bin/ncrm-admin.rs  the operator's tool: which WhatsApp number is
                     which studio's; `say` to try the bot in test mode
  ncrm-worker/  background jobs on a timer (see "Background jobs")
migrations/     SQL, applied in order, embedded into the binaries
web/            the dashboard (Next.js 16, TypeScript, Tailwind 4)
  src/proxy.ts               CSP nonce + security headers, sign-in redirect
  src/app/api/[...path]/     same-origin gateway to the Rust API
  src/app/(auth)/            sign-in, choose a studio
  src/app/(app)/             the signed-in app: shell, home, today
                             (attendance), branches, classes (timetable,
                             prices), students, team, more
  src/app/(app)/loading.tsx  the skeleton shown while any page loads
                             (detail pages have their own)
  src/components/ui.tsx      Page, PageHeader, SectionHeader, Stat,
                             EmptyState: what every screen is built from
  src/components/graphs.tsx  bars, meters, ranked rows, flow, dots
                             (server-rendered, no JS, no chart library)
  src/components/travel.tsx  the name that moves from a list to a title
  src/components/tabs.tsx    tabs over server-rendered panels
  src/components/icons.tsx   the icon set, drawn in the repo
  src/components/timetable.tsx  the week grid (server-rendered, no JS)
  src/components/session-row.tsx  one class meeting as a row, with its marking state
  src/lib/nav.ts             which pages a role sees, in one place
  public/templates/          the student import template (.xlsx, .csv)
scripts/make_student_template.py  rebuilds that template
scripts/ui-audit/                 browser checks of every screen (see docs/UI_AUDIT.md); not part of CI
  src/lib/api-server.ts      server-side API calls (server-only)
  src/lib/api-client.ts      browser-side API calls through /api
  src/lib/bff.ts, csp.ts, safe-redirect.ts   security helpers (unit-tested)
```

Rust dependencies point one way: `ncrm-api` and `ncrm-worker` depend on
`ncrm-core`, which knows nothing about HTTP. The dashboard depends on the
API's JSON contract only (`web/src/lib/types.ts`).

## The database

One PostgreSQL database, two schemas, two roles.

| | `public` schema | `platform` schema |
|---|---|---|
| Holds | Studio data: organizations, branches, staff, students, contacts, rooms, classes, plans, enrollments, class credits, audit log, and later attendance and fees | Data that exists before anyone is inside a studio: sign-in codes, sessions |
| Every row has | `org_id` | no studio |
| Protected by | Row-level security, policy per table | No access for `ncrm_app` at all |

| Role | Can log in | Used for |
|---|---|---|
| Owner (the `DATABASE_URL` user) | yes | Running migrations; sign-in queries; worker jobs that sweep all studios. Owns the tables, so row-level security does not restrict it. |
| `ncrm_app` | no | Every studio-scoped query. Row-level security limits it to one studio. |

### How a connection becomes "inside one studio"

`TenantTx::begin(pool, org_id)` in `ncrm-core/src/db.rs`:

1. Borrows a connection from the pool and starts a transaction.
2. `SET LOCAL ROLE ncrm_app`: for this transaction only, act as the
   restricted role.
3. `set_config('app.org_id', <uuid>, true)`: for this transaction only,
   remember which studio we are in.
4. Every table's policy compares `org_id` to `app_current_org()`, which
   reads that setting. Rows of other studios are invisible and cannot be
   written.

Both settings end with the transaction, so the next request that borrows
the same pooled connection starts clean. A test proves this. Full rules:
`docs/TENANCY.md`.

### Studio tables

| Table | One row is | Notes |
|---|---|---|
| `organizations` | a studio (the tenant) | Its `id` is the `org_id` everywhere else |
| `branches` | a place the studio teaches | |
| `staff` | a person on the team, with a role | Phone unique per studio; that phone is how they sign in |
| `students` | someone who takes classes | Status `active`, `paused` or `left` (with `left_on`, the day they left); never deleted by the app (see below) |
| `contacts` | a WhatsApp number we may message | Phone unique per studio, so siblings share one parent |
| `student_contacts` | "this contact is the mother/father/self… of this student" | At most one `is_primary` per student; up to 4 per student |
| `rooms` | a space inside a branch | Optional capacity; name unique per branch |
| `batches` | a class that meets every week ("Hip-hop Beginners") | Branch, optional room and usual teacher, capacity, first and last day; archived, never deleted |
| `batch_slots` | one weekly meeting of a class ("Monday 18:00–19:00") | Wall-clock time of the branch; no class crosses midnight |
| `plans` | a price | `monthly`, `pack` (N classes within D days) or `drop_in`; money in whole paise |
| `enrollments` | "this student is a regular in this class" | `ended_on` is the day they left; one open enrollment per student and class |
| `credit_lots` | classes given at once (a pack sold, a drop-in, free classes) | Price copied at sale; `expires_on` is the last usable day. Append-only |
| `conversations` | one WhatsApp number's thread with the studio | Phone unique per studio. Holds unread count, "needs a person", when the bot is paused until, when they last wrote (WhatsApp's 24-hour reply window), and multi-turn `bot_state` |
| `messages` | one WhatsApp message, in or out | Also the outbox: an outgoing row starts `queued` with optional approved `template`/`template_language` or inbound `media_id`/`media_mime`/`media_filename`. Only delivery columns update after queue. WhatsApp's own message id is unique per studio |
| `wa_templates` | studio-approved WhatsApp message templates | Holds template name, language, category, placeholder wording, and `param_count` for initiating conversations or replying outside the 24-hour window |
| `staff_leaves` | instructor cover / leave reports | Recorded when an instructor reports leave (e.g. over WhatsApp); linked by composite `(org_id, staff_id)` and `(org_id, session_id)` FKs |
| `credit_moves` | a later change to a lot (used, returned, taken back) | Append-only; a trigger keeps each lot between 0 and its size |
| `sessions` | one meeting of a class on one date ("Hip-hop Beginners, Monday 23 Nov, 18:00") | Created on demand from weekly slots up to `BOOKING_DAYS_AHEAD` (30) days ahead, or added/rescheduled manually (`manual = true`, remembering `origin_date`/`origin_starts_at`). `scheduled` or `cancelled` (with a reason). Holds `room_id`, `instructor_id`, and `teacher_present` |
| `attendance` | one student's mark at one session | `present`, `late`, `absent` or `excused`; `drop_in` for someone who isn't a regular; remembers the credit lot it used, or `owes_credit` when there was none |
| `session_bookings` | drop-in booking or waitlist entry for a session | `booked`, `waitlisted`, or `cancelled`; enforces class & drop-in capacity under lock and promotes waitlisted guests FIFO when a spot opens |
| `student_breaks` | date range when an enrolled student is away | Skips expected rosters and absence streaks between `starts_on` and `ends_on` without ending enrollments |
| `charges` | money a student owes: a month's fee for a class, a pack that was sold, anything added by hand | Amount in paise; never edited, only *voided* with a reason. One monthly fee per class membership per month, ever |
| `charge_adjustments` | discounts and partial waivers on a charge | Append-only; a trigger keeps `paid + waived <= amount_paise` under the student fee lock |
| `payments` | money received | Receipt number counting up per studio with no gaps; never edited, only voided |
| `payment_allocations` | "this much of that payment went to that charge" | A trigger keeps the total within both the payment and the charge |
| `payment_links` | Razorpay payment links sent for a student | Matched idempotently when signed webhook `payment_link.paid` arrives |
| `fee_reminder_logs` | automated upcoming/due/overdue/escalated fee notices | `UNIQUE (org_id, charge_id, stage)`; records WhatsApp delivery or `desk_fallback` |
| `message_wallets` / `wallet_entries` | per-studio WhatsApp message metering | Tracks remaining credits cleanly (`>= 0`) and logs each usage/top-up entry |
| `receipt_counters` | the last receipt number given out in a studio | One row per studio, updated inside the payment's transaction |
| `daily_studio_rollups` | per-studio daily attendance, movement & collection cache | Keyed by `(org_id, on_date)`; refreshed during upkeep and custom range queries |
| `audit_log` | something that changed, who did it | Append-only: the app role can insert and read, not change or delete |

`organizations` also holds two fee settings: `fees_from` (the first month
monthly fees are created for; NULL means off) and `fee_due_day`.

```
students ──< student_contacts >── contacts
   │
   ├──< enrollments >── batches ──< batch_slots
   │         │            │  └──▶ rooms ──▶ branches
   │         └──▶ plans   ├──▶ staff (usual teacher)
   │                      └──< sessions ──▶ staff (who taught that day)
   ├──< attendance >─────────────┘
   │        └──▶ credit_lots (the credit this class used)
   │
   ├──< credit_lots ──< credit_moves
   │         └──▶ plans
   │
   ├──< charges ──▶ enrollments (monthly fee) or credit_lots (pack sold)
   │       ▲
   │       └── payment_allocations ──┐
   └──< payments ◀───────────────────┘
```

A class's room must be in the class's branch. The database enforces that
too: `batches` references `rooms (org_id, branch_id, id)`, so a room from
another branch (or another studio) is refused. With `room_id` NULL, the
default `MATCH SIMPLE` skips the check.

Every arrow is a composite foreign key that includes `org_id`. Foreign
key checks ignore row-level security, so a plain `branch_id` key would let
a student point at another studio's branch; with `(org_id, branch_id)` the
database itself refuses it.

The app role has no `DELETE` on `students`, `staff`, `batches`, `plans` or
`enrollments`. On `contacts`, `ncrm_app` may delete only a row with zero
`student_contacts` links (enforced by the `contacts_delete_only_unlinked`
trigger in migration 0010 so merging duplicate contacts can drop the
empty record without allowing active parent links to be deleted). People
leave by status (`left`, deactivated); classes are archived; plans stop
being offered; leaving a class sets `ended_on`. Erasing a person on
request is a separate, audited job, not a button (planned; see `docs/PLAN.md`).

`sessions` and `attendance` are the two studio tables where the app role
may delete, each for one reason. Sessions nobody has touched are removed
when a class's days or times change, so they're made again from the new
slots. Attendance rows go when a drop-in was added by mistake or the class
is cancelled. In both cases any credit used is first given back through
the ledger, and the audit log keeps who did it and how many credits were
returned.

Class credits are a ledger the app role can only add to: `SELECT, INSERT`
on `credit_lots` and `credit_moves`, nothing else. A credit is never
edited; a correction is a new move with a reason. The trigger
`credit_moves_keep_balance` refuses any move that would take a lot below
zero or above its original size, so even a bug or two screens saving at
once can't spend a credit twice.

Money has the tightest grants in the schema. On `charges` and `payments`
the app role has `SELECT, INSERT` and a *column-level* `UPDATE` on only
`voided_at`, `voided_by` and `void_reason`: it cannot change an amount, a
date or a receipt number, and cannot delete. Two triggers finish the job:
`fees_void_rules` refuses to un-void and removes a voided row's
allocations in the same statement, and
`payment_allocations_stay_in_bounds` refuses an allocation that would
exceed its payment or its charge, or that touches a voided row. The
allocation's foreign keys include `student_id`, so one student's money
can't pay another's charge. `fees.rs` tests try each of these as the app
role and expect a refusal.

### How a payment settles

`fees::settle(student)` runs after anything that changes a student's
money. It walks the payments that still have unallocated money (oldest
first) and the charges that are still open (earliest due first) and
writes allocations until one side runs out. So:

- a payment clears the oldest dues first;
- paying more than is owed leaves the rest on the payment as an
  *advance*, which the next charge takes automatically;
- voiding a payment or a charge frees its allocations, and `settle` moves
  that money to whatever else is open. Allocations that already exist are
  never reshuffled, so an old receipt keeps saying what it said;
- money handed over for a pack at the moment it's sold goes to that pack
  first (`take_payment(…, towards)`), then follows the rule above.

Monthly fees are created on demand, like sessions:
`fees::ensure_current_month` runs when the fees pages, a student's fees
or the home page load, and when someone joins a class on a monthly plan.
It does nothing until an owner or manager sets `fees_from`. It charges
active students whose membership has started and hadn't ended before the
month began; paused students are skipped until they're active again.

### Concurrency: who wins when two people save at once

| Rule | How it holds |
|---|---|
| A room or teacher isn't double-booked | Every schedule change takes a per-studio lock (`TenantTx::lock_studio("schedule")`, a transaction-scoped advisory lock), then checks for clashes, then writes |
| A class doesn't go over capacity | Enrolling locks the class row (`SELECT … FOR UPDATE`) before counting |
| A studio keeps an owner | The other owners' rows are locked before the check |
| A credit isn't spent twice | The ledger trigger takes a per-lot advisory lock before summing |
| Two people marking the same class don't undo each other | Every change to a session first locks its row (`SELECT … FOR UPDATE` in `attendance::markable`), so the second save runs after the first and sees its marks and credits |
| A session isn't created twice | `sessions` is unique on (studio, class, date, start time) and creation is `INSERT … ON CONFLICT DO NOTHING` |
| One student's money changes one step at a time | A per-student advisory lock (`ncrm:fees:<student>:<studio>`), taken by `fees.rs` before it reads a balance and by the allocation trigger |
| Receipt numbers have no gaps or repeats | The next number comes from updating the studio's `receipt_counters` row inside the payment's transaction: the row lock queues simultaneous payments, a rollback returns the number |
| A month's fees aren't created twice | Unique index on (class membership, month), plus a per-studio `fees-month` lock so the second page load waits and finds nothing to do |

Booking, capacity, owners, credits, marking and payments each have a
test that runs two transactions at once and checks the second one is
refused or waits its turn and then does the right thing (no second
credit spent, the next receipt number, no charge paid twice). The rest
are uniqueness constraints.

### Dates and times

The API server runs on UTC. "Today" for a studio comes from
`TenantTx::studio_today()`, which uses the studio's `timezone` (India by
default). Class times are wall-clock `time` values, sent as `"18:00"`.
Dates are `"2026-11-23"`.

Sessions are generated on demand when opening a day (up to `BOOKING_DAYS_AHEAD` days ahead). A class that started mid-month, ended last week or is archived gets none outside its dates. Manually moved/extra meetings (`manual = true`) keep `origin_date` and `origin_starts_at` so `attendance::ensure` never recreates moved weekly slots and `batches::update` (`forget_untouched`) preserves manual meetings and any session with bookings. Alerts and `summary.unmarked` consider `ended` sessions (`on_date < today` or `on_date = today AND ends_at <= now`), never future sessions. "Has this class
ended?" compares the session's date and end time with
`TenantTx::studio_now()`, the wall-clock date and time in the studio's
timezone. Marking goes back 90 days (`MAX_DAYS_BACK`); an instructor can
correct their own classes for 7 (`INSTRUCTOR_DAYS_BACK`).

Join dates and class start dates can be set in the past. The API returns
`entered_on` next to them: the studio's date when the row was created,
from the SQL function `studio_date(org_id, created_at)`. A date earlier
than `entered_on` was backdated, and the dashboard marks it with a
Backdated pill. Nothing extra is stored: it's worked out from
`created_at`, which nobody can change.

## The dashboard

### Two ways the dashboard reaches the API

```
Browser ──GET /branches──▶ Next.js page (server)
                             │ proxy.ts: nonce + CSP, cookie present?
                             │ (app)/layout.tsx: getMe()  ─┐
                             │ page.tsx: listBranches()   ─┤ api-server.ts
                             │                             ▼
                             │            GET {API_ORIGIN}/auth/me, /branches
                             │            with only the session cookie
                             ◀── HTML, every script carrying the nonce

Browser ──POST /api/branches──▶ Next.js route handler app/api/[...path]
  (fetch from a client           │ path must be on the allowlist
   component, JSON body,         │ only allowlisted headers pass
   cookie sent automatically)    │ body ≤ 64 KB, no redirects followed
                                 ▼
                          POST {API_ORIGIN}/branches  (Origin, cookie, X-Real-IP)
                                 │ API: origin check, session, role, RLS
                                 ◀── JSON + Set-Cookie passed back
```

1. **Server-rendered pages** call the API from the Next.js server with
   `src/lib/api-server.ts`. It forwards only the session cookie, never
   caches, and turns "not signed in" into a redirect to `/sign-in` and
   "no studio picked" into a redirect to `/choose-studio`.
2. **Interactive parts** (sign-in form, adding a branch, a student or a
   team member, editing them, switching studio, signing out) call
   `/api/...` on the dashboard's own origin with `src/lib/api-client.ts`.
   The route handler forwards to the API. After a change, the component
   calls `router.refresh()`, which re-renders the server page with fresh
   data; no data is cached in the browser.

The gateway only forwards paths whose first segment is on the allowlist in
`src/lib/bff.ts`: `attendance`, `auth`, `batches`, `bookings`, `branches`, `breaks`, `calls`, `charges`,
`contacts`, `enrollments`, `fees`, `inbox`, `messaging`, `payments`,
`plans`, `reports`, `rooms`, `sessions`, `staff`, `students`, `studio`,
`summary`. Bodies are read with a running
byte count (`readCapped`), so a missing or false Content-Length can't
push past the limit: 64 KB, or 2 MB for `students/import`
(`maxBodyBytes`). A new
top-level API path is unreachable from the browser until it is added there.

So the browser only ever talks to one origin: the session cookie is
first-party, no CORS is needed, and the API never has to be reachable from
the internet.

### What runs before every page (`src/proxy.ts`)

1. Generates a random 128-bit nonce and sets a strict Content Security
   Policy: scripts only run if they carry the nonce; fonts, styles, images
   and fetches only from our own origin; no framing.
2. Sends visitors without a session cookie to `/sign-in?next=…`. This is a
   convenience only; the API decides whether a session is valid.

Static security headers for every response (nosniff, frame denial,
referrer policy, permissions policy, HSTS in production) are set in
`next.config.ts`.

### Pages

| Route | Who | Shows |
|---|---|---|
| `/sign-in` | anyone | Phone, then 6-digit code |
| `/choose-studio` | signed in, several studios | Studio picker |
| `/` | signed in with a studio | Setup checklist driven by `/summary`, counts for students, team and branches |
| `/branches` | signed in with a studio | Branch list; add form for owners and managers |
| `/students` | manage students | Search by name or 4+ phone digits, filter by status, 50 per page |
| `/students/new` | manage students | Student details and up to 4 contacts |
| `/students/[id]` | manage students | Profile, contacts (add, remove, choose the main one), edit details and status |
| `/team` | manage staff | Team list with per-person edit; add someone. Only owners see the "Owner" role |
| `/classes` | everyone | The week as a timetable per branch; each class fills up as students join and turns to the attention colour when full. A list by day on phones |
| `/classes/new` | manage classes | Name, branch, room, teacher, capacity, then days and times |
| `/classes/[id]` | everyone | Schedule, how full, roster (teacher of the class and front desk), add or take out students, edit and archive |
| `/classes/plans` | manage students | Prices by kind; owners and managers add and edit |
| `/branches` | (now also) | Rooms per branch, added and edited in place |
| `/students/[id]` | (now also) | Their classes, put in a class, class credits, sell a pack, give or take back credits; Backdated pills on the join date and class starts |
| `/students/import` | manage students | Choose a file and a default branch; see every row's fate (added, already here, repeated, can't be added, added with a note); add them |
| `/attendance` ("Today") | everyone | One day's classes with how marking stands, by branch; step back or forward up to 30 days ahead; add one-off extra meetings. Beside it: earlier classes still not marked, and students who missed three in a row. Instructors see alerts for their own classes |
| `/attendance/[id]` | everyone; marking for the class's teacher and anyone who marks any class | The roster with Present / Late / Absent / Excused per student, "Everyone's here", one Save that sends only what changed; teacher check-in and substitute; drop-in bookings and waitlist queue; add or remove a drop-in; reschedule one meeting; cancel with a reason, or bring back |
| `/more` | everyone | On phones, the pages that don't fit in the bottom bar |
| `/` | (rebuilt) | The day's headline; attendance over four weeks; what needs you (unmarked classes, absence streaks, overdue fees); four figures; fees this month, classes by how full, joined and left. The setup checklist shows only until it's done |
| `/attendance` | (now also) | The day as a strip of classes that fill in as they're marked |
| `/fees` | (now also) | This month's collection per day against what fell due; what's owed by how late |
| `/students/[id]` | (rebuilt) | Header, three figures, then tabs: Classes, Fees, Attendance, Details. `#fees` and the other fragments open a tab directly |
| `/classes/[id]` | (now also) | Came and away at the last eight meetings |
| `/fees` | manage fees | To collect, overdue and (owners, managers) collected this month; switch monthly fees on; who owes, most overdue first, by branch; the day's payments with totals by method |
| `/fees/receipts/[id]` | manage fees | One receipt, laid out to print or save as PDF |
| `/students/[id]` | (now also) | Fees: balance, charges, payments, take a payment, add a charge; cancel either (adjust fees). Selling a pack can record the payment in the same step |
| `/` | (now also) | "Fees to collect" tile for roles that handle fees |
| `/` | (now also) | "Classes today" tile, in the attention colour when classes need marking |
| `/students/[id]` | (now also) | Attendance: came and missed in the last 30 days, and the latest marks |

Navigation shows only the pages the role can open (built from the
capabilities in `/auth/me`). That is a convenience: a page opened directly
by someone without the capability shows "You can't open …", and the API
refuses the data anyway. A student or member id that isn't a UUID, doesn't
exist, or belongs to another studio gives the same 404 page
(`(app)/not-found.tsx`, drawn inside the signed-in shell).

The list of pages lives in `src/lib/nav.ts`, with an icon each. Desktop
shows it as a sidebar; the phone's bottom bar has room for five, and with
more it shows the first four and "More".

Every page under `(app)` streams: `loading.tsx` shows a skeleton at once
and the page replaces it when its data arrives. Two consequences. A page
that turns out not to exist is answered with status 200 and the
not-found screen (the status line had already been sent); nothing here
is indexed, so that only matters for logs. And `redirect()` from a page
happens in the browser, not as an HTTP redirect; the sign-in redirect is
unaffected because it happens in the layout and in `proxy.ts`, before
anything streams.

Theme (Daylight or Emerald) is a plain, non-sensitive `ncrm_theme` cookie
read on the server, so the page renders in the right theme without a
flash.

## A request through the API, step by step

Example: the dashboard calls `POST /branches`.

```
Dashboard gateway           ncrm-api                                Postgres
   │ POST /branches            │                                        │
   │ Cookie, Origin,           │                                        │
   │ X-Real-IP                 │                                        │
   │──────────────────────────▶│ 0. layers: body ≤ 64 KB, 30 s timeout, │
   │                           │    Origin must be on ALLOWED_ORIGINS   │
   │                           │ 1. Staff extractor:                    │
   │                           │    hash cookie token, look up session ─▶ platform.sessions
   │                           │    check staff still active          ─▶ staff (as owner)
   │                           │ 2. Body extractor: parse JSON          │
   │                           │ 3. staff.require(ManageBranches)       │
   │                           │ 4. TenantTx::begin(org_id)           ─▶ SET LOCAL ROLE ncrm_app
   │                           │                                        │ set app.org_id
   │                           │ 5. INSERT branch                     ─▶ RLS checks org_id
   │                           │ 6. INSERT audit_log entry            ─▶ same transaction
   │                           │ 7. COMMIT                            ─▶
   │◀──────────────────────────│ 201 + branch JSON                      │
   │                           │ + no-store, nosniff, no-referrer, CSP  │
```

Every failure becomes `{"error": {"code": "...", "message": "..."}}`:

| Code | Status | Meaning |
|---|---|---|
| `not_signed_in` | 401 | No valid session, or no longer staff there |
| `choose_studio` | 409 | Phone works at several studios; none picked |
| `not_allowed` | 403 | The role can't do this |
| `bad_origin` | 403 | A state-changing request from a page that isn't the dashboard |
| `not_found` | 404 | Doesn't exist, or belongs to another studio (indistinguishable on purpose) |
| `conflict` | 409 | Duplicate (for example a branch name) |
| `invalid_input` | 400 | Bad or missing fields, malformed JSON |
| `too_large` | 413 | Body over 64 KB |
| `invalid_code` | 401 | Sign-in code wrong, expired or used |
| `code_locked` | 429 | Too many wrong guesses; ask for a new code |
| `too_many_requests` | 429 | Per-phone or per-IP rate limit |
| `internal` | 500 | Our fault; detail goes to the log only |

The dashboard gateway adds two of its own: `api_unreachable` (502) and the
same `not_found`/`too_large` shapes for paths or bodies it refuses itself.

### Endpoints

| Method and path | Needs | Does |
|---|---|---|
| `GET /healthz` | nothing | Database reachable? |
| `POST /auth/code`, `/auth/verify` | nothing (rate limited) | Sign-in, see below |
| `GET /auth/me` | session | Who am I, which studio, which capabilities |
| `POST /auth/studio`, `/auth/sign-out` | session | Switch studio, sign out |
| `GET /summary` | view studio | Counts for the home page (branches, students, team, classes, plans, classes today, classes needing marks) and the studio's date. `dues_paise` and `students_owing` are null unless the role handles fees |
| `GET, POST /branches` | view / manage branches | List, add |
| `PUT /branches/{id}` | manage branches | Rename, edit address, close or reopen (not while an active class uses it) |
| `GET, PUT /studio` | view studio / manage branches | Read or update studio name and timezone (validated against `pg_timezone_names`) |
| `GET, POST /staff` | manage staff | List the team, add someone |
| `PUT /staff/{id}` | manage staff | Replace name, phone, role, branch, active |
| `GET /students?q=&status=&branch_id=&limit=&offset=` | manage students | Search and page; returns `{items, total, limit, offset}` |
| `POST /students` | manage students | Create with up to 4 contacts |
| `GET, PUT /students/{id}` | manage students | Profile with contacts; replace name, date of birth, branch, status, notes |
| `POST /students/{id}/contacts` | manage students | Link a contact (reusing one with the same number) |
| `DELETE /students/{id}/contacts/{contact_id}` | manage students | Unlink; the oldest remaining contact becomes the main one |
| `GET /contacts?q=` | manage students | Search studio contacts by name or phone digits |
| `PUT /contacts/{id}` | manage students | Rename a contact across all linked students |
| `POST /contacts/{id}/merge` | manage students | Merge `source_contact_id` into `{id}`, preserving primary status |
| `GET /rooms` | view studio | Every room |
| `POST /branches/{id}/rooms`, `PUT /rooms/{id}` | manage branches | Add; rename, resize or close (not while a class uses it) |
| `GET /batches?branch_id=&archived=` | view studio | The timetable: classes with slots, names and how many are in each |
| `POST /batches`, `PUT /batches/{id}` | manage classes | Create; replace everything including slots. `active: false` archives and takes everyone out |
| `GET /batches/{id}` | view studio | One class; `roster` is null unless you manage students or teach it |
| `GET /plans` | manage students | Prices (front desk needs them to sell) |
| `POST /plans`, `PUT /plans/{id}` | manage classes | Add; change name, price, terms, offered. The kind never changes |
| `GET, POST /students/{id}/enrollments` | manage students | Their classes; put them in one |
| `POST /enrollments/{id}/end` | manage students | Take them out from today |
| `GET /students/{id}/credits` | manage students | Usable classes, next expiry, every lot |
| `POST /students/{id}/credits/sell` | manage fees | Sell a pack or drop-in: `{plan_id, paid?: {method, reference?}}`. The price becomes a charge, paid on the spot or left due |
| `POST /students/{id}/credits/give`, `/take-back` | manage classes | Free classes or take some back, with a reason |
| `POST /students/import/preview?branch_id=` | manage students | Body: the .xlsx or .csv file. What would happen to every row; writes nothing |
| `POST /students/import?branch_id=` | manage students | Same file: adds ready rows in one transaction (`email`, `society`, `opening_balance`, optional `pack_credits` when `ManageClasses`), skips the rest |
| `GET, POST /leads` | manage students | List leads (`?status=`) or create with opportunity name, email, revenue, priority, society, `call`/`email`/social sources |
| `PATCH /leads/{id}` | manage students | Inline update lead fields (`opportunity_name`, `email`, `expected_revenue_paise`, `priority`, `society`, `source_tag`, `interested_style`, `branch_id`, `notes`) and stage moves (refuses direct jump to `converted`) |
| `POST /leads/{id}/trial` | manage students | Book lead onto an upcoming studio session (`trial_booked`), enforcing `batches -> sessions -> studio_leads` lock order and class capacity |
| `GET /leads/trial-sessions` | manage students | Next 14 days of open studio meetings for trial scheduling (auto-materializes missing timetable sessions) |
| `GET /leads/analytics` | manage students (`ViewFinancials` for `₹` pipeline sums) | 7-stage funnel breakdown, conversion rate %, source attribution; hides revenue rollups from `FrontDesk` |
| `GET /leads/export?format=csv\|xlsx` | manage students | Formula-safe CSV or `.xlsx` lead export |
| `POST /leads/import/preview`, `/leads/import` | manage students | Bulk import `.xlsx`/`.csv` leads/calling sheets (up to 5,000 rows, deduped by phone/email); `GET /leads/import/template?format=csv\|xlsx` |
| `GET, POST /public/leads/{slug}` | public (rate-limited) | Hosted studio inquiry lookup (active branches & styles) and honeypot-guarded form submission |
| `POST /webhooks/email-inbound` | HMAC / Bearer secret | Signed inbound Email-to-Lead intake (`X-Email-Signature-256` or `Authorization: Bearer`), deduplicated by `Message-ID` |
| `GET /sessions?date=&branch_id=` | view studio | One day's class meetings (today by default, 90 days back to 30 days ahead) with capacity, booking, waitlist, and attendance counts |
| `POST /sessions` | mark any attendance | Schedule a one-off extra meeting for an active class (`manual = true`, room/teacher clash guarded) |
| `GET /sessions/{id}` | view studio | One meeting; `roster`, `bookings`, and `trials` are null unless you may mark it or manage students; `can_mark`, `has_marks` |
| `PUT /sessions/{id}` | mark any attendance | Reschedule one meeting to another date/time/room/instructor (`manual = true`, date/time locked once attendance is marked) |
| `POST /sessions/{id}/bookings`, `DELETE /bookings/{id}` | mark any attendance | Book a drop-in spot or add to waitlist FIFO when full; cancelling promotes the earliest waitlisted guest |
| `PUT /sessions/{id}/trials/{lead_id}` | mark own attendance (session's teacher or mark-any) | Mark booked trial prospect `attended` / `no_show`; `attended` auto-advances `trial_booked` leads to `trial_attended` |
| `GET/POST /students/{id}/breaks`, `DELETE /breaks/{id}` | manage students | Scheduled date breaks (non-overlapping, skip expected rosters and streak alerts during those dates) |
| `PUT /sessions/{id}/attendance` | mark own attendance, and the session must be yours unless you mark any | Body `{marks: [{student_id, status}]}`. Each mark replaces that student's earlier one. Up to 600 at once |
| `POST /sessions/{id}/drop-ins`, `DELETE /sessions/{id}/drop-ins/{student_id}` | same | Add someone who isn't a regular (marked present, one credit used); take them off again (credit returned) |
| `PUT /sessions/{id}/teacher` | same | `{present, instructor_id}`. Instructors can check themselves in; only "mark any" can set a substitute or mark a teacher absent |
| `POST /sessions/{id}/cancel`, `/restore` | mark any attendance | Cancel with a reason (marks cleared, credits returned); undo it |
| `GET /attendance/alerts` | view studio | Classes in the last 7 days that are over and not fully marked; students whose last three or more marks in a class are absences. Instructors get their own classes only |
| `GET /attendance/teachers` | view studio | Teacher attendance summary (present/late/excused/absent counts & scheduled sessions taught; Instructors see self only). `/export?format=csv\|xlsx` downloads formula-safe CSV/Excel |
| `GET/POST/DELETE /attendance/teachers/leaves` | view studio / mark any | List reported teacher leaves, mark self/staff leave, or clear/delete reported leave |
| `GET /students/{id}/attendance` | manage students | Came and missed in the last 30 days, and the latest marks |
| `GET /reports/attendance?days=` | view studio | Marks per day across the studio (came, away), one row for every day, 7 to 92 days |
| `GET /reports/students` | view studio | Joined and left per month, last six months |
| `GET /reports/fees` | manage fees | What's owed in four age buckets; `collection` (charged, collected, per day this month) is null without "view financials" |
| `GET /reports/range?from=&to=&branch_id=` | view studio | Daily attendance, student movement, and role-gated collection & dues over up to 366 days from `daily_studio_rollups` |
| `GET /reports/summary` / `GET /reports/monthly-rollup` | view studio | Real-time attendance/student/fee/lead KPI snapshot and 12-month roll-up table (`collected_paise` role-gated) |
| `GET /reports/export?kind=&from=&to=&format=csv\|xlsx` | view studio / fees / financials | Paginated (no 200-row cap) formula-safe CSV or Excel `.xlsx` export (`attendance`, `dues`, `payments`) with `Content-Disposition: attachment` |
| `GET/PUT /reports/morning-summary` | view financials | Daily owner WhatsApp morning summary toggle and preview (queued once per studio date by worker) |
| `GET /batches/{id}/history` | view studio | Came and away at a class's last eight marked or cancelled meetings |
| `GET /inbox` | use inbox | WhatsApp & Instagram conversations (`?channel=whatsapp\|instagram` optional), waiting-first, studio clock |
| `GET/POST /inbox/quick-replies`, `PATCH/DELETE /inbox/quick-replies/{id}` | use inbox / manage messaging | Searchable saved quick-reply handover templates with `{{name}}`/`{{studio}}`/`{{inquiry_url}}` variables |
| `POST /inbox/start` | use inbox | `{phone, template_id, params?}`: start or reopen a conversation with an approved WhatsApp template |
| `POST /inbox/{id}/link-contact` | use inbox | `{phone}`: link an E.164 phone number onto an omnichannel / Instagram thread (and its linked lead if unnumbered) |
| `GET /inbox/media/{id}` | use inbox | Authenticated studio-scoped media proxy for inbound/local attachments (`nosniff`, CSP `default-src 'none'`, `attachment` for docs) |
| `POST /inbox/{id}/media` | use inbox | Raw binary upload (<= 2 MiB; JPEG/PNG/WebP/PDF/audio/MP4) queued into thread & served cleanly in Test/Cloud mode |
| `GET /students/{id}/messages`, `GET /leads/{id}/messages` | manage students + use inbox / use inbox | Read-only communication logs across a student's or lead's conversations |
| `GET /inbox/{id}` | use inbox | One conversation with its latest 200 messages (including media metadata). Opening it marks it read |
| `POST /inbox/{id}/reply` | use inbox | `{text}`: queue a reply (refused more than 24 hours after their last message) and pause the bot there |
| `POST /inbox/{id}/template` | use inbox | `{template_id, params?}`: send an approved template in an existing thread (works outside the 24-hour window) |
| `POST /inbox/{id}/hand-back` | use inbox | Let the bot answer in this conversation again |
| `GET /messaging/settings` | use inbox | Connected or not, bot mode, test/live, AI provider/model/base URL and `has_own_ai_key` (never returns stored keys) |
| `PUT /messaging/settings` | manage messaging | `{bot_mode}`: `menu`, `ai` or `off` |
| `PUT /messaging/ai` | manage messaging | `{provider, model?, base_url?, api_key?, clear_api_key?}`: set studio's AI provider (Anthropic, OpenAI, or HTTPS OpenAI-compatible) and AES-GCM encrypted key |
| `GET /messaging/templates` | use inbox | List studio WhatsApp message templates |
| `POST /messaging/templates` | manage messaging | `{name, language?, category?, body}`: register an approved WhatsApp template |
| `DELETE /messaging/templates/{id}` | manage messaging | Remove a studio WhatsApp template |
| `GET /messaging/wallet` | manage messaging | Remaining WhatsApp message credits, monthly usage, and recent ledger entries |
| `POST /messaging/wallet/top-up` | manage billing | Owner adds message credits to the studio wallet |
| `GET /webhooks/whatsapp` | Meta's verify token | Meta's one-time check that the address is ours |
| `POST /webhooks/whatsapp` | Meta's signature | Incoming messages, delivery reports, and WhatsApp Voice Call webhooks (`field: "calls"`). No session; not behind the origin guard |
| `GET/PUT /studio/telephony` | manage billing | Studio telephony config (`test_mode`, Twilio, Exotel, Ozonetel), masked credential presence (`has_auth_token`, `has_webhook_secret`), caller ID, and calling hours |
| `POST /calls/dial`, `GET /calls/ringing`, `GET /calls/logs`, `PATCH /calls/logs/{id}` | use inbox | Click-to-call dialer (respects `do_not_call`), active inbound pop-up feed, call history, and disposition/DND updates |
| `GET/POST /calls/campaigns`, `POST /calls/campaigns/preview`, `POST /calls/campaigns/{id}/action` | use inbox | Filtered bulk outbound campaign audience preview/creation (up to 5,000 leads, excluding Lost/DND) and start/pause/resume/cancel controls |
| `POST /webhooks/telephony/{provider}` | Telephony HMAC | Verifies `X-Webhook-Signature` per studio caller DID (`To` for inbound or `From` for outbound status callbacks via `resolve_webhook_studio`) and updates/records PSTN call status, `duration_secs`, and inbound caller pop-ups |
| `GET /webhooks/instagram` / `POST /webhooks/instagram` | Meta's verify token / signature | Two-way Instagram DM webhook sync, `instagram` auto-lead capture, and bot/outbox reply via Meta Graph |
| `POST /webhooks/razorpay` | Razorpay HMAC | Verifies per-studio webhook signature and matches paid links to receipts idempotently |
| `GET /fees/summary` | manage fees | To collect, overdue, students owing, fee settings; `collected_this_month_paise` is null without "view financials" |
| `PUT /fees/settings` | manage classes | `{fees_from, fee_due_day}`: start monthly fees from a month (this one or later), or `null` to stop |
| `POST /fees/backfill` | manage classes | Create earlier monthly fees between `from_month` and `to_month` (idempotent; skips waived/existing) |
| `GET /fees/razorpay` / `PUT /fees/razorpay` | manage fees / billing | Masked Razorpay config; Owner stores encrypted API & webhook secrets |
| `GET /fees/reminders` / `PUT /fees/reminders` | manage fees / classes | Fee reminder schedule (upcoming, overdue, escalation) and desk follow-up fallbacks |
| `GET /fees/dues?branch_id=&limit=&offset=` | manage fees | Students who owe, most overdue first |
| `GET /fees/overview?status=&month=&branch_id=&q=&limit=&offset=` | manage fees | Unified Student Fee Dashboard returning billed, paid, pending balance, overdue flag, Red/Green status badge, and month-wise fee recovery breakdown. `/fees/overview/export?format=csv\|xlsx` exports all rows |
| `GET /students/{id}/fees` | manage fees | Balance (due, overdue, advance), charges (with `waived_paise`), payments, and payment links |
| `POST /students/{id}/charges` | manage fees | Add a charge by hand: `{description, amount_paise, due_on?}` |
| `POST /students/{id}/payments` | manage fees | Record money: `{amount_paise, method, reference?, note?, received_on?}` (today or up to 60 days back). Returns the receipt |
| `POST /students/{id}/payment-links` | manage fees | Generate a Razorpay payment link for a student's open balance or chosen amount |
| `GET /payments?from=&to=` | manage fees | Payments in a range with totals by method. Without "view financials": the last 7 days only |
| `GET /payments/{id}` | manage fees | The receipt: what the money went to, and what's still owed |
| `POST /payments/{id}/whatsapp` | manage fees | Queue a WhatsApp payment receipt (24h free-form window or `fee_receipt` template) |
| `POST /payments/{id}/void`, `POST /charges/{id}/void` | adjust fees | Cancel with a reason. Nothing is deleted |
| `POST /charges/{id}/waive` | adjust fees | `{kind, amount_paise, reason}`: record a partial discount or waiver against an open charge |

The two import routes take the file as the raw body, up to 2 MB, with
Content-Type one of the spreadsheet types (or `application/octet-stream`).
Every other route keeps the 64 KB limit. The types a plain HTML form can
send across sites (`text/plain`, `multipart/form-data`,
`application/x-www-form-urlencoded`) are refused, on top of the origin
check and the SameSite cookie.

Updates are `PUT` with the whole object, not `PATCH`. With `PATCH`, a
missing `branch_id` and `"branch_id": null` ("clear it") are easy to mix
up in both Rust and TypeScript; sending everything every time removes the
question. Ids in paths that aren't UUIDs get `not_found`, the same as ids
from another studio.

## Signing in

Accounts support **email or phone + password** as the primary commercial sign-in flow, with a **6-digit one-time code** fallback over WhatsApp (`CODE_SENDER=whatsapp`) or verified email (`EMAIL_PROVIDER=resend | cloudflare | smtp`, defaulting to `log`).

- **Passwords & lockout:** Passwords (8–128 chars) are stored in `platform.accounts` (keyed by canonical `phone`, with optional unique lowercase `email`, `email_verified_at`) using OWASP `PBKDF2_HMAC_SHA256` with `600,000` rounds via `ring::pbkdf2` and per-account random 16-byte salts. Five consecutive bad password attempts lock password sign-in for 15 minutes (`locked_until`).
- **Verification & reset tokens:** `platform.email_tokens` holds single-use email verification links/codes (`verify_email`), password reset links/codes (`password_reset`), and fallback login codes (`login_code`), storing salted HMAC-SHA256 hashes of the random URL token and 6-digit code. Resetting or changing a password revokes sessions; email links are generated strictly from `ALLOWED_ORIGINS.first()` (never the request `Host` header).
- **OTP fallback:** When OTP is used, a 6-digit HMAC code in `platform.login_codes` (or `platform.email_tokens` for verified emails) grants a session after constant-time comparison.

- **One studio:** the session lands in it straight away.
- **Several studios:** the session has no studio until `POST /auth/studio`
  picks one. The same call switches studios later.
- **Every request** re-checks that the person is still active staff with
  the same phone, so deactivating someone takes effect immediately.
- **Signing out** revokes the session and clears the cookie.
- **The cookie** is `__Host-ncrm_session` in production (`HttpOnly`,
  `Secure`, `SameSite=Lax`, `Path=/`, no `Domain`), `ncrm_session` over
  local http.

## Who may do what

Row-level security decides which studio's data a request can reach. The
capability matrix in `ncrm-core/src/access.rs` decides what the person may
do inside it:

| Capability | Owner | Manager | Front desk | Instructor |
|---|---|---|---|---|
| View the studio | ✓ | ✓ | ✓ | ✓ |
| Manage branches | ✓ | ✓ | | |
| Use the WhatsApp inbox (read, reply, hand back to the bot) | ✓ | ✓ | ✓ | |
| Choose how the bot answers | ✓ | ✓ | | |
| Manage staff | ✓ | ✓ | | |
| Manage students (and put them in classes) | ✓ | ✓ | ✓ | |
| Manage classes: timetable, prices, free credits | ✓ | ✓ | | |
| Manage fees (sell packs, add charges, take payments) | ✓ | ✓ | ✓ | |
| Adjust fees (cancel a charge or a payment) | ✓ | ✓ | | |
| Mark any class's attendance | ✓ | ✓ | ✓ | |
| Mark own classes' attendance | ✓ | ✓ | ✓ | ✓ |
| View financial reports | ✓ | ✓ | | |
| Billing and message wallet | ✓ | | | |

`GET /auth/me` returns the list for the current role so the dashboard can
hide what the person can't use. The API checks again on every call, and
the core functions check a third time: every function in `staff.rs` and
`students.rs` that changes data takes an `Actor` (who is acting, with what
role) and calls `actor.require(capability)` itself. A future caller that
isn't an HTTP handler (a worker job, an import, the WhatsApp bot) can't
forget the check.

Team rules on top of the matrix, enforced in `staff.rs` with row locks:

- Only an owner can add an owner or make someone an owner. Managers can't
  edit owners at all.
- Nobody can change their own role or deactivate themselves, so a studio
  can't lock itself out by accident.
- A studio always keeps at least one active owner, even if two owners
  demote each other at the same moment (the other owners' rows are locked
  while the check runs).
- Changing someone's phone ends their sessions: a session only works while
  the staff row still has the phone that signed in.

Instructors can open the home page, so `/summary` needs only "view the
studio". It returns counts, never names or numbers.

Instructors see the whole timetable (so they know where to be), and the
students of their own classes only: `GET /batches/{id}` includes the
roster for staff who manage students and for that class's teacher, and
`null` for everyone else. The roster has names and plans, never phone
numbers.

Attendance has a rule the matrix can't express on its own: *whose class
is it?* `attendance::may_mark` answers it in one place. Owners, managers
and the front desk ("mark any") may mark every class. An instructor
("mark own") may mark a session only if they are that day's teacher or
the class's usual teacher. For a class that isn't theirs, an instructor
gets the counts and no names (`roster: null`), the same as on the class
page. On top of that:

- An instructor can check themselves in, but can't mark themselves
  absent or name a substitute; those are the front desk's to record.
- Cancelling a class and bringing it back need "mark any".
- An instructor can correct marks for a week; older changes go through
  the front desk, and nobody changes attendance older than 90 days.
- Adding a drop-in means searching students, which needs "manage
  students", so in the dashboard it's offered to the front desk and up.

Money follows the oldest rule in bookkeeping: the person who takes the
cash can't also erase the record of it. The front desk adds charges and
records payments; cancelling either needs "adjust fees" (owners and
managers), a reason, and leaves the row in place marked cancelled.
The front desk sees what is owed and the last week of payments (to tally
the drawer and reprint a receipt), but not the month's collection, which
needs "view financials". Instructors see no money at all: `/summary`
sends them `null`.

Reports are counts and sums, never names, so attendance and student
growth need only "view the studio": an instructor sees how the studio is
doing, not who. The fees report follows the fees pages: what is owed for
anyone who handles fees, what was collected only with "view financials".

Front desk sells packs (money comes in) but can't give classes away or
take credits back, because that's revenue the studio doesn't collect.
Those need "manage classes", a reason, and leave an audit entry.

## Defences at a glance

| Threat | Defence | Where |
|---|---|---|
| One studio reading another's data | Row-level security, composite foreign keys | Postgres, `TenantTx` |
| Doing more than the role allows | Capability check in every handler, again in core functions | `access.rs`, `Staff::require`, `Actor::require` |
| A studio losing its last owner | Row-locked "another active owner exists" check | `staff::update` |
| The audit log becoming a contact list | Audit entries record field names and roles, never phone numbers | `staff.rs`, `students.rs` |
| Search input breaking queries | `%` and `_` escaped, length capped, parameters bound | `students::list` |
| Double-booked rooms or teachers | Clash check under a per-studio lock | `batches.rs` |
| Overfilled classes | Capacity counted under a row lock | `enrollments::enroll` |
| Credits spent twice or invented | Append-only ledger, balance trigger with a per-lot lock | migration 0004, `credits.rs` |
| Free classes handed out quietly | Owners and managers only, reason required, audited | `credits::give` |
| An instructor marking (or reading the roster of) someone else's class | One rule, `may_mark`, used by every attendance function; roster withheld when it fails | `attendance.rs` |
| A class attended without paying for it | Coming spends a credit in the same transaction as the mark; with none left the mark is flagged `owes_credit` and settled by the next pack | `attendance::save_mark`, `settle_owed` |
| A credit lost when a mark is corrected or a class cancelled | The mark remembers its lot; changing it, removing a drop-in or cancelling returns the credit to that lot first | `attendance.rs`, `credits::return_one` |
| Attendance rewritten long after the fact | 7 days for instructors, 90 for everyone; every save audited with counts | `attendance::markable` |
| Marking a class that hasn't happened | Sessions exist only for today and earlier | `attendance::ensure` |
| Money quietly edited or deleted | App role can only insert, and fill the three void columns; amounts and receipt numbers are immutable; voids are final | migration 0007 grants, `fees_void_rules` |
| Cash taken and its record removed | Recording is front desk; cancelling is owner/manager only, with a reason, audited | `Capability::AdjustFees`, `fees.rs` |
| A charge paid twice, or more allocated than was paid | Allocation trigger with a per-student lock | `payment_allocations_stay_in_bounds` |
| One student's payment used for another | Allocation foreign keys include `student_id` | migration 0007 |
| Surprise charges when fees ship | Nothing is created until `fees_from` is set; a waived monthly fee never comes back | `fees::ensure_current_month`, `charges_one_per_month` |
| A report leaking who came or who owes | Report queries return counts and sums only; the collection series is withheld without "view financials" | `reports.rs` |
| A sign-in code or the WhatsApp token ending up in a log | The code is never logged; errors from Meta are cut down to a status and error number; the token is hidden from debug output; redirects aren't followed | `whatsapp.rs` |
| Sign-in hanging on Meta, or timing revealing who is staff | The send runs in the background with a 10 second limit; the HTTP answer is identical either way | `sign_in.rs`, `whatsapp.rs` |
| Someone posting made-up WhatsApp messages to the webhook | Every delivery must carry Meta's HMAC of the exact body, keyed with the app secret, compared in constant time; without the two webhook settings the route is closed | `webhook.rs`, `WebhookConfig::signature_is_valid` |
| A studio receiving another studio's messages | The studio comes only from the number a message was sent to; that column can't be written from inside a studio (column-level grant), and a number can belong to one studio | `0009_whatsapp.sql`, `messaging::studio_for_number` |
| The bot telling a stranger about a student | Facts are read by the sender's number, inside the studio, for that contact's own students only; unknown numbers get the timetable | `bot::facts`, tests in `messaging.rs` and `whatsapp_inbox.rs` |
| A message tricking the AI into doing something | The AI can only suggest bounded `[[BOOK:...]]` or `[[ABSENT:...]]` markers verified in code against the sender's own `student_id`s and listed upcoming sessions; arbitrary SQL/tools do not exist | `bot.rs` (`execute_bounded_action`) |
| A studio reading or leaking another studio's encrypted AI key | Keys are sealed with AES-256-GCM using `(org_id, "ai_key")` AAD and an HMAC-derived subkey, never returned on API responses or logs | `crypto.rs`, `messaging.rs`, `auth.rs` |
| Unsafe HTML/SVG executing via inbound WhatsApp files | `GET /inbox/media/{id}` fetches bytes server-side up to 16 MiB over HTTPS without redirects, allows `inline` only for safe raster/audio/mp4 MIMEs, and sends `nosniff`, CSP `default-src 'none'`, and `attachment` for documents | `whatsapp.rs`, `inbox.rs` |
| Parents' numbers and messages collecting in logs | The webhook, the senders and test mode log counts and error numbers, never a number or a message | `webhook.rs`, `messaging::send_queued` |
| Meta retrying a delivery, or two senders at once | WhatsApp's message id is unique per studio; sending claims rows with `SKIP LOCKED` | `messaging::receive`, `send_queued` |
| Payment references piling up in the audit log | Audit entries carry amounts, methods and receipt numbers, never the reference | `fees.rs` |
| Error text showing internals | Constraint names and parser messages turned into sentences | `ncrm_core::error`, `extract.rs` |
| A booby-trapped spreadsheet | 2 MB cap; zip entries actually unpacked under a 30 MB cap before parsing; cells streamed with row and column caps; old .xls refused; parsing on a blocking thread | `import.rs` |
| A cross-site form posting a file | Upload routes accept only spreadsheet content types | `ncrm-api/src/import.rs` |
| Importing the same list twice | Rows already in the studio are skipped; imports take a per-studio lock | `import.rs` |
| Guessing sign-in codes | HMAC storage, 5 attempts per code, 5 codes per phone per hour, cross-instance Postgres IP rate limits | `auth.rs`, `security.rs`, `platform.rate_limits` |
| Concurrent profile or class edits silently overwriting | Optimistic locking (`version` column checked on update, returning `409 Conflict` on mismatch) | `students.rs`, `batches.rs` |
| Missing minor guardian verification or irreversible financial gaps on erasure | Verifiable DPDP Rule 10 parental consent records; owner-only audited erasure jobs (`POST /erasure-jobs`, `ncrm-admin person erase`) that anonymize in place and remove unshared orphan contacts while preserving append-only ledger integrity and sibling contacts | `parental_consents`, `erasure_jobs`, `students.rs` |
| Overbooked events or duplicate make-up credits | Advisory event lock under capacity check; unique `(org_id, source_attendance_id)` make-up lot index tied to `excused` attendance; instructor progress scoped to own students | `events.rs`, `credits.rs`, `students.rs` |
| Self-serve signup / public lead spam or WhatsApp channel hijacking | IP-bucketed rate limits (`platform.rate_limits`) + mandatory OTP phone verification on `/onboarding/signup`; Meta Embedded Signup requires Owner `ManageBilling` and checks uniqueness across all studios; Meta lead webhooks verify raw-byte `X-Hub-Signature-256` and route strictly by stored Page/IG IDs | `onboarding.rs`, `leads.rs`, `orgs::connect_whatsapp` |
| Studio public API keys, secrets, or SSRF webhooks leaking | Keys stored only as SHA-256 hashes (`ncrm_sk_...` returned once at creation, revoked/inactive owner disabled at auth); webhook secrets AES-256-GCM sealed; SSRF guard refuses non-HTTPS, credentials, private/loopback IPs; HTTP clients forbid redirects; CSV exports & Sheets feeds sanitize formula cells | `integrations.rs`, `reports::sanitize_csv_cell`, `crypto.rs` |
| Finding out who is staff | Identical answers and timing for every number | `auth.rs`, `sign_in.rs` |
| Stolen database leaking sessions | Only SHA-256 of tokens stored | `platform.sessions` |
| Cross-site request forgery | SameSite cookie, JSON-only bodies, Origin and Fetch Metadata check | cookie, `security.rs` |
| Script injection (XSS) | React escaping, nonce-based CSP, no inline scripts | `proxy.ts`, `csp.ts` |
| Clickjacking | `frame-ancestors 'none'`, `X-Frame-Options: DENY` | `csp.ts`, `next.config.ts` |
| Open redirects after sign-in | `safeNextPath` | `safe-redirect.ts` |
| Reaching unintended API paths | Gateway path allowlist, strict segments | `bff.ts` |
| Caching personal data | `no-store` on every API response and page | API layers, `proxy.ts` |
| Huge or slow requests | 64 KB body limit, 30 s timeout | API and gateway |
| Known-vulnerable dependencies | `cargo audit`, `pnpm audit` in CI | CI |

## Queries that look across studios

These run as the owner role, outside any studio, and are the only ones
allowed to. The sign-in ones look up only the caller's own phone number or
session; the worker's and the webhook's return studio ids and nothing
else:

| Where | Why it can't be studio-scoped |
|---|---|
| `auth::request_code` | Checks whether a phone is staff anywhere, before any studio is known |
| `auth::verify_code` | Lists the studios a phone works at |
| `auth::memberships`, `select_studio` | Studio switcher |
| `auth::session_from_token`, `staff_context` | Turns a cookie into a studio context, on every request |
| `auth::ensure_temp_test_account` | **Temporary (remove before prod):** env-gated (`ENABLE_TEMP_TEST_ACCOUNT=true`) staging/dev test studio + owner bootstrap |
| `orgs::create`, `orgs::provision` | A new studio doesn't exist yet (`ncrm-admin studio create`) |
| `orgs::find_by_slug` | Used by `ncrm-dev-seed`, self-serve signup uniqueness checks, and `/public/leads/{slug}` intake |
| `orgs::connect_whatsapp` | Owner-only embedded signup check ensuring WhatsApp number IDs, Meta Page IDs, and IG IDs never collide across studios (`ncrm_app` cannot update those columns) |
| `orgs::studio_for_channel` | Routes signed Meta WhatsApp, Lead Ads Page IDs, and Instagram handles to one `org_id` without trusting caller payload `org_id` |
| `orgs::studio_for_inbound_email` | Resolves an inbound Email-to-Lead recipient address (`organizations.inbound_email_address` or `+<slug>` / `<slug>@...`) to one `org_id` after verifying webhook signature |
| `integrations::authenticate_api_key` | Resolves `ncrm_sk_*` Bearer tokens across studios via SHA-256 hash lookup and updates `last_used_at` |
| `integrations::deliver_pending_webhooks` | Scans org IDs with due pending deliveries, then opens `TenantTx` per studio to decrypt secrets and POST signed payloads |
| `auth::cleanup` | Deletes old sign-in codes, expired sessions, and expired rate-limit windows; those tables belong to no studio |
| `security::hit_pg` | Atomic shared per-IP rate-limit window upsert in `platform.rate_limits` across API instances |
| `jobs::studio_ids` | The worker's list of studios to do upkeep for. Returns ids only; everything it then does for a studio runs inside that studio's `TenantTx` |
| `jobs::studios_with_messages_to_send` | The worker's list of studios with WhatsApp messages waiting. Returns ids only; sending then runs inside each studio's `TenantTx` |
| `telephony::studios_with_running_campaigns` | Worker scan returning only `org_id`s with `running` call campaigns; each batch runs inside `TenantTx` under `FOR UPDATE SKIP LOCKED` |
| `telephony::resolve_webhook_studio` | Maps an inbound telephony DID (`caller_id`) to `(org_id, webhook_secret)` after verifying the per-studio HMAC signature |
| `messaging::studio_for_number` | An incoming WhatsApp message names the number it was sent *to*, and nothing else says which studio it is for. Takes Meta's id for that number, returns one studio id or nothing. Called only by the webhook, after the signature check |
| `ncrm-admin whatsapp list / set / clear` | The operator's tool that says which number belongs to which studio. Not reachable over HTTP; it needs the database password |

## Configuration

| Variable | Used by | Meaning |
|---|---|---|
| `DATABASE_URL` | api, worker, tests | Postgres connection. The user must own the schema (and may create databases, for tests). |
| `AUTH_SECRET` | api, worker | At least 32 bytes. Keys sign-in OTP HMACs and derives the AES-256-GCM subkey for sealed AI keys, payment keys, WABA tokens, and webhook secrets. Generate with `openssl rand -base64 48`. |
| `BILLING_WEBHOOK_SECRET` | api | Shared secret verifying HMAC-SHA256 `X-Razorpay-Signature` / `X-Billing-Signature` on `/webhooks/billing`. |
| `INBOUND_EMAIL_WEBHOOK_SECRET` | api | Shared secret verifying `X-Email-Signature-256` / `Bearer` on `POST /webhooks/email-inbound` (`404` when unset). |
| `BILLING_PROVIDER`, `PLATFORM_RAZORPAY_*`, `PLATFORM_RZP_PLAN_*` | api | `test` (default) or `razorpay` for live SaaS subscription checkouts, paid wallet packs, and GST invoicing. |
| `ALLOWED_ORIGINS` | api | Exact dashboard origin(s), comma-separated, e.g. `https://app.example.com`. State-changing requests from other pages are refused. |
| `ALLOW_SELF_SERVE_SIGNUP` | api | Default `true`. Set `false` during an invite-only pilot to disable `/sign-up` and `POST /onboarding/signup`. |
| `ENABLE_TEMP_TEST_ACCOUNT`, `TEMP_TEST_*` | api | **TEMPORARY (remove before prod):** Default `false`. When `true`, provisions the temporary test account documented in `docs/TEMP_TEST_CREDENTIALS.md`. |
| `CLIENT_IP_HEADER` | api | Header carrying the real client IP, set by our own proxy (`x-real-ip`). Unset means use the TCP peer. Only set it when nothing can reach the API except through that proxy. |
| `BIND_ADDR` | api | Default `0.0.0.0:8080`. Bind to `127.0.0.1` in production. |
| `RUN_MIGRATIONS` | api | `1` to apply migrations at startup. |
| `COOKIE_SECURE` | api | Default on (`__Host-` cookie, HTTPS only). `0` only for local http. |
| `CODE_SENDER` | api | `log` (default, development: the code is written to the API's output) or `whatsapp`. |
| `EMAIL_PROVIDER` | api | `log` (default), `resend`, `cloudflare`, or `smtp` for email verification and password reset delivery. |
| `EMAIL_FROM` | api | Sender address (e.g. `ncrm <no-reply@example.com>`) required whenever `EMAIL_PROVIDER` is not `log`. |
| `RESEND_API_KEY` | api | API key when `EMAIL_PROVIDER=resend`. |
| `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID` | api | API token and account id when `EMAIL_PROVIDER=cloudflare`. |
| `SMTP_HOST`, `SMTP_PORT`, `SMTP_USER`, `SMTP_PASS`, `SMTP_TLS` | api | SMTP relay settings when `EMAIL_PROVIDER=smtp` (`SMTP_TLS`: `starttls`, `smtps`, or `plain`). |
| `WHATSAPP_TOKEN`, `WHATSAPP_PHONE_NUMBER_ID` | api, worker | Meta Cloud API access token, and the id of the platform's own number (the one sign-in codes come from). Both or neither. With neither, sign-in codes can't use WhatsApp and studio messages run in **test mode**: stored and shown in the inbox, delivered to nobody. Each studio's own number is not an environment variable; it is set with `ncrm-admin`. |
| `WHATSAPP_OTP_TEMPLATE`, `WHATSAPP_TEMPLATE_LANG` | api | The approved authentication template for sign-in codes and its language code. Defaults `ncrm_sign_in_code`, `en`. |
| `WHATSAPP_API_BASE` | api | Default `https://graph.facebook.com/v21.0`. Must be https. |
| `WHATSAPP_VERIFY_TOKEN`, `WHATSAPP_APP_SECRET` | api | For incoming messages and lead webhook HMAC checks. Both or neither; with neither, webhooks answer 404. |
| `META_APP_ID` | api | Enables `/onboarding/whatsapp/auth-url` and Graph OAuth exchange during self-serve Meta Embedded Signup (uses `WHATSAPP_APP_SECRET`). |
| `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | api | Enables PKCE Google OAuth (`Continue with Google` on `/sign-in` and `/sign-up`). Authorized redirect URI: `<PUBLIC_ORIGIN>/auth/google/callback`. |
| `AI_API_KEY` | api | An Anthropic API key for the bot's AI mode. Unset means a bot set to AI answers with the menu. |
| `AI_MODEL`, `AI_API_BASE` | api | Defaults `claude-haiku-4-5` and `https://api.anthropic.com`. |
| `WORKER_INTERVAL_SECS` | worker | Seconds between housekeeping passes. Default 300, minimum 30. |
| `API_ORIGIN` | dashboard | Where the dashboard's server reaches the API, e.g. `http://127.0.0.1:8080`. Server-side only. |

## WhatsApp

Two outside services are involved, both over HTTPS: Meta's WhatsApp Cloud
API (`https://graph.facebook.com`), and, only when a studio turns on the
bot's AI mode, an AI provider (Anthropic's API by default).

There are two kinds of number. The **platform's number**
(`WHATSAPP_PHONE_NUMBER_ID`) sends sign-in codes to staff. Each **studio
has its own number**, which parents and students write to; it is stored
on the studio (`organizations.wa_phone_number_id`) and set by the
operator with `ncrm-admin whatsapp set`. One access token
(`WHATSAPP_TOKEN`) can send from every number in the WhatsApp Business
account.

### Sign-in codes (out)

```
POST /auth/code ──▶ auth::request_code  (is this number staff? make a code)
        │                     │
        │ 202, always         └─▶ background task ──▶ whatsapp::send_sign_in_code
        ▼                                                   │ HTTPS, bearer token
   the browser                                              ▼
                                              graph.facebook.com/…/messages
```

Sent as an *authentication template* (Meta allows one-time codes only
through templates of that category, with a "copy code" button). The code
is put in the request and then forgotten: it isn't stored in the clear
anywhere (the database has only its HMAC) and isn't logged.

### A parent writes in (in), and the answer (out)

```
 parent's phone
      │ WhatsApp
      ▼
 Meta ── POST /webhooks/whatsapp ──▶ nginx ──▶ ncrm-api  webhook::deliver
        signed: X-Hub-Signature-256                │
                                                   │ 1. check the signature over the raw bytes
                                                   │ 2. which studio? messaging::studio_for_number(to)
                                                   │ 3. TenantTx: messaging::receive  (stored once,
                                                   │    however many times Meta retries)
                                                   │ 4. answer Meta: 200
                                                   ▼
                                    after the response, in the background:
                                    bot::answer ── menu, or the AI provider ──▶ a `queued` message
                                    messaging::send_queued ──▶ graph.facebook.com (from the studio's number)
                                                   ▲
 ncrm-worker, every 20s ───────────────────────────┘  anything still `queued` (WhatsApp was down,
                                                       the API restarted) is sent, up to 4 tries
```

- **The webhook trusts only the signature.** It is the one route that
  takes requests from outside without a session, so it sits outside the
  origin guard and checks Meta's HMAC on every delivery instead. Unsigned
  or wrongly signed: 401, nothing read. With the two webhook settings
  unset it answers 404.
- **Nothing in a delivery can name a studio.** The studio is whichever
  one owns the number the message was sent to, looked up in our table.
  Studios can't set that column themselves (see TENANCY.md), so one
  studio can't point another's number at itself.
- **The `messages` table is the outbox.** A reply (from staff, or from
  the bot) is a row with status `queued`. Sending claims it (`sending`),
  calls WhatsApp with no transaction open, then marks it `sent` or
  `failed`. Two senders can't take the same row
  (`FOR UPDATE SKIP LOCKED`); a sender that dies leaves it `sending` and
  it is picked up again after two minutes. So a message is sent at least
  once and very rarely twice, never lost. Delivery reports from Meta
  (`delivered`, `read`, `failed`) arrive on the same webhook and only
  ever move a message forward.
- **The 24-hour window.** WhatsApp delivers free text only within 24
  hours of the person's last message. The inbox refuses a reply outside
  it, with the reason, instead of queuing something that will bounce.
  Writing first (reminders) needs approved templates; `send_template`
  exists for that and nothing uses it yet.
- **Test mode.** Without `WHATSAPP_TOKEN`, everything above still runs
  except the call to Meta: messages are stored, shown in the inbox and
  marked sent. `ncrm-admin whatsapp say <studio> <number> "<text>"` plays
  the part of a parent writing in, so the bot and the inbox can be tried
  without a Meta account. Test mode logs that a message was not sent, not
  what it said or to whom.

### The bot

Each studio chooses a mode (`organizations.bot_mode`): `menu` (default),
`ai`, or `off`.

- It **only reads**. It can't take a payment, mark attendance or change
  a record.
- **Who is asking decides what they hear.** The sender's number is
  matched to a contact *in that studio*; the bot reads that contact's own
  students (classes, what they owe, class credits) and nothing else. A
  number the studio doesn't know gets the public timetable only.
- **Anything it doesn't understand goes to a person**: the conversation
  is flagged "needs you" in the inbox and the bot stays quiet there until
  staff hand it back. When staff reply, the bot also steps out of that
  conversation for 12 hours.
- **AI mode** sends the provider: the person's recent messages in that
  conversation, and the same facts the menu would show them (their
  students' names, classes, fees, credits, and the timetable). It gets no
  tools and no other data. If the call fails, the menu answers. The
  model's reply is capped in length and sent as plain text. A studio's
  owner sees this spelled out before choosing AI mode.

## Background jobs

`ncrm-worker` wakes every `WORKER_INTERVAL_SECS` (default 300) and runs
`ncrm_core::jobs::housekeeping`:

1. `auth::cleanup`: delete sign-in codes older than a day, and sessions
   that expired or were signed out more than a week ago.
2. For every studio, inside that studio's own `TenantTx`: make sure the
   last week's class meetings exist (so an unmarked class is listed even
   if nobody opened the dashboard) and this month's fees are created.

It also checks every 20 seconds for WhatsApp messages still waiting to
go out (`jobs::send_messages`) and sends them. The API sends a message
the moment it is written; the worker is the safety net and does the
retries.

Every job only does what a page load would also do, so running a pass
twice, or while people are using the dashboard, changes nothing. One
studio failing is logged and doesn't stop the others. The worker stops
cleanly on Ctrl+C or SIGTERM.
Jobs and AI bot replies pause automatically when a studio's trial ends or subscription becomes `past_due`/`cancelled`, while transactional `TenantTx` advisory locks enforce `PLAN_CATALOG` branch/student quotas and tier features (`402 payment_required` on excess mutations, keeping reads and `/billing/*` open). Worker ticks (`studio_upkeep`, `fee-reminders`, `morning-summary`), webhook delivery (`FOR UPDATE SKIP LOCKED`), and `platform.rate_limits` fixed windows are PostgreSQL-synchronized across multiple API/worker processes, and failed deliveries surface on `/studio` and `/inbox`.

## Deployment

One server: nginx on the host, and Postgres, the API, the worker and the
dashboard in Docker (`deploy/`). nginx is the only public listener; the
dashboard is published on 127.0.0.1 only and the API not at all.
When running behind an upstream TLS terminator (Agent37 Public Port or a
Cloudflare Tunnel), layer `deploy/docker-compose.edge.yml` on top of
`deploy/docker-compose.yml` (`deploy/agent37-deploy.sh` automates this): a
containerized nginx (`deploy/nginx-edge.conf`) listens on port `80` (mapped to
`EDGE_PORT`, default `8088`, overwriting `X-Real-IP` with `$remote_addr`) and
on internal-only port `8888` (unreachable from host ports, accepting
`CF-Connecting-IP` exclusively from the `--profile tunnel` `cloudflared` sidecar).
`docs/DEPLOY.md` has the steps, and says plainly what has not been tried
on a real server yet.

## Testing

- `#[sqlx::test]` gives every Rust test its own fresh database with all
  migrations applied, so tests are independent and run in parallel.
- `ncrm-core/tests/`: rules directly (isolation between studios, sign-in
  abuse cases, team and student rules in `people.rs`, classes, plans,
  enrollments and credits in `classes.rs`, including races between two
  transactions; `import.rs` reads a deliberately messy Excel sheet, a zip
  bomb, far-apart cells, row limits, and the template we hand out).
- `ncrm-api/tests/`: the real router in memory, with a `Capture` code
  sender; `security_api.rs` attacks each protection; `people_api.rs` runs
  students and team through each role, bad input and another studio;
  `classes_api.rs` does the same for classes, prices and credits;
  `import_api.rs` covers the upload routes' types, sizes and roles.
- `web/src/lib/security.test.ts` (Vitest): redirects, gateway paths,
  header filtering, CSP, and the phone/age/date formatting helpers.
- The Rust suite also passes as a non-superuser database owner, which is
  how a managed Postgres behaves.
- Before a milestone ships, the full stack (Postgres, API, production
  dashboard build) is run together and exercised through the dashboard's
  `/api` gateway, including the attacks above.
- CI runs format, lint, tests, builds and dependency audits for both the
  Rust workspace and the dashboard.
