//! What the VRE bridge needs from identity (ADR-0003's consumer-defined ports): who is asking
//! ([`Authenticator`]) and the names behind the account ids it shows ([`Directory`]), and what
//! each group may do on the bridge's pages ([`may_see_bridge`], [`may_refresh`],
//! [`may_override`]), and whether its header links to the editor ([`has_editor_access`]).
//! `identity-store` implements both ports beside identity's data; the bridge's
//! tests use `FakeAuthenticator` and `FakeDirectory` (feature `test-support`).
//!
//! The crate depends on `std` alone: a consumer's `ports` crate may reach only `std` and
//! `shared-*` (ADR-0003), and no other ports crate, so `editor-ports`' twins of these types are
//! declared again here. Ids cross as opaque strings and instants as [`SystemTime`].

use std::error::Error;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::SystemTime;

#[cfg(any(test, feature = "test-support"))]
mod fake;

#[cfg(any(test, feature = "test-support"))]
pub use fake::{FakeAuthenticator, FakeDirectory};

/// What every port method returns.
///
/// Boxed rather than `async fn`, which is not dyn-compatible on the pinned toolchain, and the
/// bridge holds each port as an `Arc<dyn …>`.
pub type PortFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Depositor,
    Staff,
    Rdu,
}

impl Group {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Depositor => "depositor",
            Self::Staff => "staff",
            Self::Rdu => "rdu",
        }
    }

    const fn bit(self) -> u8 {
        match self {
            Self::Depositor => 1,
            Self::Staff => 2,
            Self::Rdu => 4,
        }
    }
}

impl fmt::Display for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Every group an account is a member of, the ones identity's rules imply included: an RDU
/// member's set holds `Staff` too. Identity decides membership; this set only answers it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Groups(u8);

impl Groups {
    #[must_use]
    pub const fn has(self, group: Group) -> bool {
        self.0 & group.bit() != 0
    }
}

impl From<Group> for Groups {
    fn from(group: Group) -> Self {
        Self(group.bit())
    }
}

impl FromIterator<Group> for Groups {
    fn from_iter<I: IntoIterator<Item = Group>>(groups: I) -> Self {
        Self(groups.into_iter().fold(0, |bits, group| bits | group.bit()))
    }
}

/// The groups joined with `+` (`staff+rdu`), the form logs carry as `auth.groups`, the same as
/// `editor-ports`' `Groups`.
impl fmt::Display for Groups {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for group in [Group::Depositor, Group::Staff, Group::Rdu] {
            if self.has(group) {
                if !first {
                    f.write_str("+")?;
                }
                f.write_str(group.as_str())?;
                first = false;
            }
        }
        Ok(())
    }
}

/// Whether an account in `groups` may open the bridge's pages.
///
/// The bridge's rights are keyed on `Staff` alone, never on `Rdu`: an RDU member holds `Staff`
/// through identity's rules, and a depositor-only account holds none of them.
#[must_use]
pub const fn may_see_bridge(groups: Groups) -> bool {
    groups.has(Group::Staff)
}

/// Whether an account in `groups` may start a refresh of a project from the bridge's page.
#[must_use]
pub const fn may_refresh(groups: Groups) -> bool {
    groups.has(Group::Staff)
}

/// Whether an account in `groups` may change the allowlist for the running process.
#[must_use]
pub const fn may_override(groups: Groups) -> bool {
    groups.has(Group::Staff)
}

/// Whether an account in `groups` has the metadata editor, so the bridge's header links to it.
///
/// A link, not a right: the editor decides who may see its pages.
#[must_use]
pub const fn has_editor_access(groups: Groups) -> bool {
    groups.has(Group::Depositor) || groups.has(Group::Rdu)
}

/// Who is asking. Built by identity, consumed by the bridge's extractor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Principal {
    /// The account's id, opaque to the bridge.
    pub account_id: String,
    /// The name, never the address: it is what the page shows.
    pub display_name: String,
    pub groups: Groups,
    /// The earlier of the session's absolute expiry and its idle deadline.
    pub signed_out_at: SystemTime,
}

/// The port could not answer: a storage error behind it. Callers fail closed.
#[derive(Debug)]
pub struct Unavailable(Box<dyn Error + Send + Sync>);

impl Unavailable {
    #[must_use]
    pub fn new(source: impl Error + Send + Sync + 'static) -> Self {
        Self(Box::new(source))
    }
}

/// The source's own message, because call sites log with `%error` and the text stays what the
/// storage error said.
impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The source's cause rather than the source itself, which `Display` already prints.
impl Error for Unavailable {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.0.source()
    }
}

/// Who a request's session belongs to.
pub trait Authenticator: Send + Sync {
    /// The signed-in account, or `None` when the request carries no live session.
    ///
    /// `cookie_headers` is every `Cookie` header value: HTTP/2 clients may split them. Touches the
    /// session's idle timer, which is identity's write on identity's table. Fails closed: a store
    /// that cannot answer is `None`, never a guess.
    fn authenticate<'a>(&'a self, cookie_headers: &'a [&'a str], now: SystemTime) -> PortFuture<'a, Option<Principal>>;
}

/// The names behind account ids.
pub trait Directory: Send + Sync {
    /// `(account_id, display_name)` for each id identity still knows. A removed account is absent,
    /// which is how the bridge tells it from a known one.
    fn display_names<'a>(
        &'a self,
        account_ids: &'a [String],
    ) -> PortFuture<'a, Result<Vec<(String, String)>, Unavailable>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bridge_rights_every_group_combination_granted_exactly_with_staff() {
        // The two sets with `rdu` but not `staff` never come from identity; they pin that no
        // right is keyed on `rdu`.
        let all = [Group::Depositor, Group::Staff, Group::Rdu];
        for bits in 0..8u8 {
            let groups: Groups = all
                .into_iter()
                .enumerate()
                .filter(|(index, _)| bits & (1 << index) != 0)
                .map(|(_, group)| group)
                .collect();
            let staff = groups.has(Group::Staff);
            assert_eq!(may_see_bridge(groups), staff, "may_see_bridge for `{groups}`");
            assert_eq!(may_refresh(groups), staff, "may_refresh for `{groups}`");
            assert_eq!(may_override(groups), staff, "may_override for `{groups}`");
        }
    }

    #[test]
    fn test_has_editor_access_every_group_combination_yes_exactly_with_depositor_or_rdu() {
        let all = [Group::Depositor, Group::Staff, Group::Rdu];
        for bits in 0..8u8 {
            let groups: Groups = all
                .into_iter()
                .enumerate()
                .filter(|(index, _)| bits & (1 << index) != 0)
                .map(|(_, group)| group)
                .collect();
            let expected = groups.has(Group::Depositor) || groups.has(Group::Rdu);
            assert_eq!(has_editor_access(groups), expected, "has_editor_access for `{groups}`");
        }
    }

    #[test]
    fn test_groups_display_joins_the_held_groups() {
        let groups: Groups = [Group::Rdu, Group::Staff].into_iter().collect();
        assert_eq!(groups.to_string(), "staff+rdu");
        let all: Groups = [Group::Rdu, Group::Depositor, Group::Staff].into_iter().collect();
        assert_eq!(all.to_string(), "depositor+staff+rdu");
        assert_eq!(Groups::default().to_string(), "");
    }
}
