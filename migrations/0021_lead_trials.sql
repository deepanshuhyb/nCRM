-- Phase B (Nrityoddha CRM): trial session attendance outcome tracking and
-- lookup index on studio_leads.trial_session_id.

ALTER TABLE studio_leads
    ADD COLUMN trial_outcome text
        CHECK (trial_outcome IS NULL OR trial_outcome IN ('pending', 'attended', 'no_show'));

CREATE INDEX studio_leads_trial_session_idx
    ON studio_leads (org_id, trial_session_id)
    WHERE trial_session_id IS NOT NULL;
