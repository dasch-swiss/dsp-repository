//! The records identity persists: accounts, sessions and login codes.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use uuid::Uuid;

/// A group an account can be a member of. An account holds any combination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Depositor,
    Staff,
    Rdu,
}

impl Group {
    pub const ALL: [Self; 3] = [Self::Depositor, Self::Staff, Self::Rdu];

    /// The stored form. Pinned by a `CHECK` constraint in the schema, so this
    /// and the migration have to agree.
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

/// The groups an account belongs to.
///
/// [`Self::has`] is the only membership question, and it carries the one rule
/// between groups: RDU is a team of DaSCH members, so an account in `rdu` is
/// in `staff` whether or not `staff` is stored for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Groups(u8);

impl Groups {
    #[must_use]
    pub fn has(self, group: Group) -> bool {
        match group {
            Group::Staff => self.holds(Group::Staff) || self.holds(Group::Rdu),
            Group::Depositor | Group::Rdu => self.holds(group),
        }
    }

    /// Whether the account holds any right: it is in `rdu` or `depositor`. An account that is
    /// only Staff holds none. The one place that says which groups grant rights.
    #[must_use]
    pub fn holds_rights(self) -> bool {
        self.has(Group::Rdu) || self.has(Group::Depositor)
    }

    /// The set with `group` added. Adding `rdu` drops a held `staff`, so equal answers from
    /// [`Self::has`] are equal sets and [`Self::stored`] never writes the implied group.
    #[must_use]
    pub fn with(self, group: Group) -> Self {
        let bits = self.0 | group.bit();
        if bits & Group::Rdu.bit() == 0 {
            Self(bits)
        } else {
            Self(bits & !Group::Staff.bit())
        }
    }

    /// The groups stored for the account, without the ones [`Self::has`] implies.
    pub fn stored(self) -> impl Iterator<Item = Group> {
        Group::ALL.into_iter().filter(move |group| self.holds(*group))
    }

    const fn holds(self, group: Group) -> bool {
        self.0 & group.bit() != 0
    }
}

impl From<Group> for Groups {
    fn from(group: Group) -> Self {
        Self::default().with(group)
    }
}

impl FromIterator<Group> for Groups {
    fn from_iter<I: IntoIterator<Item = Group>>(groups: I) -> Self {
        groups.into_iter().fold(Self::default(), Self::with)
    }
}

/// A stored value outside the known set. Reachable only if the database is
/// edited by hand or a migration adds a variant the code does not know.
#[derive(Debug, thiserror::Error)]
#[error("unknown {kind} {value:?}")]
pub struct UnknownVariant {
    pub kind: &'static str,
    pub value: String,
}

impl FromStr for Group {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "depositor" => Ok(Self::Depositor),
            "staff" => Ok(Self::Staff),
            "rdu" => Ok(Self::Rdu),
            other => Err(UnknownVariant { kind: "group", value: other.to_string() }),
        }
    }
}

/// A person who can log in.
///
/// `email` is stored as entered and in plaintext: the application must read it
/// to send mail, so a key would sit beside the data. `email_normalized`,
/// lowercased, carries the uniqueness constraint and every lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub groups: Groups,
    /// Project shortcodes this user may reach as a depositor. Empty for an RDU
    /// member, who reaches every project.
    pub shortcodes: Vec<String>,
    /// Consecutive failed authentications **for the account**, not for a code.
    /// NIST SP 800-63B-4: "Generating a new authentication secret SHALL NOT
    /// reset the failed authentication count" — so this survives code
    /// invalidation and resend, and only a successful login clears it.
    pub failed_logins: u32,
    /// When [`Self::failed_logins`] last went up, and so when a lockout started.
    /// The counter alone cannot express a lockout that ends, since it resets only
    /// on success; throttling measures from this. Cleared with the counter.
    pub failed_login_at: Option<DateTime<Utc>>,
    /// When a login code was last issued, so RDU can answer "I never got a
    /// code" without an address reaching a log.
    pub last_code_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl User {
    /// The lookup and uniqueness key: `email` lowercased.
    ///
    /// `to_lowercase` rather than `to_ascii_lowercase`, so a non-ASCII address
    /// folds too. The whole address is folded: RFC 5321 makes the local part
    /// case-sensitive, but no provider does, and two spellings of one address
    /// would make "already taken" depend on how it was typed.
    #[must_use]
    pub fn normalize_email(email: &str) -> String {
        email.trim().to_lowercase()
    }

    /// This user's normalized address.
    #[must_use]
    pub fn email_normalized(&self) -> String {
        Self::normalize_email(&self.email)
    }
}

