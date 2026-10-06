-- =============================================================================
-- Migration 002: Add Americano domain reference columns
-- Adds meeting_id, invitation_id, transaction_id to scheduler_events
-- =============================================================================

ALTER TABLE scheduler_events ADD COLUMN IF NOT EXISTS meeting_id      UUID;
ALTER TABLE scheduler_events ADD COLUMN IF NOT EXISTS invitation_id   UUID;
ALTER TABLE scheduler_events ADD COLUMN IF NOT EXISTS transaction_id  UUID;

-- Index: meeting-scoped queries
CREATE INDEX IF NOT EXISTS idx_scheduler_events_meeting
    ON scheduler_events (meeting_id)
    WHERE meeting_id IS NOT NULL;

-- Index: invitation-scoped queries
CREATE INDEX IF NOT EXISTS idx_scheduler_events_invitation
    ON scheduler_events (invitation_id)
    WHERE invitation_id IS NOT NULL;

-- Update dead-letter convenience view to include new columns
-- Must DROP first because CREATE OR REPLACE cannot add/rename columns
DROP VIEW IF EXISTS scheduler_dead_letters;
CREATE OR REPLACE VIEW scheduler_dead_letters AS
SELECT
    id,
    event_id,
    event_type,
    source_service,
    correlation_id,
    user_id,
    subscription_id,
    payment_id,
    meeting_id,
    invitation_id,
    transaction_id,
    payload,
    attempt_count,
    last_error,
    created_at,
    failed_at,
    dead_letter_at
FROM scheduler_events
WHERE status = 'dead_letter'
ORDER BY dead_letter_at DESC;
