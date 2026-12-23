//! The VRE bridge's ports, answered from identity's store: [`LiveBridgeAuthenticator`] and
//! [`LiveBridgeDirectory`], the twins of `live.rs`' editor adapters (ADR-0003: each consumer
//! declares its own ports, and identity implements each).
//!
//! Both hold identity's repository bundle rather than [`crate::Database`], so a test can put a
//! fault-injecting store in front of them.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::SystemTime;

use identity_core::login::AuthConfig;
use identity_core::records::{Group, Groups};
use identity_core::repository::{IdentityRepositories, UserRepository};
use identity_core::session;
use jiff::Timestamp;
use uuid::Uuid;
use vre_bridge_ports::{Authenticator, Directory, PortFuture, Principal, Unavailable};

/// Who a request's session belongs to, by identity-core's session rules.
pub struct LiveBridgeAuthenticator {
    store: Arc<dyn IdentityRepositories>,
    auth: AuthConfig,
}

impl LiveBridgeAuthenticator {
    pub fn new(store: Arc<dyn IdentityRepositories>, auth: AuthConfig) -> Self {
        Self { store, auth }
    }
}

impl Authenticator for LiveBridgeAuthenticator {
    fn authenticate<'a>(&'a self, cookie_headers: &'a [&'a str], now: SystemTime) -> PortFuture<'a, Option<Principal>> {
        Box::pin(async move {
            let viewer =
                session::current(&*self.store, &self.auth, cookie_headers, Timestamp::try_from(now).ok()?).await?;
            let user = viewer.user;
            Some(Principal {
                account_id: user.id.to_string(),
                display_name: user.name,
                groups: bridge_groups(user.groups),
                signed_out_at: viewer.signed_out_at.try_into().ok()?,
            })
        })
    }
}

/// Every group `Groups::has` answers yes to, so an RDU account carries `staff`.
fn bridge_groups(groups: Groups) -> vre_bridge_ports::Groups {
    Group::ALL
        .into_iter()
        .filter(|group| groups.has(*group))
        .map(|group| match group {
            Group::Depositor => vre_bridge_ports::Group::Depositor,
            Group::Staff => vre_bridge_ports::Group::Staff,
            Group::Rdu => vre_bridge_ports::Group::Rdu,
        })
        .collect()
}

/// The names behind account ids, from identity's account table.
pub struct LiveBridgeDirectory {
    store: Arc<dyn IdentityRepositories>,
}

impl LiveBridgeDirectory {
    pub fn new(store: Arc<dyn IdentityRepositories>) -> Self {
        Self { store }
    }
}