/// An authenticated session.
///
/// `id` is the opaque token carried by the cookie, not a UUID: how it is minted
/// is the auth layer's decision, and this layer only stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub user_id: Uuid,
    pub created_at: DateTime<Utc>,
    /// Advanced on use, for the idle timeout.
    pub last_seen_at: DateTime<Utc>,
    /// Absolute expiry, set at creation and never extended.
    pub expires_at: DateTime<Utc>,
}

/// A one-time login code.
///
/// Stored unhashed, deliberately: it lives ten minutes, and anyone who can read
/// this table already holds `sessions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginCode {
    pub id: Uuid,
    pub user_id: Uuid,
    pub code: String,
    /// Wrong entries against *this* code. Three invalidates it; the
    /// account-level counter that survives a resend is [`User::failed_logins`].
    pub attempts: u32,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// Set when the code is accepted. A code is usable once, for replay
    /// resistance (NIST SP 800-63B-4 §3.1.3.2).
    pub consumed_at: Option<DateTime<Utc>>,
    /// The opaque token held by the browser that asked for this code, and the
    /// only browser that may spend it.
    ///
    /// Blocks the attack email codes are most exposed to: triggering a login for
    /// the victim and spending the read-out code from another machine. `None`
    /// binds to no browser and can never be verified.
    pub browser_token: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_group_round_trips_through_its_stored_form() {
        for group in Group::ALL {
            assert_eq!(group.as_str().parse::<Group>().unwrap(), group);
        }
    }

    #[test]
    fn test_unknown_stored_variant_is_an_error_not_a_default() {
        assert!("admin".parse::<Group>().is_err());
    }

    #[test]
    fn test_groups_has_rdu_always_counts_as_staff() {
        for held in [
            vec![Group::Rdu],
            vec![Group::Rdu, Group::Depositor],
            vec![Group::Rdu, Group::Staff],
        ] {
            let groups: Groups = held.iter().copied().collect();
            assert!(groups.has(Group::Staff), "{held:?}");
            assert!(groups.holds_rights(), "{held:?}");
        }
    }

    #[test]
    fn test_groups_has_answers_only_what_is_held_or_implied() {
        let cases = [
            (vec![], [false, false, false]),
            (vec![Group::Depositor], [true, false, false]),
            (vec![Group::Staff], [false, true, false]),
            (vec![Group::Depositor, Group::Staff], [true, true, false]),
            (vec![Group::Rdu], [false, true, true]),
        ];
        for (held, expected) in cases {
            let groups: Groups = held.iter().copied().collect();
            assert_eq!(Group::ALL.map(|group| groups.has(group)), expected, "{held:?}");
        }
    }

    #[test]
    fn test_groups_holds_rights_only_in_rdu_or_depositor() {
        assert!(!Groups::from(Group::Staff).holds_rights());
        assert!(!Groups::default().holds_rights());
        assert!(Groups::from(Group::Depositor).with(Group::Staff).holds_rights());
        assert!(Groups::from(Group::Rdu).holds_rights());
    }

    #[test]
    fn test_groups_stored_leaves_out_the_implied_staff() {
        for order in [[Group::Staff, Group::Rdu], [Group::Rdu, Group::Staff]] {
            let groups: Groups = order.into_iter().collect();
            assert_eq!(groups.stored().collect::<Vec<_>>(), [Group::Rdu]);
            assert_eq!(groups, Groups::from(Group::Rdu), "equal answers from has are equal sets");
        }
        let groups: Groups = [Group::Depositor, Group::Staff, Group::Rdu].into_iter().collect();
        assert_eq!(groups.stored().collect::<Vec<_>>(), [Group::Depositor, Group::Rdu]);
    }

    #[test]
    fn test_normalize_email_folds_case_and_trims() {
        assert_eq!(User::normalize_email("  A.User@Example.TEST "), "a.user@example.test");
    }
}
