-- Migration 0002: NULL for every round recorded before this column existed.
-- What it holds and why: docs/src/editor/persistence.md#schema.
ALTER TABLE review_rounds ADD COLUMN submitted_payload TEXT;
