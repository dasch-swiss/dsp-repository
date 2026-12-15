-- The bridge's history: one row per event. A row with `event_key` is opened when its event starts
-- and closed by that key when it ends; every other row is written finished.
CREATE TABLE events (
    id INTEGER PRIMARY KEY,
    event_key TEXT UNIQUE,
    at TEXT NOT NULL,
    ended_at TEXT,
    kind TEXT NOT NULL CHECK (
        kind IN ('refresh', 'refresh_refused', 'withdrawn', 'removal_failed', 'nightly_run', 'override')
    ),
    "trigger" TEXT CHECK ("trigger" IN ('nightly', 'page', 'operator')),
    project TEXT,
    server TEXT,
    outcome TEXT CHECK (outcome IN ('unchanged', 'refreshed', 'refused', 'failed', 'interrupted')),
    reason TEXT,
    duration_ms INTEGER,
    dump_bytes INTEGER,
    unpacked_bytes INTEGER,
    snapshot_bytes INTEGER,
    media_bytes INTEGER,
    account_id TEXT,
    detail TEXT
) STRICT;

CREATE INDEX events_at ON events (at);

CREATE INDEX events_project_at ON events (project, at);
