-- =============================================================================
-- Migration: Rollback event store tables
-- Phase 6 / Task 32 (down)
-- =============================================================================

DROP VIEW IF EXISTS scheduler_dead_letters;
DROP TABLE IF EXISTS scheduler_execution_log;
DROP TABLE IF EXISTS scheduler_dedup_keys;
DROP TABLE IF EXISTS scheduler_events;
