//! Account bootstrap: the RDU members that configuration says must always
//! exist, as accounts in the `rdu` group.
//!
//! Depositor accounts are created by RDU through the interface. RDU members are
//! the exception — defined in configuration and always present without
//! provisioning — and without this there is no account in a fresh database, so
//! the login flow cannot be exercised anywhere except a test.
//!
//! An address removed from the configuration is **reported, not revoked**: the
//! removal policy belongs with the rest of account management, so a startup
//! warning names any `rdu` account the configuration no longer lists and nothing
//! else happens.

use chrono::{DateTime, Utc};
use identity_core::records::{Group, User};
use identity_core::repository::{RepositoryError, UserRepository};
use uuid::Uuid;

/// Create an account in `rdu`, or add the existing one to it, for every
/// configured RDU address, and report any `rdu` account the configuration no
/// longer names.
///
/// Returns how many accounts were created or added to `rdu`.
pub(crate) async fn ensure_rdu(
    db: &dyn UserRepository,
    addresses: &[String],
    now: DateTime<Utc>,
) -> Result<usize, RepositoryError> {
    let mut changed = 0;

    for address in addresses {
        match UserRepository::find_by_email(db, address).await? {
            None => {
                let user = User {
                    id: Uuid::new_v4(),
                    email: address.clone(),
                    // There is no name in the configuration; the local part is
                    // what the person called themselves in the address they gave.
                    name: default_name(address),
                    groups: Group::Rdu.into(),
                    // Empty by design: RDU reaches every project.
                    shortcodes: Vec::new(),
                    failed_logins: 0,
                    failed_login_at: None,
                    last_code_at: None,
                    created_at: now,
                };
                UserRepository::create(db, &user).await?;
                tracing::info!(auth.subject = %user.id, "created an RDU account from configuration");
                changed += 1;
            }
            Some(user) if user.groups.has(Group::Rdu) => {}
            // Configuration wins. An operator listing an address is an explicit
            // statement about who administers the service. The account keeps the
            // groups it holds; `rdu`'s rights include theirs.
            Some(user) => {
                UserRepository::join(db, user.id, Group::Rdu).await?;
                tracing::warn!(auth.subject = %user.id, "added an existing account to RDU from configuration");
                changed += 1;
            }
        }
    }

    report_unlisted(db, addresses).await?;
    Ok(changed)
}

fn default_name(address: &str) -> String {
    address.split('@').next().unwrap_or(address).to_string()
}

