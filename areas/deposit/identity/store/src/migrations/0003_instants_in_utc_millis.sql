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
    SELECT last_code_at AS old FROM users
    UNION SELECT created_at FROM users
    UNION SELECT failed_login_at FROM users
    UNION SELECT created_at FROM sessions
    UNION SELECT last_seen_at FROM sessions
    UNION SELECT expires_at FROM sessions
    UNION SELECT created_at FROM login_codes
    UNION SELECT expires_at FROM login_codes
    UNION SELECT consumed_at FROM login_codes
    UNION SELECT sent_at FROM mail_sends
)
WHERE old IS NOT NULL;

UPDATE users SET
    last_code_at = (SELECT new FROM instants WHERE old = users.last_code_at),
    created_at = (SELECT new FROM instants WHERE old = users.created_at),
    failed_login_at = (SELECT new FROM instants WHERE old = users.failed_login_at);
UPDATE sessions SET
    created_at = (SELECT new FROM instants WHERE old = sessions.created_at),
    last_seen_at = (SELECT new FROM instants WHERE old = sessions.last_seen_at),
    expires_at = (SELECT new FROM instants WHERE old = sessions.expires_at);
UPDATE login_codes SET
    created_at = (SELECT new FROM instants WHERE old = login_codes.created_at),
    expires_at = (SELECT new FROM instants WHERE old = login_codes.expires_at),
    consumed_at = (SELECT new FROM instants WHERE old = login_codes.consumed_at);
UPDATE mail_sends SET
    sent_at = (SELECT new FROM instants WHERE old = mail_sends.sent_at);

DROP TABLE instants;
