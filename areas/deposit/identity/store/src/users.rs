//! [`UserRepository`] against SQLite.

use async_trait::async_trait;
use identity_core::google::Admitted;
use identity_core::records::{Group, Groups, User};
use identity_core::repository::{Result, Signed, UserRepository};
use jiff::Timestamp;
use rusqlite::{params, Row, Transaction};
use shared_instant::utc_millis;
use uuid::Uuid;

use super::mapping::{counter, instant_column, optional_instant_column, parsed_column, uuid_column};
use super::Database;

const ENTITY: &str = "user";

const SELECT: &str = "SELECT id, email, name, failed_logins, failed_login_at, last_code_at, created_at FROM users";

fn map_row(row: &Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: uuid_column(row, 0)?,
        email: row.get(1)?,
        name: row.get(2)?,
        // Filled in by the caller: groups and shortcodes live in child tables,
        // and joining them into this row would repeat every user column per row.
        groups: Groups::default(),
        shortcodes: Vec::new(),
        failed_logins: counter(row.get::<_, i64>(3)?),
        failed_login_at: optional_instant_column(row, 4)?,
        last_code_at: optional_instant_column(row, 5)?,
        created_at: instant_column(row, 6)?,
    })
}

fn groups_of(tx: &Transaction<'_>, user_id: Uuid) -> rusqlite::Result<Groups> {
    let mut stmt = tx.prepare(r#"SELECT "group" FROM user_groups WHERE user_id = ?1"#)?;
    let rows = stmt.query_map(params![user_id.to_string()], |row| parsed_column::<Group>(row, 0))?;
    rows.collect()
}

fn replace_groups(tx: &Transaction<'_>, user_id: Uuid, groups: Groups) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM user_groups WHERE user_id = ?1", params![user_id.to_string()])?;
    let mut stmt = tx.prepare(r#"INSERT INTO user_groups (user_id, "group") VALUES (?1, ?2)"#)?;
    for group in groups.stored() {
        stmt.execute(params![user_id.to_string(), group.as_str()])?;
    }
    Ok(())
}

/// The child-table fields [`map_row`] leaves empty.
fn completed(tx: &Transaction<'_>, user: User) -> rusqlite::Result<User> {
    Ok(User {
        groups: groups_of(tx, user.id)?,
        shortcodes: shortcodes_of(tx, user.id)?,
        ..user
    })
}

fn shortcodes_of(tx: &Transaction<'_>, user_id: Uuid) -> rusqlite::Result<Vec<String>> {
    let mut stmt = tx.prepare("SELECT shortcode FROM user_shortcodes WHERE user_id = ?1 ORDER BY shortcode")?;
    let rows = stmt.query_map(params![user_id.to_string()], |row| row.get(0))?;
    rows.collect()
}

/// Delete-then-insert rather than a diff: the set is a handful of entries, and a
/// diff would have to be right about both directions to avoid leaving an
/// assigned project behind.
fn replace_shortcodes(tx: &Transaction<'_>, user_id: Uuid, shortcodes: &[String]) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM user_shortcodes WHERE user_id = ?1", params![user_id.to_string()])?;
    let mut stmt = tx.prepare("INSERT INTO user_shortcodes (user_id, shortcode) VALUES (?1, ?2)")?;
    for shortcode in shortcodes {
        stmt.execute(params![user_id.to_string(), shortcode])?;
    }
    Ok(())
}

#[async_trait]
impl UserRepository for Database {
    async fn create(&self, user: &User) -> Result<()> {
        let user = user.clone();
        let email_normalized = user.email_normalized();
        self.write(move |tx| {
            tx.execute(
                "INSERT INTO users (id, email, email_normalized, name, failed_logins, failed_login_at, \
                 last_code_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    user.id.to_string(),
                    user.email,
                    email_normalized,
                    user.name,
                    i64::from(user.failed_logins),
                    user.failed_login_at.map(utc_millis),
                    user.last_code_at.map(utc_millis),
                    utc_millis(user.created_at),
                ],
            )?;
            replace_groups(tx, user.id, user.groups)?;
            replace_shortcodes(tx, user.id, &user.shortcodes)
        })
        .await
        // `email_normalized` is the only unique index on this table, so a
        // constraint violation here is a duplicate address.
        .map_err(|e| e.into_repository_error(ENTITY))
    }

    async fn update(&self, user: &User) -> Result<()> {
        let user = user.clone();
        let email_normalized = user.email_normalized();
        let updated = self
            .write(move |tx| {
                let updated = tx.execute(
                    "UPDATE users SET email = ?2, email_normalized = ?3, name = ?4 WHERE id = ?1",
                    params![user.id.to_string(), user.email, email_normalized, user.name],
                )?;
                if updated > 0 {
                    replace_shortcodes(tx, user.id, &user.shortcodes)?;
                }
                Ok(updated)
            })
            .await
            .map_err(|e| e.into_repository_error(ENTITY))?;

        // Deliberately not silent. An update that matched nothing means the
        // account was removed underneath the form, and reporting success would
        // tell RDU the change landed.
        if updated == 0 {
            return Err(identity_core::repository::RepositoryError::NotFound { entity: ENTITY });
        }
        Ok(())
    }

    async fn join(&self, id: Uuid, group: Group) -> Result<()> {
        let found = self
            .write(move |tx| {
                let exists =
                    tx.query_row("SELECT count(*) FROM users WHERE id = ?1", params![id.to_string()], |row| {
                        row.get::<_, i64>(0)
                    })? > 0;
                if exists {
                    let groups = groups_of(tx, id)?;
                    let joined = groups.with(group);
                    if joined != groups {
                        replace_groups(tx, id, joined)?;
                    }
                }
                Ok(exists)
            })
            .await?;
        if !found {
            return Err(identity_core::repository::RepositoryError::NotFound { entity: ENTITY });
        }
        Ok(())
    }

    async fn delete(&self, id: Uuid) -> Result<()> {
        // Groups, sessions, codes and assigned projects go with it via
        // `ON DELETE CASCADE` — which only fires because
        // `PRAGMA foreign_keys` is set per connection outside any transaction.
        let deleted = self
            .write(move |tx| tx.execute("DELETE FROM users WHERE id = ?1", params![id.to_string()]))
            .await?;
        if deleted == 0 {
            return Err(identity_core::repository::RepositoryError::NotFound { entity: ENTITY });
        }
        Ok(())
    }

    async fn find_by_id(&self, id: Uuid) -> Result<Option<User>> {
        // `read_tx`, not `read`: groups and shortcodes come from further queries and
        // all have to see one snapshot, or a change landing between them returns a
        // user with groups or shortcodes it no longer has. Not `write` either —
        // every authenticated request looks a user up, and routing those through
        // the single writer connection would serialise all of them.
        Ok(self
            .read_tx(move |tx| {
                let mut stmt = tx.prepare(&format!("{SELECT} WHERE id = ?1"))?;
                let mut rows = stmt.query_map(params![id.to_string()], map_row)?;
                let Some(user) = rows.next().transpose()? else {
                    return Ok(None);
                };
                drop(rows);
                drop(stmt);
                Ok(Some(completed(tx, user)?))
            })
            .await?)
    }

    async fn find_by_email(&self, email: &str) -> Result<Option<User>> {
        // Normalized here, so callers pass whatever the user typed and the anti-enumeration
        // lookup cannot be defeated by capitalisation.
        let normalized = User::normalize_email(email);
        Ok(self
            .read_tx(move |tx| {
                let mut stmt = tx.prepare(&format!("{SELECT} WHERE email_normalized = ?1"))?;
                let mut rows = stmt.query_map(params![normalized], map_row)?;
                let Some(user) = rows.next().transpose()? else {
                    return Ok(None);
                };
                drop(rows);
                drop(stmt);
                Ok(Some(completed(tx, user)?))
            })
            .await?)
    }

    async fn find_or_create_staff(&self, who: &Admitted, now: Timestamp) -> Result<Signed> {
        let email = who.email().to_string();
        let name = who.name().to_string();
        let id = Uuid::new_v4();
        Ok(self
            .write(move |tx| {
                let inserted = tx.execute(
                    "INSERT INTO users (id, email, email_normalized, name, failed_logins, created_at) \
                     VALUES (?1, ?2, ?2, ?3, 0, ?4) ON CONFLICT (email_normalized) DO NOTHING",
                    params![id.to_string(), email, name, utc_millis(now)],
                )?;
                let user = tx.query_row(&format!("{SELECT} WHERE email_normalized = ?1"), params![email], map_row)?;
                let mut user = completed(tx, user)?;
                if !user.groups.has(Group::Staff) {
                    tx.execute(
                        r#"INSERT INTO user_groups (user_id, "group") VALUES (?1, ?2)"#,
                        params![user.id.to_string(), Group::Staff.as_str()],
                    )?;
                    user.groups = user.groups.with(Group::Staff);
                }
                Ok(if inserted == 1 {
                    Signed::Created(user)
                } else {
                    Signed::Existing(user)
                })
            })
            .await?)
    }

    async fn list(&self) -> Result<Vec<User>> {
        Ok(self
            .read_tx(|tx| {
                let mut users = {
                    let mut stmt = tx.prepare(&format!("{SELECT} ORDER BY email_normalized"))?;
                    let rows = stmt.query_map([], map_row)?;
                    rows.collect::<rusqlite::Result<Vec<User>>>()?
                };
                // One query per child table rather than one per user, so the
                // depositor list does not scale in queries with its length.
                let mut stmt = tx.prepare(r#"SELECT user_id, "group" FROM user_groups"#)?;
                let memberships = stmt
                    .query_map([], |row| Ok((uuid_column(row, 0)?, parsed_column::<Group>(row, 1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for (user_id, group) in memberships {
                    if let Some(user) = users.iter_mut().find(|u| u.id == user_id) {
                        user.groups = user.groups.with(group);
                    }
                }
                let mut stmt = tx.prepare("SELECT user_id, shortcode FROM user_shortcodes ORDER BY shortcode")?;
                let assigned_shortcodes = stmt
                    .query_map([], |row| Ok((uuid_column(row, 0)?, row.get::<_, String>(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for (user_id, shortcode) in assigned_shortcodes {
                    if let Some(user) = users.iter_mut().find(|u| u.id == user_id) {
                        user.shortcodes.push(shortcode);
                    }
                }
                Ok(users)
            })
            .await?)
    }

    async fn record_failed_login(&self, id: Uuid, at: Timestamp, decay_before: Timestamp) -> Result<u32> {
        // Incremented and read back in one transaction, so two simultaneous wrong
        // codes cannot both read the old value and count as one.
        //
        // The CASE is the rolling window. Without it the counter only ever rises,
        // so an account that has once reached its cap is re-locked by a *single*
        // wrong entry after every lockout expires — a permanent denial of service
        // against any address an attacker knows is registered, for one request
        // per window. A failure whose predecessor has aged out starts over at one.
        let failed = self
            .write(move |tx| {
                let updated = tx.execute(
                    "UPDATE users SET failed_logins = CASE \
                       WHEN failed_login_at IS NULL OR failed_login_at <= ?3 THEN 1 \
                       ELSE failed_logins + 1 END, \
                     failed_login_at = ?2 WHERE id = ?1",
                    params![id.to_string(), utc_millis(at), utc_millis(decay_before)],
                )?;
                if updated == 0 {
                    return Ok(None);
                }
                let count: i64 = tx.query_row(
                    "SELECT failed_logins FROM users WHERE id = ?1",
                    params![id.to_string()],
                    |row| row.get(0),
                )?;
                Ok(Some(counter(count)))
            })
            .await?;
        failed.ok_or(identity_core::repository::RepositoryError::NotFound { entity: ENTITY })
    }

    async fn clear_failed_logins(&self, id: Uuid) -> Result<()> {
        let cleared = self
            .write(move |tx| {
                tx.execute(
                    "UPDATE users SET failed_logins = 0, failed_login_at = NULL WHERE id = ?1",
                    params![id.to_string()],
                )
            })
            .await?;
        if cleared == 0 {
            return Err(identity_core::repository::RepositoryError::NotFound { entity: ENTITY });
        }
        Ok(())
    }

    async fn record_code_issued(&self, id: Uuid, at: Timestamp) -> Result<()> {
        let updated = self
            .write(move |tx| {
                tx.execute(
                    "UPDATE users SET last_code_at = ?2 WHERE id = ?1",
                    params![id.to_string(), utc_millis(at)],
                )
            })
            .await?;
        if updated == 0 {
            return Err(identity_core::repository::RepositoryError::NotFound { entity: ENTITY });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use identity_core::google::{admit, GoogleClaims, DASCH_DOMAIN};
    use identity_core::repository::RepositoryError;

    use super::super::tests::{count, test_db};
    use super::*;

    fn at(hour: u32) -> Timestamp {
        format!("2026-08-21T{hour:02}:00:00Z").parse().unwrap()
    }

    fn depositor(email: &str, shortcodes: &[&str]) -> User {
        User {
            id: Uuid::new_v4(),
            email: email.to_string(),
            name: "A Depositor".to_string(),
            groups: Group::Depositor.into(),
            shortcodes: shortcodes.iter().map(|s| (*s).to_string()).collect(),
            failed_logins: 0,
            failed_login_at: None,
            last_code_at: None,
            created_at: at(10),
        }
    }

    #[tokio::test]
    async fn test_create_then_find_round_trips_every_field() {
        let db = test_db("users-round-trip").await;
        let user = depositor("A.User@Example.TEST", &["0801", "0803"]);
        db.create(&user).await.unwrap();

        let found = db.find_by_id(user.id).await.unwrap().expect("the user should be found");
        assert_eq!(found, user, "every field, shortcodes included, must survive the round trip");
    }

    #[tokio::test]
    async fn test_groups_round_trip_update_keeps_them_and_join_adds_one() {
        let db = test_db("users-groups").await;
        let user = User {
            groups: [Group::Depositor, Group::Staff].into_iter().collect(),
            ..depositor("a@x.test", &["0801"])
        };
        db.create(&user).await.unwrap();
        assert_eq!(db.find_by_id(user.id).await.unwrap().unwrap().groups, user.groups);

        db.update(&User { groups: Group::Rdu.into(), ..user.clone() }).await.unwrap();
        assert_eq!(
            db.find_by_id(user.id).await.unwrap().unwrap().groups,
            user.groups,
            "update leaves the groups"
        );

        db.join(user.id, Group::Rdu).await.unwrap();
        let expected: Groups = [Group::Depositor, Group::Rdu].into_iter().collect();
        assert_eq!(db.find_by_id(user.id).await.unwrap().unwrap().groups, expected);
        assert_eq!(
            count(&db, "user_groups").await,
            2,
            "joining rdu drops the stored staff it implies"
        );
        assert_eq!(db.list().await.unwrap()[0].groups, expected);

        assert!(matches!(
            db.join(Uuid::new_v4(), Group::Rdu).await,
            Err(identity_core::repository::RepositoryError::NotFound { .. })
        ));
    }

    #[tokio::test]
    async fn test_create_rejects_a_duplicate_address_case_insensitively() {
        // Folding case matters: without it `A@x.test` would be accepted
        // alongside `a@x.test` and both would receive login codes.
        let db = test_db("users-duplicate").await;
        db.create(&depositor("a@x.test", &[])).await.unwrap();

        let error = db
            .create(&depositor("A@X.test", &[]))
            .await
            .expect_err("a duplicate must be rejected");
        assert!(matches!(error, RepositoryError::Conflict { entity: "user" }), "{error}");
        assert_eq!(count(&db, "users").await, 1);
    }

    #[tokio::test]
    async fn test_find_by_email_ignores_case_and_surrounding_space() {
        let db = test_db("users-find-email").await;
        let user = depositor("a.user@x.test", &["0801"]);
        db.create(&user).await.unwrap();

        for typed in ["a.user@x.test", "A.User@X.TEST", "  a.user@x.test  "] {
            let found = db.find_by_email(typed).await.unwrap();
            assert_eq!(found.map(|u| u.id), Some(user.id), "lookup of {typed:?} should match");
        }
        assert!(db.find_by_email("nobody@x.test").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_update_replaces_shortcodes_rather_than_adding_to_them() {
        // Removing an assigned project has to actually remove it — a depositor who
        // keeps a shortcode after RDU takes it away keeps access to that project.
        let db = test_db("users-update").await;
        let mut user = depositor("a@x.test", &["0801", "0803"]);
        db.create(&user).await.unwrap();

        user.name = "Renamed".to_string();
        user.shortcodes = vec!["0803".to_string(), "0805".to_string()];
        db.update(&user).await.unwrap();

        let found = db.find_by_id(user.id).await.unwrap().unwrap();
        assert_eq!(found.name, "Renamed");
        assert_eq!(found.shortcodes, vec!["0803".to_string(), "0805".to_string()]);
    }

    #[tokio::test]
    async fn test_update_of_an_unknown_user_is_not_found_not_success() {
        let db = test_db("users-update-missing").await;
        let error = db
            .update(&depositor("a@x.test", &[]))
            .await
            .expect_err("an unknown user must not update");
        assert!(matches!(error, RepositoryError::NotFound { entity: "user" }), "{error}");
    }

    #[tokio::test]
    async fn test_delete_takes_sessions_codes_and_assigned_projects_with_it() {
        // Removal takes them all, and this is the observable proof that
        // `PRAGMA foreign_keys` is on: without it the cascade silently does
        // nothing and orphaned sessions accumulate against a deleted account.
        let db = test_db("users-delete-cascade").await;
        let user = depositor("a@x.test", &["0801"]);
        db.create(&user).await.unwrap();
        let user_id = user.id.to_string();
        db.write(move |tx| {
            tx.execute(
                "INSERT INTO sessions (id, user_id, created_at, last_seen_at, expires_at) \
                 VALUES ('s1', ?1, ?2, ?2, ?3)",
                params![user_id, utc_millis(at(10)), utc_millis(at(12))],
            )?;
            tx.execute(
                "INSERT INTO login_codes (id, user_id, code, created_at, expires_at) VALUES (?1, ?2, '123456', ?3, ?4)",
                params![
                    Uuid::new_v4().to_string(),
                    user_id,
                    utc_millis(at(10)),
                    utc_millis(at(11))
                ],
            )
        })
        .await
        .unwrap();

        db.delete(user.id).await.unwrap();

        assert_eq!(count(&db, "users").await, 0);
        assert_eq!(count(&db, "sessions").await, 0, "sessions must cascade");
        assert_eq!(count(&db, "login_codes").await, 0, "codes must cascade");
        assert_eq!(count(&db, "user_shortcodes").await, 0, "assigned projects must cascade");
        assert_eq!(count(&db, "user_groups").await, 0, "groups must cascade");
    }

    #[tokio::test]
    async fn test_failed_login_counter_survives_and_only_a_success_clears_it() {
        // NIST SP 800-63B-4: "Generating a new authentication secret SHALL NOT
        // reset the failed authentication count." The counter lives on the user
        // for exactly this reason — a per-code counter hands out a fresh budget
        // on every resend.
        let db = test_db("users-failed-logins").await;
        let user = depositor("a@x.test", &[]);
        db.create(&user).await.unwrap();

        assert_eq!(db.record_failed_login(user.id, at(10), at(9)).await.unwrap(), 1);
        assert_eq!(db.record_failed_login(user.id, at(11), at(9)).await.unwrap(), 2);

        // Issuing a new code must not touch it.
        db.record_code_issued(user.id, at(11)).await.unwrap();
        let after_resend = db.find_by_id(user.id).await.unwrap().unwrap();
        assert_eq!(after_resend.failed_logins, 2);
        // The instant tracks the newest failure, so a lockout window is measured
        // from the last attempt rather than the first.
        assert_eq!(after_resend.failed_login_at, Some(at(11)));

        db.clear_failed_logins(user.id).await.unwrap();
        let after_success = db.find_by_id(user.id).await.unwrap().unwrap();
        assert_eq!(after_success.failed_logins, 0);
        // Cleared with the counter: a stale instant left behind would keep a
        // freshly successful account inside a lockout window.
        assert_eq!(after_success.failed_login_at, None);
    }

    #[tokio::test]
    async fn test_a_failure_after_the_window_starts_the_count_over() {
        // Otherwise the counter is a ratchet: an account that once reached its
        // cap is re-locked by one wrong entry after every lockout expires, so an
        // attacker keeps a known address locked out forever for one request per
        // window.
        let db = test_db("users-failed-decay").await;
        let user = depositor("a@x.test", &[]);
        db.create(&user).await.unwrap();

        // Three failures inside the window accumulate. `decay_before` stays well
        // behind the stored instant, so none of them is on the boundary.
        assert_eq!(db.record_failed_login(user.id, at(10), at(9)).await.unwrap(), 1);
        assert_eq!(db.record_failed_login(user.id, at(10), at(9)).await.unwrap(), 2);
        assert_eq!(db.record_failed_login(user.id, at(11), at(9)).await.unwrap(), 3);

        // A failure whose predecessor has aged out starts over, so re-locking
        // costs a full budget again rather than one attempt.
        assert_eq!(db.record_failed_login(user.id, at(14), at(13)).await.unwrap(), 1);

        // Exactly on the boundary counts as aged out, matching `locked_out`,
        // which treats the window as over at `failed_login_at + lockout`. The
        // previous call stamped `at(14)`, so this one sits on it precisely.
        assert_eq!(db.record_failed_login(user.id, at(15), at(14)).await.unwrap(), 1);
        assert_eq!(
            db.find_by_id(user.id).await.unwrap().unwrap().failed_login_at,
            Some(at(15)),
            "and the instant always advances to the newest failure"
        );
    }

    #[tokio::test]
    async fn test_concurrent_failed_logins_are_all_counted() {
        // Read-modify-write in one transaction. Two simultaneous wrong codes
        // must count as two, or the lockout can be outrun by parallel guessing.
        let db = test_db("users-failed-concurrent").await;
        let user = depositor("a@x.test", &[]);
        db.create(&user).await.unwrap();

        let mut handles = Vec::new();
        for _ in 0..16 {
            let db = db.clone();
            let id = user.id;
            handles.push(tokio::spawn(async move { db.record_failed_login(id, at(10), at(9)).await }));
        }
        for handle in handles {
            handle.await.unwrap().unwrap();
        }
        assert_eq!(db.find_by_id(user.id).await.unwrap().unwrap().failed_logins, 16);
    }

    #[tokio::test]
    async fn test_record_code_issued_stamps_the_time_for_rdu_diagnosis() {
        let db = test_db("users-last-code").await;
        let user = depositor("a@x.test", &[]);
        db.create(&user).await.unwrap();
        assert_eq!(db.find_by_id(user.id).await.unwrap().unwrap().last_code_at, None);

        db.record_code_issued(user.id, at(11)).await.unwrap();
        assert_eq!(db.find_by_id(user.id).await.unwrap().unwrap().last_code_at, Some(at(11)));
    }

    fn admitted(email: &str, name: Option<&str>) -> Admitted {
        admit(&GoogleClaims {
            email: Some(email.to_string()),
            email_verified: Some(true),
            hd: Some(DASCH_DOMAIN.to_string()),
            name: name.map(str::to_string),
        })
        .unwrap()
    }

    #[tokio::test]
    async fn test_find_or_create_staff_adds_an_existing_account_to_staff_keeping_the_rest() {
        let db = test_db("users-google-existing").await;
        let rdu = User {
            groups: Group::Rdu.into(),
            name: "An RDU".to_string(),
            ..depositor("rdu@dasch.swiss", &[])
        };
        let depositor = depositor("Dep@DaSCH.swiss", &["0801"]);
        db.create(&rdu).await.unwrap();
        db.create(&depositor).await.unwrap();

        let expected_depositor = User {
            groups: depositor.groups.with(Group::Staff),
            ..depositor.clone()
        };
        for (expected, address) in [(&rdu, "rdu@dasch.swiss"), (&expected_depositor, "dep@dasch.swiss")] {
            let signed = db
                .find_or_create_staff(&admitted(address, Some("Google Name")), at(12))
                .await
                .unwrap();
            assert_eq!(
                signed,
                Signed::Existing(expected.clone()),
                "projects and name stay as stored, and the groups gain staff"
            );
            assert_eq!(db.find_by_id(expected.id).await.unwrap().as_ref(), Some(expected));
        }
        assert_eq!(count(&db, "users").await, 2);
        assert_eq!(
            count(&db, "user_groups").await,
            3,
            "rdu, depositor and the depositor's staff; RDU's staff is implied, not stored"
        );
    }

    #[tokio::test]
    async fn test_find_or_create_staff_creates_a_staff_account_for_a_new_address() {
        let db = test_db("users-google-created").await;

        let Signed::Created(named) = db
            .find_or_create_staff(&admitted("Ada@dasch.swiss", Some("Ada L")), at(12))
            .await
            .unwrap()
        else {
            panic!("a new address must be created");
        };
        assert_eq!(
            (
                named.email.as_str(),
                named.name.as_str(),
                named.groups,
                named.shortcodes.len(),
                named.created_at
            ),
            ("ada@dasch.swiss", "Ada L", Groups::from(Group::Staff), 0, at(12))
        );
        assert_eq!(
            db.find_by_id(named.id).await.unwrap(),
            Some(named.clone()),
            "the returned account is the stored one"
        );

        let Signed::Created(unnamed) = db
            .find_or_create_staff(&admitted("bob@dasch.swiss", None), at(12))
            .await
            .unwrap()
        else {
            panic!("a new address must be created");
        };
        assert_eq!(unnamed.name, "bob", "without a name claim the local part is the name");

        let again = db
            .find_or_create_staff(&admitted("ada@dasch.swiss", None), at(13))
            .await
            .unwrap();
        assert_eq!(again, Signed::Existing(named), "a second sign-in finds the account it created");
    }

    #[tokio::test]
    async fn test_find_or_create_staff_concurrent_calls_for_one_address_create_one_account() {
        let db = test_db("users-google-concurrent").await;
        let mut handles = Vec::new();
        for _ in 0..16 {
            let db = db.clone();
            handles.push(tokio::spawn(async move {
                db.find_or_create_staff(&admitted("ada@dasch.swiss", None), at(12)).await
            }));
        }
        let mut created = 0;
        let mut ids = std::collections::HashSet::new();
        for handle in handles {
            let user = match handle.await.unwrap().unwrap() {
                Signed::Created(user) => {
                    created += 1;
                    user
                }
                Signed::Existing(user) => user,
            };
            ids.insert(user.id);
        }
        assert_eq!(
            (created, ids.len()),
            (1, 1),
            "exactly one call creates, and every call returns that account"
        );
        assert_eq!(count(&db, "users").await, 1);
    }

    #[tokio::test]
    async fn test_list_returns_every_user_with_its_own_assigned_projects() {
        let db = test_db("users-list").await;
        db.create(&depositor("b@x.test", &["0803"])).await.unwrap();
        db.create(&depositor("a@x.test", &["0801", "0802"])).await.unwrap();
        db.create(&User { groups: Group::Rdu.into(), ..depositor("c@x.test", &[]) })
            .await
            .unwrap();

        let users = db.list().await.unwrap();
        let listed: Vec<_> = users.iter().map(|u| (u.email.as_str(), u.shortcodes.clone())).collect();
        assert_eq!(
            listed,
            vec![
                ("a@x.test", vec!["0801".to_string(), "0802".to_string()]),
                ("b@x.test", vec!["0803".to_string()]),
                ("c@x.test", vec![]),
            ],
            "assigned projects must not leak between users"
        );
    }
}
