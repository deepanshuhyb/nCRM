-- Phase 2: One-off extra & rescheduled sessions, future bookings/waitlists,
-- drop-in capacity caps, and scheduled student breaks.
--
-- Follows the checklist in docs/TENANCY.md.

ALTER TABLE batches
    ADD COLUMN drop_in_capacity integer
    CHECK (drop_in_capacity IS NULL OR drop_in_capacity BETWEEN 0 AND 500);

ALTER TABLE sessions
    ADD COLUMN room_id uuid,
    ADD COLUMN manual boolean NOT NULL DEFAULT false,
    ADD COLUMN origin_date date,
    ADD COLUMN origin_starts_at time;

ALTER TABLE sessions
    ADD CONSTRAINT sessions_room_fkey
    FOREIGN KEY (org_id, room_id) REFERENCES rooms (org_id, id);

ALTER TABLE sessions
    ADD CONSTRAINT sessions_origin_pair
    CHECK ((origin_date IS NULL) = (origin_starts_at IS NULL));

UPDATE sessions s
   SET room_id = b.room_id
  FROM batches b
 WHERE s.org_id = b.org_id AND s.batch_id = b.id;

CREATE UNIQUE INDEX sessions_origin_uniq
    ON sessions (org_id, batch_id, origin_date, origin_starts_at)
    WHERE origin_date IS NOT NULL;

CREATE INDEX sessions_manual_idx
    ON sessions (org_id, on_date)
    WHERE manual AND status = 'scheduled';

-- ---------------------------------------------------------------------------
-- session_bookings: future spots & waitlists for drop-ins / extra sessions.
-- ---------------------------------------------------------------------------
CREATE TYPE booking_status AS ENUM ('booked', 'waitlisted', 'cancelled');

CREATE TABLE session_bookings (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    session_id    uuid NOT NULL,
    student_id    uuid NOT NULL,
    status        booking_status NOT NULL,
    created_by    uuid,
    booked_at     timestamptz NOT NULL DEFAULT now(),
    cancelled_at  timestamptz,
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, session_id) REFERENCES sessions (org_id, id) ON DELETE CASCADE,
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id),
    FOREIGN KEY (org_id, created_by) REFERENCES staff (org_id, id)
);

CREATE UNIQUE INDEX session_bookings_active_uniq
    ON session_bookings (org_id, session_id, student_id)
    WHERE status <> 'cancelled';

CREATE INDEX session_bookings_queue_idx
    ON session_bookings (org_id, session_id, status, booked_at, id);

CREATE INDEX session_bookings_student_idx
    ON session_bookings (org_id, student_id, status);

ALTER TABLE session_bookings ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON session_bookings
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE, DELETE ON session_bookings TO ncrm_app;

-- ---------------------------------------------------------------------------
-- student_breaks: scheduled date ranges when a student is away.
-- ---------------------------------------------------------------------------
CREATE TABLE student_breaks (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    student_id  uuid NOT NULL,
    starts_on   date NOT NULL,
    ends_on     date NOT NULL,
    reason      text CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 200),
    created_by  uuid,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK (ends_on >= starts_on),
    UNIQUE (org_id, id),
    FOREIGN KEY (org_id, student_id) REFERENCES students (org_id, id),
    FOREIGN KEY (org_id, created_by) REFERENCES staff (org_id, id)
);

CREATE INDEX student_breaks_student_idx
    ON student_breaks (org_id, student_id, starts_on, ends_on);

ALTER TABLE student_breaks ENABLE ROW LEVEL SECURITY;

CREATE POLICY tenant_isolation ON student_breaks
    FOR ALL TO ncrm_app
    USING (org_id = app_current_org())
    WITH CHECK (org_id = app_current_org());

GRANT SELECT, INSERT, UPDATE, DELETE ON student_breaks TO ncrm_app;
