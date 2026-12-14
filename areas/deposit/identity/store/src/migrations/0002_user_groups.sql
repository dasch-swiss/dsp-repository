-- Group membership replaces the single `users.role`: an account holds any
-- combination of depositor, staff and rdu, one row per group.
CREATE TABLE user_groups (
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    "group" TEXT NOT NULL CHECK ("group" IN ('depositor', 'staff', 'rdu')),
    PRIMARY KEY (user_id, "group")
) STRICT;

INSERT INTO user_groups (user_id, "group")
SELECT id, role FROM users;

-- In place, not a table rebuild: `DROP COLUMN` rewrites `users` without
-- dropping it, so no `ON DELETE` action fires on the tables that reference it.
ALTER TABLE users DROP COLUMN role;