/// Deliberately a report and not a revocation — see the module docs.
async fn report_unlisted(db: &dyn UserRepository, addresses: &[String]) -> Result<(), RepositoryError> {
    let listed: Vec<String> = addresses.iter().map(|address| User::normalize_email(address)).collect();
    for user in UserRepository::list(db).await? {
        if user.groups.has(Group::Rdu) && !listed.contains(&user.email_normalized()) {
            tracing::warn!(
                auth.subject = %user.id,
                "an RDU account is not listed in EDITOR_RDU_EMAILS; configuration does not revoke it, so remove it \
                 by hand if the access should end"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use identity_store::Database;

    use super::*;

    async fn test_db(label: &str) -> Database {
        identity_store::test_support::open_for_test(label).await
    }

    fn at(hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 8, 21, hour, 0, 0).unwrap()
    }

    fn addresses(list: &[&str]) -> Vec<String> {
        list.iter().map(|address| (*address).to_string()).collect()
    }

    #[tokio::test]
    async fn test_a_configured_address_gets_an_rdu_account() {
        let db = test_db("rdu-create").await;

        assert_eq!(ensure_rdu(&db, &addresses(&["rdu@dasch.swiss"]), at(10)).await.unwrap(), 1);

        let user = UserRepository::find_by_email(&db, "rdu@dasch.swiss").await.unwrap().unwrap();
        assert_eq!(user.groups, Group::Rdu.into());
        assert_eq!(user.name, "rdu");
        assert!(user.shortcodes.is_empty(), "RDU reaches every project without one");
    }

    #[tokio::test]
    async fn test_the_bootstrap_is_idempotent_across_restarts() {
        // It runs on every start, so a second run must find nothing to do rather
        // than fail on the unique address or duplicate the account.
        let db = test_db("rdu-idempotent").await;
        let configured = addresses(&["rdu@dasch.swiss"]);

        assert_eq!(ensure_rdu(&db, &configured, at(10)).await.unwrap(), 1);
        assert_eq!(ensure_rdu(&db, &configured, at(11)).await.unwrap(), 0);
        assert_eq!(UserRepository::list(&db).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_an_address_is_matched_however_it_is_capitalised() {
        // Otherwise a restart with a differently-typed address creates a second
        // account, and the unique index turns that into a failed startup.
        let db = test_db("rdu-case").await;

        ensure_rdu(&db, &addresses(&["RDU@Dasch.Swiss"]), at(10)).await.unwrap();
        assert_eq!(ensure_rdu(&db, &addresses(&["rdu@dasch.swiss"]), at(11)).await.unwrap(), 0);
        assert_eq!(UserRepository::list(&db).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_an_existing_depositor_is_added_to_rdu_rather_than_ignored() {
        let db = test_db("rdu-promote").await;
        let existing = User {
            id: Uuid::new_v4(),
            email: "someone@dasch.swiss".to_string(),
            name: "Someone".to_string(),
            groups: Group::Depositor.into(),
            shortcodes: vec!["0801".to_string()],
            failed_logins: 0,
            failed_login_at: None,
            last_code_at: None,
            created_at: at(9),
        };
        UserRepository::create(&db, &existing).await.unwrap();

        assert_eq!(ensure_rdu(&db, &addresses(&["someone@dasch.swiss"]), at(10)).await.unwrap(), 1);

        let joined = UserRepository::find_by_id(&db, existing.id).await.unwrap().unwrap();
        assert_eq!(joined.groups, [Group::Depositor, Group::Rdu].into_iter().collect());
        assert_eq!(joined.name, "Someone", "joining rdu must not overwrite what is already known");
        assert_eq!(joined.shortcodes, vec!["0801".to_string()]);
    }

    #[tokio::test]
    async fn test_ensure_rdu_listed_staff_account_joins_rdu() {
        let db = test_db("rdu-promote-staff").await;
        let staff = User {
            id: Uuid::new_v4(),
            email: "member@dasch.swiss".to_string(),
            name: "A Member".to_string(),
            groups: Group::Staff.into(),
            shortcodes: Vec::new(),
            failed_logins: 0,
            failed_login_at: None,
            last_code_at: None,
            created_at: at(9),
        };
        UserRepository::create(&db, &staff).await.unwrap();

        assert_eq!(ensure_rdu(&db, &addresses(&["Member@Dasch.Swiss"]), at(10)).await.unwrap(), 1);

        let joined = UserRepository::find_by_id(&db, staff.id).await.unwrap().unwrap();
        assert_eq!(joined.groups, Group::Rdu.into(), "rdu implies the staff it held");
        assert_eq!(joined.name, "A Member");
        assert_eq!(UserRepository::list(&db).await.unwrap().len(), 1, "no second account");
    }

    #[tokio::test]
    async fn test_removing_an_address_leaves_the_account_and_says_so() {
        let db = test_db("rdu-unlisted").await;
        ensure_rdu(&db, &addresses(&["rdu@dasch.swiss"]), at(10)).await.unwrap();

        let (logs, guard) = crate::fixtures::capture_logs();
        assert_eq!(ensure_rdu(&db, &addresses(&[]), at(11)).await.unwrap(), 0);
        drop(guard);

        assert_eq!(UserRepository::list(&db).await.unwrap().len(), 1, "the account is not revoked");
        assert!(
            logs.lines().iter().any(|line| line.contains("EDITOR_RDU_EMAILS")),
            "the unlisted account must be reported: {:?}",
            logs.lines()
        );
    }

    #[tokio::test]
    async fn test_no_configured_addresses_is_a_legitimate_state() {
        // The PR preview and a fresh checkout both run with none.
        let db = test_db("rdu-empty").await;
        assert_eq!(ensure_rdu(&db, &[], at(10)).await.unwrap(), 0);
        assert!(UserRepository::list(&db).await.unwrap().is_empty());
    }

    #[test]
    fn test_the_default_name_is_the_local_part() {
        assert_eq!(default_name("a.user@dasch.swiss"), "a.user");
        assert_eq!(default_name("nonsense"), "nonsense");
    }
}
