//! Overrides of the allowlist for one running process: a [`Delta`], the rules
//! [`Allowlist::apply`] checks it against, and [`Overrides`], where the effective allowlist
//! differs from the environment's.

use std::collections::BTreeMap;

use shared_names::is_shortcode;

use crate::settings::{has_iiif_base, Allowlist, AllowlistEntry, ServerId, ServerSettings};

/// One change to the effective allowlist, its fields as a form sends them; [`Allowlist::apply`]
/// checks them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delta {
    /// Lists a project not on the allowlist, from `server`.
    Add { shortcode: String, server: String },
    /// Takes a project off the allowlist.
    Remove { shortcode: String },
    /// Moves a listed project to `server`.
    Server { shortcode: String, server: String },
}

impl Delta {
    #[must_use]
    pub fn shortcode(&self) -> &str {
        match self {
            Self::Add { shortcode, .. } | Self::Remove { shortcode } | Self::Server { shortcode, .. } => shortcode,
        }
    }
}

/// What a delta does to an allowlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// The allowlist with the delta applied.
    Changed(Allowlist),
    /// The delta changes nothing.
    Unchanged,
}

/// Why a delta is refused. The text, a sentence the page shows as it stands, quotes a shortcode or
/// server id only once it is checked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("The project is not a shortcode (four upper-case hexadecimal digits)")]
    Shortcode,
    #[error("The server is not a fully configured one")]
    UnknownServer,
    #[error("{shortcode} is on the allowlist already, from {server}")]
    Listed { shortcode: String, server: ServerId },
    #[error("{shortcode} is not on the allowlist")]
    NotListed { shortcode: String },
    #[error("Server `{server}` has no IIIF base, and project {shortcode} ships a file mapping")]
    NoIiifBase { server: ServerId, shortcode: String },
    #[error("The allowlist would be empty, and an empty allowlist removes nothing")]
    Empty,
}

impl Allowlist {
    /// This allowlist with `delta` applied, if `delta` is allowed: its shortcode well-formed and,
    /// for an add or a move, its server one of `servers` (the fully configured ones) and, when the
    /// project ships a file mapping (`ships_mapping`), one with an IIIF base; the result not empty.
    /// Only the entry `delta` touches is checked: every other one passed when it was listed.
    ///
    /// # Errors
    ///
    /// The first rule `delta` breaks.
    pub fn apply(
        &self,
        delta: &Delta,
        servers: &BTreeMap<ServerId, ServerSettings>,
        ships_mapping: bool,
    ) -> Result<Applied, Refusal> {
        let shortcode = delta.shortcode();
        if !is_shortcode(shortcode) {
            return Err(Refusal::Shortcode);
        }
        let listed = self.entries().iter().position(|entry| entry.shortcode == shortcode);
        let mut entries = self.entries().to_vec();
        match (delta, listed) {
            (Delta::Remove { .. }, None) => return Ok(Applied::Unchanged),
            (Delta::Remove { .. }, Some(index)) => {
                entries.remove(index);
                if entries.is_empty() {
                    return Err(Refusal::Empty);
                }
            }
            (Delta::Add { server, .. }, listed) => {
                let server = served_by(server, servers, ships_mapping, shortcode)?;
                match listed {
                    Some(index) if entries[index].server == server => return Ok(Applied::Unchanged),
                    Some(index) => {
                        let server = entries[index].server.clone();
                        return Err(Refusal::Listed { shortcode: shortcode.to_owned(), server });
                    }
                    None => entries.push(AllowlistEntry { shortcode: shortcode.to_owned(), server }),
                }
            }
            (Delta::Server { server, .. }, listed) => {
                let server = served_by(server, servers, ships_mapping, shortcode)?;
                match listed {
                    Some(index) if entries[index].server == server => return Ok(Applied::Unchanged),
                    Some(index) => entries[index].server = server,
                    None => return Err(Refusal::NotListed { shortcode: shortcode.to_owned() }),
                }
            }
        }
        Ok(Applied::Changed(Allowlist::new(entries)))
    }
}

/// The server `id` names, if it is fully configured and, for a project that ships a file mapping,
/// has an IIIF base.
fn served_by(
    id: &str,
    servers: &BTreeMap<ServerId, ServerSettings>,
    ships_mapping: bool,
    shortcode: &str,
) -> Result<ServerId, Refusal> {
    let server = ServerId::parse(id)
        .filter(|id| servers.contains_key(id))
        .ok_or(Refusal::UnknownServer)?;
    if ships_mapping && !has_iiif_base(servers, &server) {
        return Err(Refusal::NoIiifBase { server, shortcode: shortcode.to_owned() });
    }
    Ok(server)
}

/// Where an effective allowlist differs from the environment's, by shortcode: the server a project
/// is listed with, `None` for one taken off. It is kept minimal: a project listed as the
/// environment lists it has no entry, so an override undone leaves nothing behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides(BTreeMap<String, Option<ServerId>>);

impl Overrides {
    /// The differences of `effective` from `environment`.
    #[must_use]
    pub fn between(environment: &Allowlist, effective: &Allowlist) -> Self {
        let by_shortcode = |list: &Allowlist| -> BTreeMap<String, ServerId> {
            list.entries()
                .iter()
                .map(|entry| (entry.shortcode.clone(), entry.server.clone()))
                .collect()
        };
        let (environment, effective) = (by_shortcode(environment), by_shortcode(effective));
        let mut changes: BTreeMap<String, Option<ServerId>> = environment
            .keys()
            .filter(|shortcode| !effective.contains_key(*shortcode))
            .map(|shortcode| (shortcode.clone(), None))
            .collect();
        for (shortcode, server) in effective {
            if environment.get(&shortcode) != Some(&server) {
                changes.insert(shortcode, Some(server));
            }
        }
        Self(changes)
    }

    /// The effective allowlist: `environment` with these overrides applied.
    #[must_use]
    pub fn applied_to(&self, environment: &Allowlist) -> Allowlist {
        let kept = environment
            .entries()
            .iter()
            .filter(|entry| !self.0.contains_key(&entry.shortcode))
            .cloned();
        let changed = self.0.iter().filter_map(|(shortcode, server)| {
            let server = server.clone()?;
            Some(AllowlistEntry { shortcode: shortcode.clone(), server })
        });
        Allowlist::new(kept.chain(changed).collect())
    }

    /// Whether the effective allowlist is the environment's.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Each difference from `environment`, the allowlist these overrides were taken against, by
    /// shortcode.
    #[must_use]
    pub fn differences(&self, environment: &Allowlist) -> Vec<Difference> {
        self.0
            .iter()
            .map(|(shortcode, server)| {
                let listed = environment.entries().iter().find(|entry| &entry.shortcode == shortcode);
                let shortcode = shortcode.clone();
                match (listed, server) {
                    (_, None) => Difference::Removed { shortcode },
                    (Some(listed), Some(to)) => {
                        Difference::Moved { shortcode, from: listed.server.clone(), to: to.clone() }
                    }
                    (None, Some(server)) => Difference::Added { shortcode, server: server.clone() },
                }
            })
            .collect()
    }
}

/// One way an effective allowlist differs from the environment's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
    /// Listed, and not by the environment.
    Added { shortcode: String, server: ServerId },
    /// Listed by the environment, and taken off.
    Removed { shortcode: String },
    /// Listed by both, with another server.
    Moved { shortcode: String, from: ServerId, to: ServerId },
}