impl Directory for LiveBridgeDirectory {
    fn display_names<'a>(
        &'a self,
        account_ids: &'a [String],
    ) -> PortFuture<'a, Result<Vec<(String, String)>, Unavailable>> {
        Box::pin(async move {
            // Compared as `Uuid`s, so the spelling of an id cannot make a known account read as
            // removed.
            let wanted: HashSet<Uuid> = account_ids.iter().filter_map(|id| Uuid::parse_str(id).ok()).collect();
            let users = UserRepository::list(&*self.store).await.map_err(Unavailable::new)?;
            Ok(users
                .into_iter()
                .filter(|user| wanted.contains(&user.id))
                .map(|user| (user.id.to_string(), user.name))
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use identity_core::cookie::SESSION;
    use identity_core::repository::SessionRepository;
    use jiff::SignedDuration;
    use vre_bridge_ports::Groups;

    use super::*;
    use crate::test_support::{delete_user, open_for_test, seed_user, seed_user_in};
    use crate::Database;

    fn auth() -> AuthConfig {
        AuthConfig {
            cooldown: Duration::ZERO,
            max_failed: 5,
            lockout: Duration::from_secs(900),
            daily_cap: 100,
            account_daily_cap: 10,
            session_absolute: Duration::from_secs(8 * 3600),
            session_idle: Duration::from_secs(3600),
            break_glass: false,
        }
    }

    async fn store(label: &str) -> Arc<Database> {
        Arc::new(open_for_test(label).await)
    }

    async fn sign_in(db: &Arc<Database>, user_id: &str, now: Timestamp) -> String {
        session::begin(&**db, &auth(), Uuid::parse_str(user_id).unwrap(), now)
            .await
            .unwrap()
            .id
    }

    fn cookie(token: &str) -> String {
        format!("{SESSION}={token}")
    }

    async fn authenticate(db: &Arc<Database>, headers: &[&str], now: Timestamp) -> Option<Principal> {
        LiveBridgeAuthenticator::new(db.clone(), auth())
            .authenticate(headers, now.try_into().unwrap())
            .await
    }

    fn groups(groups: &[vre_bridge_ports::Group]) -> Groups {
        groups.iter().copied().collect()
    }

    fn now() -> Timestamp {
        Timestamp::from_millisecond(Timestamp::now().as_millisecond()).unwrap()
    }

    #[tokio::test]
    async fn test_bridge_authenticate_live_session_answers_with_the_principal() {
        let db = store("bridge-live").await;
        let now = now();
        let id = seed_user(&db, "a.member@dasch.swiss", "A Member", "staff", &[]).await;
        let token = sign_in(&db, &id, now).await;

        let principal = authenticate(&db, &[&cookie(&token)], now).await.expect("a live session");
        assert_eq!(principal.account_id, id);
        assert_eq!(principal.display_name, "A Member");
        assert_eq!(principal.groups, groups(&[vre_bridge_ports::Group::Staff]));
        assert_eq!(
            Timestamp::try_from(principal.signed_out_at).unwrap(),
            now + identity_core::login::delta(auth().session_idle)
        );
    }

    #[tokio::test]
    async fn test_bridge_authenticate_account_in_several_groups_carries_every_group() {
        let db = store("bridge-groups").await;
        let now = now();
        let both = seed_user_in(&db, "both@dasch.swiss", "Both", &["depositor", "staff"], &["0801"]).await;
        let rdu = seed_user(&db, "rdu@dasch.swiss", "An Admin", "rdu", &[]).await;
        let both_token = sign_in(&db, &both, now).await;
        let rdu_token = sign_in(&db, &rdu, now).await;

        let principal = authenticate(&db, &[&cookie(&both_token)], now).await.expect("a live session");
        assert_eq!(
            principal.groups,
            groups(&[vre_bridge_ports::Group::Depositor, vre_bridge_ports::Group::Staff])
        );
        // RDU is stored alone; `staff` comes from identity's `Groups::has`.
        let principal = authenticate(&db, &[&cookie(&rdu_token)], now).await.expect("a live session");
        assert_eq!(
            principal.groups,
            groups(&[vre_bridge_ports::Group::Staff, vre_bridge_ports::Group::Rdu])
        );
    }

    /// The bridge's header links to the editor exactly for the accounts the editor lets in.
    #[test]
    fn test_bridge_editor_access_matches_identitys_holds_rights_for_every_group_combination() {
        for bits in 0..8u8 {
            let identity_groups: identity_core::records::Groups = Group::ALL
                .into_iter()
                .enumerate()
                .filter(|(index, _)| bits & (1 << index) != 0)
                .map(|(_, group)| group)
                .collect();
            assert_eq!(
                vre_bridge_ports::has_editor_access(bridge_groups(identity_groups)),
                identity_groups.holds_rights(),
                "for {identity_groups:?}"
            );
        }
    }

    #[tokio::test]
    async fn test_bridge_authenticate_no_unknown_expired_or_ended_session_is_none() {
        let db = store("bridge-none").await;
        let now = now();
        let id = seed_user(&db, "a.member@dasch.swiss", "A Member", "staff", &[]).await;

        assert!(authenticate(&db, &[], now).await.is_none(), "no cookie");
        assert!(
            authenticate(&db, &[&cookie("not-a-session")], now).await.is_none(),
            "an unknown token"
        );

        let expired = sign_in(&db, &id, now).await;
        db.set_session_expiry(&expired, now - SignedDuration::from_mins(1)).await;
        assert!(
            authenticate(&db, &[&cookie(&expired)], now).await.is_none(),
            "past its absolute expiry"
        );

        let idle = sign_in(&db, &id, now).await;
        SessionRepository::touch(&*db, &idle, now - SignedDuration::from_hours(2))
            .await
            .unwrap();
        assert!(authenticate(&db, &[&cookie(&idle)], now).await.is_none(), "idle");

        let ended = sign_in(&db, &id, now).await;
        let ended_cookie = cookie(&ended);
        assert!(matches!(session::end(&*db, &[&ended_cookie]).await, session::Ended::Deleted(_)));
        assert!(authenticate(&db, &[&ended_cookie], now).await.is_none(), "ended by sign-out");
    }

    #[tokio::test]
    async fn test_bridge_authenticate_session_in_use_touches_its_idle_timer() {
        let db = store("bridge-touch").await;
        let start = now() - SignedDuration::from_mins(30);
        let id = seed_user(&db, "a.member@dasch.swiss", "A Member", "staff", &[]).await;
        let token = sign_in(&db, &id, start).await;
        let now = now();

        authenticate(&db, &[&cookie(&token)], now).await.expect("still live");
        let session = SessionRepository::find(&*db, &token).await.unwrap().unwrap();
        assert_eq!(session.last_seen_at, now, "the request touched the session");
    }

    #[tokio::test]
    async fn test_bridge_directory_known_and_removed_ids_names_only_the_known() {
        let db = store("bridge-directory").await;
        let known = seed_user(&db, "a@dasch.swiss", "A Member", "staff", &[]).await;
        let removed = seed_user(&db, "b@dasch.swiss", "B Member", "staff", &[]).await;
        seed_user(&db, "c@dasch.swiss", "C Member", "staff", &[]).await;
        delete_user(&db, &removed).await;

        // Asked in upper case: an id is compared as a `Uuid`, not as text.
        let names = LiveBridgeDirectory::new(db.clone())
            .display_names(&[known.to_uppercase(), removed])
            .await
            .unwrap();
        // A removed account is absent rather than an error, and an id nobody asked for is left out.
        assert_eq!(names, vec![(known, "A Member".to_string())]);
    }
}
