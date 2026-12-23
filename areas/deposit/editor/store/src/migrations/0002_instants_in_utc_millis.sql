CREATE TABLE instants (old TEXT NOT NULL PRIMARY KEY, new TEXT NOT NULL) STRICT;

INSERT INTO instants (old, new)
SELECT old, CASE WHEN strftime('%Y-%m-%d %H:%M:%S', substr(old, 1, 19), '+0 days') = replace(substr(old, 1, 19), 'T', ' ') THEN
    strftime(
        '%Y-%m-%dT%H:%M:%fZ',
        CASE
            WHEN old GLOB '*.[0-9][0-9][0-9]*'
            THEN substr(old, 1, 23) || ltrim(substr(old, 24), '0123456789')
            ELSE old
        END
    )
END
FROM (
    SELECT created_at AS old FROM drafts
    UNION SELECT updated_at FROM drafts
    UNION SELECT submitted_at FROM submissions
    UNION SELECT reviewed_at FROM submissions
    UNION SELECT at FROM review_rounds
    UNION SELECT approved_at FROM approved_records
    UNION SELECT created_at FROM entity_proposals
    UNION SELECT updated_at FROM entity_proposals
    UNION SELECT decided_at FROM entity_proposals
    UNION SELECT retired_at FROM entity_proposals
    UNION SELECT created_at FROM created_projects
)
WHERE old IS NOT NULL;

UPDATE drafts SET
    created_at = (SELECT new FROM instants WHERE old = drafts.created_at),
    updated_at = (SELECT new FROM instants WHERE old = drafts.updated_at);
UPDATE submissions SET
    submitted_at = (SELECT new FROM instants WHERE old = submissions.submitted_at),
    reviewed_at = (SELECT new FROM instants WHERE old = submissions.reviewed_at);
UPDATE review_rounds SET
    at = (SELECT new FROM instants WHERE old = review_rounds.at);
UPDATE approved_records SET
    approved_at = (SELECT new FROM instants WHERE old = approved_records.approved_at);
UPDATE entity_proposals SET
    created_at = (SELECT new FROM instants WHERE old = entity_proposals.created_at),
    updated_at = (SELECT new FROM instants WHERE old = entity_proposals.updated_at),
    decided_at = (SELECT new FROM instants WHERE old = entity_proposals.decided_at),
    retired_at = (SELECT new FROM instants WHERE old = entity_proposals.retired_at);
UPDATE created_projects SET
    created_at = (SELECT new FROM instants WHERE old = created_projects.created_at);

DROP TABLE instants;
