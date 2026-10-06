-- =============================================================================
-- Migration: Create scheduler event store tables
-- Phase 6 / Task 32
-- =============================================================================

-- scheduler_events — main event store table
-- Stores all incoming events from backend with execution lifecycle tracking.
CREATE TABLE IF NOT EXISTS scheduler_events (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    event_id        UUID        NOT NULL UNIQUE,   -- dedup key from EventEnvelope
    event_type      VARCHAR(128) NOT NULL,
    event_version   INTEGER     NOT NULL DEFAULT 1,
    source_service  VARCHAR(64) NOT NULL,
    occurred_at     TIMESTAMPTZ NOT NULL,
    correlation_id  UUID        NOT NULL,
    causation_id    UUID,

    -- domain references (nullable — not all events have all)
    user_id         UUID,
    subscription_id UUID,
    payment_id      UUID,

    -- payload
    payload         JSONB       NOT NULL DEFAULT '{}',

    -- scheduling
    execute_at      TIMESTAMPTZ,

    -- execution status (pending | dispatched | completed | failed | dead_letter)
    status          VARCHAR(32) NOT NULL DEFAULT 'pending',

    -- retry lifecycle
    attempt_count   INTEGER     NOT NULL DEFAULT 0,
    next_retry_at   TIMESTAMPTZ,
    last_error      TEXT,

    -- timestamps
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    dispatched_at   TIMESTAMPTZ,
    completed_at    TIMESTAMPTZ,
    failed_at       TIMESTAMPTZ,
    dead_letter_at  TIMESTAMPTZ
);

-- Index: fetch ready events (status=pending, ordered by execute_at)
CREATE INDEX IF NOT EXISTS idx_scheduler_events_ready
    ON scheduler_events (status, execute_at)
    WHERE status = 'pending';

-- Index: fetch retryable events
CREATE INDEX IF NOT EXISTS idx_scheduler_events_retryable
    ON scheduler_events (status, next_retry_at)
    WHERE status = 'pending' AND next_retry_at IS NOT NULL;

-- Index: correlation chain lookup
CREATE INDEX IF NOT EXISTS idx_scheduler_events_correlation
    ON scheduler_events (correlation_id);

-- Index: user-scoped queries
CREATE INDEX IF NOT EXISTS idx_scheduler_events_user
    ON scheduler_events (user_id)
    WHERE user_id IS NOT NULL;

-- Index: event type queries
CREATE INDEX IF NOT EXISTS idx_scheduler_events_type
    ON scheduler_events (event_type);

-- Index: status aggregation queries (for metrics/health)
CREATE INDEX IF NOT EXISTS idx_scheduler_events_status
    ON scheduler_events (status);


-- =============================================================================
-- Deduplication table
-- =============================================================================

-- scheduler_dedup_keys — tracks seen event_ids for idempotency (§8)
CREATE TABLE IF NOT EXISTS scheduler_dedup_keys (
    event_id    UUID        PRIMARY KEY,
    seen_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Index: for TTL-based purge
CREATE INDEX IF NOT EXISTS idx_scheduler_dedup_keys_seen_at
    ON scheduler_dedup_keys (seen_at);


-- =============================================================================
-- Execution log — append-only audit trail of all status transitions
-- =============================================================================

CREATE TABLE IF NOT EXISTS scheduler_execution_log (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    event_id        UUID        NOT NULL REFERENCES scheduler_events(event_id),
    from_status     VARCHAR(32) NOT NULL,
    to_status       VARCHAR(32) NOT NULL,
    attempt         INTEGER     NOT NULL DEFAULT 0,
    error_message   TEXT,
    worker_id       VARCHAR(128),
    correlation_id  UUID,
    transition_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_scheduler_execution_log_event
    ON scheduler_execution_log (event_id);

CREATE INDEX IF NOT EXISTS idx_scheduler_execution_log_time
    ON scheduler_execution_log (transition_at);


-- =============================================================================
-- Dead letter storage — preserved for investigation and replay
-- =============================================================================

-- Dead-letter events are kept in scheduler_events with status='dead_letter'.
-- This view provides a convenience projection for operational queries.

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
    payload,
    attempt_count,
    last_error,
    created_at,
    failed_at,
    dead_letter_at
FROM scheduler_events
WHERE status = 'dead_letter'
ORDER BY dead_letter_at DESC;
