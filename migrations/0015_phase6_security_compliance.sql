-- Phase 6: multi-instance Postgres rate limiting, DPDP verifiable parental
-- consent for minors, optimistic locking version columns, audited owner-role
-- erasure jobs, events & workshops, make-up credits, and student progress tracking.
--
-- Follows the checklist in docs/TENANCY.md.

-- ---------------------------------------------------------------------------
-- Shared platform rate-limit counters (cross-process safe).
-- ---------------------------------------------------------------------------
CREATE TABLE platform.rate_limits (
    bucket            text NOT NULL,
    client_key        text NOT NULL,
    window_started_at timestamptz NOT NULL DEFAULT now(),
    hits              integer NOT NULL CHECK (hits > 0),
    PRIMARY KEY (bucket, client_key)
);

ALTER TABLE platform.rate_limits ENABLE ROW LEVEL SECURITY;

-- ---------------------------------------------------------------------------
-- Optimistic locking + DPDP parental consent + erasure fields on students/batches.
-- ---------------------------------------------------------------------------
ALTER TABLE students
    ADD COLUMN version integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    ADD COLUMN parental_consent_status text NOT NULL DEFAULT 'not_required'
        CHECK (parental_consent_status IN ('not_required', 'pending', 'verified', 'withdrawn')),
    ADD COLUMN parental_consent_at timestamptz,
    ADD COLUMN parental_consent_contact_id uuid,
    ADD COLUMN erased_at timestamptz;

ALTER TABLE batches
    ADD COLUMN version integer NOT NULL DEFAULT 1 CHECK (version >= 1);

GRANT DELETE ON contacts TO ncrm_app;
GRANT DELETE ON conversations TO ncrm_app;
GRANT UPDATE (message_id) ON fee_reminder_logs TO ncrm_app;
GRANT UPDATE (message_id) ON wallet_entries TO ncrm_app;

-- ---------------------------------------------------------------------------
-- parental_consents: DPDP Rule 10 verifiable guardian consent log.
-- ---------------------------------------------------------------------------
CREATE TABLE parental_consents (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id              uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    student_id          uuid NOT NULL,
    guardian_contact_id uuid,
    method              text NOT NULL CHECK (method IN ('whatsapp_otp', 'signed_form', 'verified_guardian')),
    status              text NOT NULL CHECK (status IN ('pending', 'verified', 'withdrawn')),
    proof_note          text CHECK (proof_note IS NULL OR length(btrim(proof_note)) BETWEEN 1 AND 200),
    recorded_by         uuid NOT NULL,
    created_at          timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id),
    FOREIGN KEY (org_id, guardian_contact_id) REFERENCES contacts (org_id, id),
    FOREIGN KEY (org_id, recorded_by) REFERENCES staff (org_id, id)
);

CREATE INDEX parental_consents_student_idx ON parental_consents (org_id, student_id, created_at DESC);

ALTER TABLE parental_consents ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON parental_consents
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT ON parental_consents TO ncrm_app;
GRANT UPDATE (guardian_contact_id) ON parental_consents TO ncrm_app;

-- ---------------------------------------------------------------------------
-- erasure_jobs: owner-only audited person erasure record.
-- ---------------------------------------------------------------------------
CREATE TABLE erasure_jobs (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    student_id       uuid NOT NULL,
    requested_by     uuid NOT NULL,
    reason           text NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 200),
    status           text NOT NULL DEFAULT 'completed' CHECK (status IN ('completed')),
    contacts_removed integer NOT NULL DEFAULT 0,
    executed_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id),
    FOREIGN KEY (org_id, requested_by) REFERENCES staff (org_id, id)
);

ALTER TABLE erasure_jobs ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON erasure_jobs
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT ON erasure_jobs TO ncrm_app;

-- ---------------------------------------------------------------------------
-- Make-up credits tied idempotently to excused attendance rows.
-- ---------------------------------------------------------------------------
ALTER TABLE credit_lots
    ADD COLUMN source_attendance_id uuid,
    ADD COLUMN is_makeup boolean NOT NULL DEFAULT false,
    ADD FOREIGN KEY (org_id, source_attendance_id) REFERENCES attendance (org_id, id);

CREATE UNIQUE INDEX credit_lots_makeup_att_idx
    ON credit_lots (org_id, source_attendance_id)
    WHERE source_attendance_id IS NOT NULL;

-- ---------------------------------------------------------------------------
-- studio_events & event_registrations: workshops, recitals & showcase events.
-- ---------------------------------------------------------------------------
CREATE TABLE studio_events (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    title       text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 120),
    description text CHECK (description IS NULL OR length(btrim(description)) BETWEEN 1 AND 500),
    branch_id   uuid NOT NULL,
    event_date  date NOT NULL,
    starts_at   time NOT NULL,
    ends_at     time NOT NULL,
    capacity    integer CHECK (capacity IS NULL OR capacity BETWEEN 1 AND 5000),
    fee_paise   bigint NOT NULL DEFAULT 0 CHECK (fee_paise BETWEEN 0 AND 100000000),
    active      boolean NOT NULL DEFAULT true,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK (ends_at > starts_at),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, branch_id) REFERENCES branches (org_id, id)
);

CREATE INDEX studio_events_date_idx ON studio_events (org_id, event_date);

ALTER TABLE studio_events ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON studio_events
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON studio_events TO ncrm_app;

CREATE TABLE event_registrations (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    event_id   uuid NOT NULL,
    student_id uuid NOT NULL,
    status     text NOT NULL DEFAULT 'registered' CHECK (status IN ('registered', 'attended', 'cancelled')),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    UNIQUE (org_id, event_id, student_id),
    FOREIGN KEY (org_id, event_id) REFERENCES studio_events (org_id, id),
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id)
);

ALTER TABLE event_registrations ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON event_registrations
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE ON event_registrations TO ncrm_app;

-- ---------------------------------------------------------------------------
-- student_progress: skill milestones and evaluations by teachers/staff.
-- ---------------------------------------------------------------------------
CREATE TABLE student_progress (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    student_id  uuid NOT NULL,
    batch_id    uuid,
    recorded_by uuid NOT NULL,
    skill       text NOT NULL CHECK (length(btrim(skill)) BETWEEN 1 AND 120),
    level       text NOT NULL CHECK (level IN ('emerging', 'developing', 'proficient', 'performance_ready')),
    notes       text CHECK (notes IS NULL OR length(btrim(notes)) BETWEEN 1 AND 500),
    recorded_on date NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id),
    FOREIGN KEY (org_id, batch_id) REFERENCES batches (org_id, id),
    FOREIGN KEY (org_id, recorded_by) REFERENCES staff (org_id, id)
);

CREATE INDEX student_progress_student_idx ON student_progress (org_id, student_id, recorded_on DESC);

ALTER TABLE student_progress ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON student_progress
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT ON student_progress TO ncrm_app;
