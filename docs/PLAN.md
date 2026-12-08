# ncrm build plan

A studio management system with WhatsApp built in: CRM, attendance for
students and teachers, reminders, and integrations. First customer is a
dance studio with 3 branches; the product is built for any class-based
business.

Stack: Rust (Axum, SQLx, Tokio), PostgreSQL with row-level security, jobs in
Postgres, Next.js dashboard, WhatsApp Cloud API, Razorpay.

## 0. Groundwork

- [x] Cargo workspace: `ncrm-core`, `ncrm-api`, `ncrm-worker`
- [x] Organizations, branches, staff, audit log
- [x] Row-level security with a restricted app role
- [x] Isolation tests against real Postgres
- [x] Phone number normalization
- [x] API health endpoint, worker stub
- [x] CI: format, lint, test
- [x] Staff sign-in with a one-time code (code delivery logs to the console until WhatsApp is wired)
- [x] Role checks (owner, manager, front desk, instructor)
- [x] First studio-scoped endpoints: `/branches` list and create, with audit
- [x] Architecture docs and engineering notes (`docs/ARCHITECTURE.md`, `docs/NOTES.md`)
- [x] Browser-facing API protections: origin check, per-IP limits, `__Host-` cookie, no-store, body limit, timeout
- [x] Next.js dashboard: sign-in, studio picker, app shell, home, branches, Daylight/Emerald themes
- [x] Dashboard security: nonce CSP, security headers, same-origin `/api` gateway, safe redirects
- [x] CI: dashboard lint, typecheck, tests, build; `cargo audit` and `pnpm audit`
- [ ] Meta business verification started (owner task)

## 1. Core records

- [x] Students with contacts (parents, guardians or themselves); one contact per number, shared by siblings
- [x] Team management: hire, change role, phone or branch, deactivate; owner safeguards
- [x] Students and team screens: list, search, add, profile, edit; navigation by role; home counts
- [x] Rooms per branch; classes with weekly schedules; no double-booked rooms or teachers
- [x] Plans: monthly fee, class pack, drop-in
- [x] Enrollments with capacity, and the append-only credit ledger for packs
- [x] Instructors see their own classes' students, not the whole list
- [x] Dashboard: timetable, add and edit classes, prices, rosters, student classes and credits, rooms
- [x] Rename a contact; merge two contacts that turn out to be one person
- [x] Excel and CSV import with a preview, duplicate detection by name and phone, and safe re-import
- [x] `students.joined_on` set from the studio's date; join dates and class starts can be backdated, marked with a pill
- [x] Import: a Class column that also puts each student in that class

## 2. Attendance and bookings

- [x] Sessions from class schedules, created on demand for today and the past; cancel with a reason and bring back
- [x] Members are expected automatically; drop-ins are added per class and use a credit
- [x] Student attendance (present, late, absent, excused) and teacher check-in with substitutes
- [x] Credits spent when someone comes, returned when the mark changes, owed when there are none
- [x] Alerts: class over and not marked, three absences in a row (on the Today page and home)
- [x] Reschedule one meeting to another time or room; a one-off extra class
- [x] Booking a place in a future class (needs sessions ahead of time), capacity for drop-ins, waitlists
- [x] Students on a break: skip them in the roster between two dates

## 3. WhatsApp

