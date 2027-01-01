CREATE TABLE events_new (
    id INTEGER PRIMARY KEY,
    event_key TEXT UNIQUE,
    at TEXT NOT NULL,
    ended_at TEXT,
    kind TEXT NOT NULL CHECK (
        kind IN ('refresh', 'refresh_refused', 'withdrawn', 'removal_failed', 'nightly_run', 'override')
    ),
    "trigger" TEXT CHECK ("trigger" IN ('nightly', 'start', 'page', 'operator')),
    project TEXT,
    server TEXT,
    outcome TEXT CHECK (outcome IN ('unchanged', 'refreshed', 'empty', 'refused', 'failed', 'interrupted')),
    reason TEXT,
    duration_ms INTEGER,
    dump_bytes INTEGER,
    unpacked_bytes INTEGER,
    snapshot_bytes INTEGER,
    media_bytes INTEGER,
    account_id TEXT,
    detail TEXT
) STRICT;

INSERT INTO events_new (
    id, event_key, at, ended_at, kind, "trigger", project, server, outcome, reason, duration_ms, dump_bytes,
    unpacked_bytes, snapshot_bytes, media_bytes, account_id, detail
)
SELECT
    id, event_key, at, ended_at, kind, "trigger", project, server, outcome, reason, duration_ms, dump_bytes,
    unpacked_bytes, snapshot_bytes, media_bytes, account_id, detail
FROM events;

DROP TABLE events;

ALTER TABLE events_new RENAME TO events;

CREATE INDEX events_at ON events (at);

CREATE INDEX events_project_at ON events (project, at);

CREATE TABLE left_out (
    project TEXT PRIMARY KEY,
    generation TEXT NOT NULL,
    resource_count INTEGER NOT NULL,
    value_count INTEGER NOT NULL
) STRICT;