- [x] WhatsApp Cloud API client; sign-in codes over WhatsApp (`CODE_SENDER=whatsapp`), tested against a stand-in, not yet against Meta
- [x] Webhook receiver (signature-checked) with duplicate-event protection; tested against a stand-in, not yet against Meta
- [x] Outbox (the `messages` table), sending from the API and the worker, delivery status
- [x] One WhatsApp number per studio, set by the operator (`ncrm-admin whatsapp set`); test mode and `ncrm-admin whatsapp say` when Meta isn't connected
- [x] Identify sender by number (answers cover all of that contact's students)
- [x] "Which child?" follow-up for a parent with several students (today the answer lists each)
- [x] Bot, fixed menu: this week's classes, fees due, classes left, can't come (handed to staff), talk to the team; strangers get the timetable only
- [x] Bot, AI mode (`AI_API_KEY`), falling back to the menu; read-only
- [x] Bot: book a class; record an absence itself instead of handing it to staff
- [x] Teachers: mark attendance, report leave
- [x] Shared inbox with staff takeover and hand-back; bot mode setting (menu, AI, off)
- [x] Photos, voice notes and documents in the inbox (today: a line saying one was sent)
- [x] Starting a conversation from the dashboard (needs approved templates)
- [x] AI provider switch, including a studio's own key (today: one server-wide Anthropic key)

## 4. Fees and reminders

- [x] Charges and payments in paise; payments settle the oldest dues first, extra is kept as advance
- [x] Monthly fees created on demand once the studio switches them on; packs become charges when sold
- [x] Receipts with gapless numbers per studio, printable; dues list; the day's payments by method
- [x] Cancelling a charge or payment: owners and managers only, with a reason, nothing deleted
- [x] Discounts and part waivers on a charge (today: cancel it and add a new one)
- [x] Earlier months for a studio that joins mid-year (today: added by hand as "old balance")
- [x] Razorpay payment links and automatic matching (needs the studio's keys)
- [x] Send the receipt on WhatsApp (after phase 3)
- [x] Reminder schedules with escalation and fallback
- [x] Message wallet metering per studio

## 5. Analytics

- [x] Report endpoints: attendance by day, joined and left by month, dues by age, collection by day, a class's last meetings
- [x] Owner home dashboard with graphs; graphs on Today, Fees, class and student pages
- [x] Dashboard overhaul (docs/UI_PLAN.md): solid surfaces, type scale, sidebar, loading skeletons, page transitions
- [x] UI audit (docs/UI_AUDIT.md): every screen at three widths, both themes, each role; 19 problems fixed; checks in scripts/ui-audit/
- [x] Daily rollup tables (not needed until a studio is large; reports read live tables)
- [x] A Reports page with date ranges and export
- [x] Morning summary on WhatsApp

## 6. Pilot

- [ ] Run the 3-branch studio on it
- [ ] Measure message cost, AI cost and support time per branch

## 7. Product launch

- [x] Self-serve signup and Meta embedded signup
- [x] Subscription billing
- [x] Lead capture: Instagram, Meta lead ads, forms
- [x] Sheets sync, accounting export, public API and webhooks
- [x] Deployment files (`deploy/`): Docker images, compose, nginx config with TLS and `X-Real-IP`; API not published, dashboard on 127.0.0.1. Not yet run on a real server
- [x] Move rate-limit counters to Postgres if we run more than one API process
- [x] Worker: cleanup of old sign-in codes and sessions; per-studio upkeep (class meetings for the week, the month's fees)
- [x] A command to create a studio and its first owner on a server (until self-serve signup)
- [x] Verifiable parental consent for students under 18 (DPDP Rules 2025, Rule 10; applies from 13 May 2027). Ask a lawyer whether any exemption covers studios
- [x] Erase a person on request: audited owner-role job, not a dashboard button
- [x] Optimistic locking (version column) if two people editing one record becomes a real problem
- [x] Events, make-up credits, progress tracking

## 8. Launch readiness (code complete; host pilot pending)

- [x] Public trust/legal pages (`/privacy`, `/terms`, `/refunds`), public inquiry form (`/inquire/[slug]` with honeypot), and fixed default AI model (`claude-haiku-4-5`)
- [x] Self-serve signup pilot gate (`ALLOW_SELF_SERVE_SIGNUP`), `/healthz`, and backup/restore drill scripts (`deploy/backup.sh`, `deploy/restore-drill.sh`)
- [x] Live Meta Embedded Signup OAuth exchange, per-studio WABA token encryption, and async Graph leadgen hydration
- [x] Live Razorpay SaaS checkout, idempotent billing webhooks, printable GST invoices (`/studio/invoices/[id]`), and paid message wallet top-up packs
- [x] Plan branch/student quota locks, feature tier gating, expired-trial/past-due `402` write guard, worker/bot pause, expiry banner, and dismissible onboarding checklist
- [x] Postgres distributed rate-limit verification, multi-worker advisory locks (`studio_upkeep`, `fee-reminders`), failed webhook retry UI, and `/inbox?filter=undelivered`
- [ ] **Remove temporary test credentials & `ENABLE_TEMP_TEST_ACCOUNT` (`docs/TEMP_TEST_CREDENTIALS.md`) before production cutover**
- [ ] Host cutover on production VPS (Docker Compose, TLS/nginx, live Meta/Razorpay/Anthropic keys, and restore drill execution)

## 9. Nrityoddha Academy CRM & Omnichannel Suite

- [x] **Phase A — Lead Schema, Intake Extensions, 5k Bulk Import & Unlimited Exports:** 7-stage `studio_leads` (`new`, `qualified`, `trial_booked`, `trial_attended`, `follow_up`, `converted`, `lost`), custom academy fields (`opportunity_name`, `email`, `expected_revenue_paise`, `priority`, `society`, `source_tag`, `trial_session_id`), email-to-lead webhook (`/webhooks/email-inbound`) with RFC `Message-ID` dedup, WhatsApp auto-lead capture, `/public/leads/{slug}` branch/style metadata on `/inquire/[slug]`, 5,000-row lead import (`/leads/import`), extended student import (`Email`, `Society`, `Opening balance`, `Pack credits`), fixed Attendance Sheets feed, and unlimited CSV/XLSX exports (`/leads/export`, `/reports/export.xlsx`)
- [x] **Phase B — 7-Stage Visual Kanban Pipeline, Trial Booking & Pipeline Analytics:** `PATCH /leads/{id}`, `POST /leads/{id}/trial` (capacity-locked `batches -> sessions -> studio_leads`), `GET /leads/trial-sessions`, `PUT /sessions/{id}/trials/{lead_id}` (attendance auto-advance `trial_booked -> trial_attended`), `GET /leads/analytics` (`ViewFinancials`-gated pipeline revenue), left-to-right 7-column `/leads` Kanban board (`Kanban | List | Analytics`), hover/focus stage help, inline quick-add, trial booking modal, edit & atomic convert modals, and `TrialProspectsPanel` on `/attendance/[id]`
- [x] **Phase C — Operational Dashboards & Reports (Teacher Attendance, Red/Green Student Fees, Month-Wise Fee Recovery):** Added `migrations/0022_staff_leaves_delete.sql`, `GET /attendance/teachers` (+ CSV/XLSX export) & `/attendance/teachers/leaves` CRUD (`Instructor` self-scoped vs owner/front-desk full), `GET /fees/overview` (+ CSV/XLSX export) unifying student balances + Red `Pending`/`Overdue` vs Green `Paid` status indicators + `YYYY-MM` recovery tracking, `GET /reports/summary` & `GET /reports/monthly-rollup` with branch filtering, responsive grid UI tables (`/attendance/teachers`, `/fees`, `/reports`), and verification via `verify-phase.sh` + Playwright (`audit.py` clean on `/fees` tap targets + `flows.py` 16/16).
- [x] **Phase D — AI Chatbot Fee/Trial Knowledge, Saved Quick-Reply Templates & Chatbox Popover:** Added `migrations/0023_quick_replies_and_media.sql`, public plan/branch/inquiry-link knowledge in `bot::Facts` (strictly keeping student PII locked from unknown contacts), saved quick-reply templates CRUD (`/inbox/quick-replies*`) + variable substitution helper, raw outbound media uploads (`POST /inbox/{id}/media`), student/lead communication logs (`/students/{id}/messages`, `/leads/{id}/messages`), persistent top-right `ChatboxPopover`, `#messages` student tab, and leads Messages drawer. Verified via `verify-phase.sh` (Vitest 85/85 + workspace Cargo tests + ESLint/TSC/Next build) and Playwright (`audit.py` + `flows.py` 17/17).
- [x] **Phase E — Two-Way Instagram DM Omnichannel Sync & IG Bot:** Added `migrations/0024_omnichannel_instagram.sql` (nullable `phone`, `channel` identity constraints, `lead_id`, `studio_leads.ig_user_id`, protected IG credentials), `ncrm_core::instagram` webhook parser (`is_echo` filter) + Meta Graph Send DM client, `GET/POST /webhooks/instagram` with HMAC verification & auto-lead capture, `POST /inbox/{id}/link-contact`, omnichannel inbox/chatbox filtering & `@handle` UI support, and `ncrm-admin instagram` CLI. Verified via `verify-phase.sh` (Vitest 86/86 + workspace Cargo tests including `instagram`/`instagram_inbox` + ESLint/TSC/Next build) and Playwright (`flows.py` 18/18).
- [x] **Phase F — Cloud Telephony, Bulk Outbound Calling Campaigns, Inbound Pop-Ups & WhatsApp Calling Hooks:** Added `migrations/0025_telephony_and_calling.sql` (`do_not_call` flags, `telephony_configs` with AES-256-GCM credentials, `call_campaigns`, `call_campaign_items`, and `call_logs` with studio RLS), `ncrm_core::telephony` click-to-call dialer (`TestMode`, Twilio, Exotel, Ozonetel), DND & role-gated 5,000-lead bulk campaign builder/worker (`FOR UPDATE SKIP LOCKED` + calling-hours window), HMAC-verified PSTN callbacks (`/webhooks/telephony/{provider}`) and WhatsApp Business Calling `field: "calls"` webhook parsing (`whatsapp::WebhookEvent::Call`), `ncrm-admin call ring` simulator, global `CallPopupBanner`, contextual `ClickToCallButton` across Leads/Kanban/Students/Inbox, `/calls` campaign & disposition workspace, and `/studio` telephony provider settings. Verified via `verify-phase.sh` (Vitest 88/88 + full Cargo workspace tests including `telephony`, `telephony_api`, and `tenant_isolation` + Clippy `-D warnings` + ESLint/TSC/Next build) and Playwright (`flows.py` 19/19, `audit.py` 0 new issues).
