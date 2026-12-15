//! The persons and organizations a project's fields refer to by id.
//!
//! `contactPoint`, `attributions[].contributor` and `funding[].funders` hold
//! ids, so a form has to resolve one to a name and a submission naming one has
//! to be checked against what exists. Read-only. Loaded per `EditorState` rather
//! than through `dpe-core`'s process-wide `OnceLock` caches, under which two
//! tests with different fixtures see each other's entities.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use shared_metadata::{Organization, Person};

use crate::proposals::{entity_id_number, EntityProposal, ProposalKind};
use crate::published::LoadError;

/// One agent as a form needs it: the id it is stored as, and a name to show.
///
/// Do not split this into an enum per kind: every consumer needs the same
/// fields from both, so a variant per kind buys a match at each call site and
/// no invariant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// `person-001`, `organization-008`.
    pub id: String,
    /// What a reader is shown.
    pub label: String,
    pub kind: AgentKind,
    /// One line telling two agents of one name apart: a person's affiliation organisations, an
    /// organisation's alternative name. `None` where there is nothing to say.
    pub detail: Option<String>,
}

/// Which set an agent came from.
///
/// Carried rather than inferred from the id prefix, which is only a filename convention in the
/// committed data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AgentKind {
    Person,
    Organization,
}

impl AgentKind {
    /// The word shown beside an agent, so a list mixing both says which is which — an
    /// organization's name can read like a person's.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Organization => "Organisation",
        }
    }
}

impl From<AgentKind> for ProposalKind {
    fn from(kind: AgentKind) -> Self {
        match kind {
            AgentKind::Person => Self::Person,
            AgentKind::Organization => Self::Organization,
        }
    }
}

/// The persons and organizations available to refer to, keyed by id.
///
/// A `BTreeMap` so iteration is id order: an option order that depended on directory listing would
/// give a different page every restart and a different snapshot every test run.
#[derive(Debug, Default)]
pub struct Agents {
    by_id: BTreeMap<String, Agent>,
    /// Each entity's file body, verbatim.
    ///
    /// Kept whole because accepting a `change` proposal writes its payload as
    /// the entity file, and a payload seeded with only the members a form
    /// renders drops the rest silently. Also the published side
    /// [`crate::proposals::check_organization`] compares an address against.
    bodies: BTreeMap<String, serde_json::Value>,
}

impl Agents {
    /// Read the `*.json` files in both directories into one set.
    ///
    /// Always together: every field that may refer to a person may refer to an
    /// organization. A missing directory is one error and an empty set.
    #[must_use]
    pub fn load_from(persons: &Path, organizations: &Path) -> (Self, Vec<LoadError>) {
        let mut by_id = BTreeMap::new();
        let mut bodies = BTreeMap::new();
        let mut affiliations = BTreeMap::new();
        let mut errors = Vec::new();
        for (dir, kind) in [(persons, AgentKind::Person), (organizations, AgentKind::Organization)] {
            read_agents_into(dir, kind, &mut by_id, &mut bodies, &mut affiliations, &mut errors);
        }
        // Only now: a person's affiliations name organizations that may load after it.
        for (id, ids) in &affiliations {
            let detail = affiliation_detail(ids, |organization| {
                by_id
                    .get(organization)
                    .filter(|agent| agent.kind == AgentKind::Organization)
                    .map(|agent| agent.label.clone())
            });
            if let Some(agent) = by_id.get_mut(id) {
                agent.detail = detail;
            }
        }
        (Self { by_id, bodies }, errors)
    }

    /// One agent, or `None` for an id nothing holds.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Agent> {
        self.by_id.get(id)
    }

    /// Whether this id refers to something that exists.
    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        self.by_id.contains_key(id)
    }

    /// One entity's file body, verbatim, or `None` for an id nothing holds.
    /// Callers wanting a proposal payload want [`Self::seed_payload`]: this one
    /// still carries `id`, which a payload must not.
    #[must_use]
    pub fn body(&self, id: &str) -> Option<&serde_json::Value> {
        self.bodies.get(id)
    }

    /// One entity's body as a proposal payload: the file body with `id` removed.
    ///
    /// `EntityProposal::payload` must not carry `id`, which lives in `entity_id`,
    /// the column the allocator and the uniqueness index work on. Stripped here
    /// so no call site forgets.
    #[must_use]
    pub fn seed_payload(&self, id: &str) -> Option<serde_json::Value> {
        let mut body = self.bodies.get(id)?.clone();
        if let Some(members) = body.as_object_mut() {
            members.remove("id");
        }
        Some(body)
    }

    /// Every agent, in id order.
    pub fn all(&self) -> impl Iterator<Item = &Agent> {
        self.by_id.values()
    }

    /// The highest id number this store holds for `kind`, or `0` where it holds none.
    ///
    /// The `published_floor` argument
    /// [`EntityProposalRepository::create_new`](crate::repository::EntityProposalRepository::create_new)
    /// takes, since that layer cannot see this store. Delegates to
    /// [`entity_id_number`] so the two cannot disagree on an id's shape.
    #[must_use]
    pub fn highest_id_number(&self, kind: ProposalKind) -> u32 {
        self.by_id.keys().filter_map(|id| entity_id_number(kind, id)).max().unwrap_or(0)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

/// Agent resolution for one project: the published store, plus that project's
/// own entity proposals.
///
/// A proposal is per-request database state and cannot live in [`Agents`]'s
/// snapshot. The snapshot is borrowed, not cloned: `EditorState` is cloned per
/// request, which is why [`Agents`] sits behind an `Arc`.
#[derive(Debug)]
pub struct AgentScope<'a> {
    published: &'a Agents,
    proposed: Vec<Agent>,
}

impl<'a> AgentScope<'a> {
    /// The published store alone, for a surface with no project in hand.
    #[must_use]
    pub fn published_only(published: &'a Agents) -> Self {
        Self { published, proposed: Vec::new() }
    }

    /// The published store plus the referenceable proposals among `proposals`.
    ///
    /// Only [`EntityProposal::is_referenceable`] proposals contribute, so a
    /// rejected or withdrawn entity does not resolve and the approval can refuse
    /// a project still naming it. A proposal whose payload does not parse
    /// contributes nothing either.
    #[must_use]
    pub fn with_proposals(published: &'a Agents, proposals: &[EntityProposal]) -> Self {
        let mut proposed: Vec<(Agent, Vec<String>)> = proposals
            .iter()
            .filter(|proposal| proposal.is_referenceable())
            .filter_map(proposed_agent)
            .collect();
        // After every proposal is parsed: a person may be affiliated with an organization proposed
        // later in the list.
        let organizations: BTreeMap<String, String> = proposed
            .iter()
            .filter(|(agent, _)| agent.kind == AgentKind::Organization)
            .map(|(agent, _)| (agent.id.clone(), agent.label.clone()))
            .collect();
        for (agent, ids) in &mut proposed {
            if agent.kind == AgentKind::Person {
                agent.detail = affiliation_detail(ids, |organization| {
                    organizations.get(organization).cloned().or_else(|| {
                        published
                            .get(organization)
                            .filter(|agent| agent.kind == AgentKind::Organization)
                            .map(|agent| agent.label.clone())
                    })
                });
            }
        }
        let proposed = proposed.into_iter().map(|(agent, _)| agent).collect();
        Self { published, proposed }
    }

    /// One agent, or `None` for an id nothing holds. The published store wins
    /// over a proposed one, so a `change` proposal shows the published name
    /// where the surface puts the proposed one beside it.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Agent> {
        self.published
            .get(id)
            .or_else(|| self.proposed.iter().find(|agent| agent.id == id))
    }

    /// One agent as its own project's proposal names it, ahead of the published
    /// store, so a renamed proposal shows its new name. Falls back to [`Self::get`].
    #[must_use]
    pub fn get_proposed_first(&self, id: &str) -> Option<&Agent> {
        self.proposed
            .iter()
            .find(|agent| agent.id == id)
            .or_else(|| self.published.get(id))
    }

    /// Whether this id refers to something that exists.
    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// The published entity's body, ignoring any proposal for it. Both callers
    /// want the published side: one seeds a `change` proposal from it, the other
    /// compares a proposed address against it, and a proposal must not
    /// grandfather itself.
    #[must_use]
    pub fn published_body(&self, id: &str) -> Option<&serde_json::Value> {
        self.published.body(id)
    }

    /// The published entity's body as a proposal payload — see [`Agents::seed_payload`].
    #[must_use]
    pub fn seed_payload(&self, id: &str) -> Option<serde_json::Value> {
        self.published.seed_payload(id)
    }

    /// Every agent: the published ones in id order, then the proposed ones the
    /// published store does not already answer for. Feeds [`Self::search`].
    ///
    /// The filter is [`Self::get`]'s precedence rule, so the listing and the
    /// lookup cannot disagree about a `change` proposal.
    pub fn all(&self) -> impl Iterator<Item = &Agent> {
        self.published
            .all()
            .chain(self.proposed.iter().filter(|agent| self.published.get(&agent.id).is_none()))
    }

    /// How many distinct agents this scope resolves.
    ///
    /// Counted through [`Self::all`] rather than by adding the two sides, which
    /// would double-count every `change` proposal.
    #[must_use]
    pub fn len(&self) -> usize {
        self.all().count()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.published.is_empty() && self.proposed.is_empty()
    }

    /// The agents whose name, id or detail contains `query`, case-insensitively, at most
    /// [`SEARCH_LIMIT`] of them, in [`Self::all`]'s order. Ids in `exclude` are not agents of this
    /// search: they count toward neither the cap nor the total.
    ///
    /// The id is matched too, so pasting one works, and the detail, so a person is found by an
    /// affiliation. Capped rather than paged: a
    /// query matching more than this has not been narrowed yet, and the count is
    /// reported so the form can say so. Paging a picker would need a per-row
    /// cursor that survives a re-render.
    #[must_use]
    pub fn search(&self, query: &str, exclude: &[&str]) -> AgentMatches<'_> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return AgentMatches { found: Vec::new(), total: 0 };
        }
        let mut matching: Vec<&Agent> = self
            .all()
            .filter(|agent| !exclude.contains(&agent.id.as_str()))
            .filter(|agent| {
                agent.label.to_lowercase().contains(&needle)
                    || agent.id.to_lowercase().contains(&needle)
                    || agent
                        .detail
                        .as_ref()
                        .is_some_and(|detail| detail.to_lowercase().contains(&needle))
            })
            .collect();
        let total = matching.len();
        matching.truncate(SEARCH_LIMIT);
        AgentMatches { found: matching, total }
    }
}

/// How many matches one agent picker offers at once. See [`AgentScope::search`].
pub const SEARCH_LIMIT: usize = 25;

/// What [`AgentScope::search`] found: the capped matches, and how many there
/// were in all, so the form can tell "no such person" from "too many to show".
#[derive(Debug)]
pub struct AgentMatches<'a> {
    found: Vec<&'a Agent>,
    total: usize,
}

impl<'a> AgentMatches<'a> {
    /// The matches to offer, at most [`SEARCH_LIMIT`].
    #[must_use]
    pub fn offered(&self) -> &[&'a Agent] {
        &self.found
    }

    /// How many matched in all, which may exceed what [`Self::offered`] returns.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.total
    }

    /// Whether the cap hid some of them.
    #[must_use]
    pub const fn truncated(&self) -> bool {
        self.total > SEARCH_LIMIT
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.total == 0
    }
}

/// One proposal's [`Agent`] and, for a person, the affiliation ids its detail is resolved from
/// (empty for an organization), or `None` when its payload does not parse into the shape its
/// [`ProposalKind`] promises; the caller skips it, since a half-filled proposal is normal.
///
/// `entity_id` is written into the payload before parsing and overwrites any
/// `id` there, so the column stays authoritative.
fn proposed_agent(proposal: &EntityProposal) -> Option<(Agent, Vec<String>)> {
    let mut payload: serde_json::Value = serde_json::from_str(&proposal.payload).ok()?;
    payload
        .as_object_mut()?
        .insert("id".to_string(), serde_json::Value::String(proposal.entity_id.clone()));
    let (label, kind, detail, affiliations) = match proposal.kind {
        ProposalKind::Person => {
            let person: Person = serde_json::from_value(payload).ok()?;
            (person_label(&person), AgentKind::Person, None, person.affiliations)
        }
        ProposalKind::Organization => {
            let organization: Organization = serde_json::from_value(payload).ok()?;
            let detail = organization_detail(&organization);
            (organization.name, AgentKind::Organization, detail, Vec::new())
        }
    };
    Some((Agent { id: proposal.entity_id.clone(), label, kind, detail }, affiliations))
}

/// The [`Agent`] a proposal's own payload names, whatever its status, or `None` when the payload
/// does not parse. Unlike [`AgentScope`], which resolves only referenceable proposals, a withdrawn
/// or rejected proposal still names its agent here.
#[must_use]
pub fn proposal_agent(proposal: &EntityProposal) -> Option<Agent> {
    proposed_agent(proposal).map(|(agent, _)| agent)
}

/// Read one directory of agents of one kind, adding an error per file that did not load and per id
/// already held.
fn read_agents_into(
    dir: &Path,
    kind: AgentKind,
    by_id: &mut BTreeMap<String, Agent>,
    bodies: &mut BTreeMap<String, serde_json::Value>,
    affiliations: &mut BTreeMap<String, Vec<String>>,
    errors: &mut Vec<LoadError>,
) {
    let paths = match read_dir_sorted(dir) {
        Ok(paths) => paths,
        Err(message) => {
            errors.push(LoadError::Directory { path: dir.to_path_buf(), message });
            return;
        }
    };
    for file in paths {
        match read_agent(&file, kind) {
            Ok((agent, _, _)) if by_id.contains_key(&agent.id) => errors.push(LoadError::File {
                path: file,
                message: format!("{} is already loaded; this file was ignored", agent.id),
            }),
            Ok((agent, body, person_affiliations)) => {
                if kind == AgentKind::Person {
                    affiliations.insert(agent.id.clone(), person_affiliations);
                }
                bodies.insert(agent.id.clone(), body);
                by_id.insert(agent.id.clone(), agent);
            }
            Err(message) => errors.push(LoadError::File { path: file, message }),
        }
    }
}

/// The `*.json` files directly under `dir`, sorted, so which of two files claiming one id wins does
/// not depend on directory order.
fn read_dir_sorted(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    Ok(paths)
}

/// One agent, the file body it came from and, for a person, its affiliation ids.
///
/// The body is returned beside the parsed agent rather than re-read later: this function already
/// holds the bytes, and a second read could see a different file. The affiliations are returned
/// rather than resolved because the organizations are not all loaded yet.
fn read_agent(path: &Path, kind: AgentKind) -> Result<(Agent, serde_json::Value, Vec<String>), String> {
    let json = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let body: serde_json::Value = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    match kind {
        AgentKind::Person => {
            let person: Person = serde_json::from_str(&json).map_err(|error| error.to_string())?;
            let label = person_label(&person);
            Ok((Agent { label, id: person.id, kind, detail: None }, body, person.affiliations))
        }
        AgentKind::Organization => {
            let organization: Organization = serde_json::from_str(&json).map_err(|error| error.to_string())?;
            let detail = organization_detail(&organization);
            Ok((
                Agent { label: organization.name, id: organization.id, kind, detail },
                body,
                Vec::new(),
            ))
        }
    }
}

/// A person's name as one line: given names then family names, in the order the file lists them.
///
/// Both members are `Vec<String>` on the contract, so joining is the only faithful rendering. A
/// person with neither falls back to the id, because a blank option in a picker is unselectable.
fn person_label(person: &Person) -> String {
    let name = person
        .given_names
        .iter()
        .chain(person.family_names.iter())
        .map(String::as_str)
        .collect::<Vec<&str>>()
        .join(" ");
    if name.trim().is_empty() {
        person.id.clone()
    } else {
        name
    }
}

/// An organization's alternative name: the English one, else the first, `None` when none is
/// non-blank.
fn organization_detail(organization: &Organization) -> Option<String> {
    let names = organization.alternative_name.as_ref()?;
    let present = |name: &&String| !name.trim().is_empty();
    let name = names.get("en").filter(present).or_else(|| names.values().find(present))?;
    Some(name.trim().to_string())
}

/// The labels of the organizations `ids` name, in `ids`' order, joined into one line; an id
/// `label_of` cannot resolve is skipped and none resolving is `None`.
fn affiliation_detail(ids: &[String], label_of: impl Fn(&str) -> Option<String>) -> Option<String> {
    let labels: Vec<String> = ids.iter().filter_map(|id| label_of(id)).collect();
    (!labels.is_empty()).then(|| labels.join(", "))
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};
    use uuid::Uuid;

    use super::*;
    use crate::proposals::{ProposalOperation, ProposalStatus};

    fn data_dir() -> PathBuf {
        crate::checkout_dpe_data_dir()
    }

    /// The `*.json` files directly under `dir`.
    fn json_files_in(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .expect("a data directory should be readable")
            .flatten()
            .filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("json"))
            .count()
    }

    /// Persons plus organizations in the committed store.
    /// A person id far beyond the committed store, so a proposal under it is never
    /// shadowed by a published person, however far the corpus grows.
    const UNPUBLISHED_PERSON: &str = "person-999999";

    fn committed_total() -> usize {
        let dir = data_dir();
        json_files_in(&dir.join("persons")) + json_files_in(&dir.join("organizations"))
    }

    fn committed() -> (Agents, Vec<LoadError>) {
        let dir = data_dir();
        Agents::load_from(&dir.join("persons"), &dir.join("organizations"))
    }

    #[test]
    fn the_committed_entity_store_loads_without_errors() {
        let (agents, errors) = committed();
        assert!(errors.is_empty(), "{errors:?}");
        // A count rather than "not empty": a loader that silently read half the store shows up as
        // ids the form cannot resolve, which reads like a data problem.
        assert_eq!(
            agents.len(),
            committed_total(),
            "persons plus organizations in the committed store"
        );
    }

    #[test]
    fn a_search_matches_a_name_and_an_id_and_never_the_whole_store() {
        let (agents, _) = committed();
        let scope = AgentScope::published_only(&agents);

        let by_name = scope.search("dokumentationsbibliothek", &[]);
        assert!(!by_name.is_empty(), "a committed organisation is named this");
        assert!(
            by_name.offered().iter().any(|agent| agent.id == "organization-008"),
            "{:?}",
            by_name.offered()
        );

        // Case-insensitively, and by id too, so pasting one still works.
        assert_eq!(scope.search("ORGANIZATION-008", &[]).offered().len(), 1);

        // A blank query is a picker nobody has searched yet, not "everything".
        assert!(scope.search("", &[]).is_empty());
        assert!(scope.search("   ", &[]).is_empty());

        // A query that matches half the store is capped, and says so, rather than rendering a
        // `<select>` of hundreds. "a" appears in almost every name.
        let broad = scope.search("a", &[]);
        assert!(broad.truncated(), "{} matches", broad.total());
        assert_eq!(broad.offered().len(), SEARCH_LIMIT);
        assert!(broad.total() > SEARCH_LIMIT);
    }

    #[test]
    fn an_excluded_agent_counts_toward_neither_the_cap_nor_the_total() {
        let (agents, _) = committed();
        let scope = AgentScope::published_only(&agents);
        let broad = scope.search("a", &[]);
        let first: Vec<&str> = broad.offered().iter().take(3).map(|agent| agent.id.as_str()).collect();

        let narrowed = scope.search("a", &first);
        assert_eq!(narrowed.total(), broad.total() - first.len());
        assert_eq!(narrowed.offered().len(), SEARCH_LIMIT, "the cap refills from further down");
        assert!(narrowed.offered().iter().all(|agent| !first.contains(&agent.id.as_str())));

        let only = scope.search("ORGANIZATION-008", &["organization-008"]);
        assert!(only.is_empty());
    }

    #[test]
    fn every_id_the_committed_projects_refer_to_resolves() {
        // The property the form and the submit check both rest on: a reference that does not
        // resolve renders as a bare id and is refused on the next submit of a project
        // nobody edited.
        let (agents, _) = committed();
        let (published, errors) = crate::published::PublishedProjects::load_from(&data_dir().join("projects"));
        assert!(errors.is_empty(), "{errors:?}");

        let mut unresolved: Vec<String> = Vec::new();
        for summary in published.summaries() {
            let project = published.get(summary.shortcode).expect("a summary names a loaded project");
            let mut ids: Vec<&str> = Vec::new();
            ids.extend(project.contact_point.iter().flatten().map(String::as_str));
            ids.extend(project.attributions.iter().map(|a| a.contributor.as_str()));
            if let shared_metadata::project::Funding::Grants(grants) = &project.funding {
                ids.extend(grants.iter().flat_map(|grant| grant.funders.iter().map(String::as_str)));
            }
            for id in ids {
                if !agents.has(id) {
                    unresolved.push(format!("{}: {id}", summary.shortcode));
                }
            }
        }
        assert!(
            unresolved.is_empty(),
            "committed references that do not resolve: {unresolved:?}"
        );
    }

    #[test]
    fn a_person_and_an_organization_both_resolve_to_a_readable_label() {
        let (agents, _) = committed();
        let person = agents.get("person-001").expect("person-001 is committed");
        assert_eq!(person.kind, AgentKind::Person);
        assert_eq!(person.label, "Philippe Gonzalez");

        let organization = agents.get("organization-008").expect("organization-008 is committed");
        assert_eq!(organization.kind, AgentKind::Organization);
        assert_eq!(organization.label, "Dokumentationsbibliothek St. Moritz");
    }

    #[test]
    fn no_committed_agent_falls_back_to_its_id_for_a_label() {
        // The fallback exists because both name members are `Vec<String>` and could be empty; if it
        // fires for real data a picker shows `person-123` as an option.
        let (agents, _) = committed();
        let nameless: Vec<&str> = agents
            .all()
            .filter(|agent| agent.label == agent.id)
            .map(|agent| agent.id.as_str())
            .collect();
        assert!(nameless.is_empty(), "agents with no name: {nameless:?}");
    }

    #[test]
    fn highest_id_number_over_the_committed_store_matches_the_corpus_size() {
        // Same floors `proposals::tests` pins for `next_entity_id` against the identical corpus —
        // this is the value the server actually has in hand to pass as `published_floor`.
        let (agents, _) = committed();
        // Valid only because the committed ids are dense (no gaps): the highest
        // id number equals the file count.
        assert_eq!(
            agents.highest_id_number(ProposalKind::Person),
            json_files_in(&data_dir().join("persons")) as u32
        );
        assert_eq!(
            agents.highest_id_number(ProposalKind::Organization),
            json_files_in(&data_dir().join("organizations")) as u32
        );
    }

    #[test]
    fn highest_id_number_over_an_empty_store_is_zero() {
        let agents = Agents::default();
        assert_eq!(agents.highest_id_number(ProposalKind::Person), 0);
        assert_eq!(agents.highest_id_number(ProposalKind::Organization), 0);
    }

    #[test]
    fn a_missing_directory_is_one_error_and_an_empty_set() {
        let (agents, errors) = Agents::load_from(
            Path::new("/nonexistent-editor-data/persons"),
            Path::new("/nonexistent-editor-data/organizations"),
        );
        assert!(agents.is_empty());
        assert_eq!(errors.len(), 2, "one per subdirectory: {errors:?}");
    }

    #[test]
    fn an_unparsable_file_names_itself_and_the_rest_still_load() {
        let dir = std::env::temp_dir().join("editor-agents-partial");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("persons")).expect("subdir");
        std::fs::create_dir_all(dir.join("organizations")).expect("subdir");
        std::fs::write(dir.join("persons/broken.json"), "{ not json").expect("write");
        std::fs::write(
            dir.join("persons/person-9.json"),
            r#"{"id":"person-9","givenNames":["A"],"familyNames":["B"],"jobTitles":[]}"#,
        )
        .expect("write");

        let (agents, errors) = Agents::load_from(&dir.join("persons"), &dir.join("organizations"));
        assert_eq!(agents.len(), 1, "the good file still loaded");
        assert!(agents.has("person-9"));
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].to_string().contains("broken.json"), "{}", errors[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn entity_proposal(
        kind: ProposalKind,
        operation: ProposalOperation,
        entity_id: &str,
        payload: &str,
        status: ProposalStatus,
    ) -> EntityProposal {
        EntityProposal {
            id: Uuid::nil(),
            shortcode: "0801".to_string(),
            entity_id: entity_id.to_string(),
            kind,
            operation,
            payload: payload.to_string(),
            status,
            decision: None,
            proposed_by: None,
            created_at: DateTime::<Utc>::MIN_UTC,
            updated_at: DateTime::<Utc>::MIN_UTC,
            decided_by: None,
            decided_at: None,
            retired_at: None,
        }
    }

    #[test]
    fn proposal_agent_names_a_withdrawn_proposal_that_the_scope_does_not_resolve() {
        let payload = r#"{"givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[]}"#;
        let proposal = entity_proposal(
            ProposalKind::Person,
            ProposalOperation::New,
            UNPUBLISHED_PERSON,
            payload,
            ProposalStatus::Withdrawn,
        );
        let agent = proposal_agent(&proposal).expect("the payload parses");
        assert_eq!(agent.id, UNPUBLISHED_PERSON);
        assert_eq!(agent.label, "Ada Lovelace");
        assert_eq!(agent.kind, AgentKind::Person);
        assert_eq!(agent.detail, None);
    }

    #[test]
    fn proposal_agent_is_none_for_a_payload_that_does_not_parse() {
        let proposal = entity_proposal(
            ProposalKind::Person,
            ProposalOperation::New,
            UNPUBLISHED_PERSON,
            r#"{"givenNames":"not a list"}"#,
            ProposalStatus::Withdrawn,
        );
        assert_eq!(proposal_agent(&proposal), None);
    }

    #[test]
    fn published_only_resolves_a_committed_id_and_reports_the_published_count() {
        let (agents, _) = committed();
        let scope = AgentScope::published_only(&agents);
        assert_eq!(
            scope.get("person-001").map(|agent| agent.label.as_str()),
            Some("Philippe Gonzalez")
        );
        assert_eq!(scope.len(), committed_total());
    }

    #[test]
    fn with_proposals_resolves_a_proposed_person_to_its_payload_label() {
        let (agents, _) = committed();
        let payload = r#"{"givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[]}"#;
        let proposal = entity_proposal(
            ProposalKind::Person,
            ProposalOperation::New,
            UNPUBLISHED_PERSON,
            payload,
            ProposalStatus::Submitted,
        );
        let scope = AgentScope::with_proposals(&agents, &[proposal]);
        assert_eq!(
            scope.get(UNPUBLISHED_PERSON).map(|agent| agent.label.as_str()),
            Some("Ada Lovelace")
        );
        assert_eq!(scope.len(), committed_total() + 1, "the proposed person is the only addition");
    }

    #[test]
    fn a_rejected_or_withdrawn_proposal_does_not_resolve() {
        let (agents, _) = committed();
        let payload = r#"{"givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[]}"#;
        for status in [ProposalStatus::Rejected, ProposalStatus::Withdrawn] {
            let proposal = entity_proposal(
                ProposalKind::Person,
                ProposalOperation::New,
                UNPUBLISHED_PERSON,
                payload,
                status,
            );
            let scope = AgentScope::with_proposals(&agents, &[proposal]);
            assert!(!scope.has(UNPUBLISHED_PERSON), "{status}");
        }
    }

    #[test]
    fn a_draft_submitted_or_accepted_proposal_resolves() {
        let (agents, _) = committed();
        let payload = r#"{"givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[]}"#;
        for status in [
            ProposalStatus::Draft,
            ProposalStatus::Submitted,
            ProposalStatus::Accepted,
        ] {
            let proposal = entity_proposal(
                ProposalKind::Person,
                ProposalOperation::New,
                UNPUBLISHED_PERSON,
                payload,
                status,
            );
            let scope = AgentScope::with_proposals(&agents, &[proposal]);
            assert!(scope.has(UNPUBLISHED_PERSON), "{status}");
        }
    }

    #[test]
    fn a_change_proposal_resolves_to_the_published_name_not_the_proposed_one() {
        let (agents, _) = committed();
        let payload = r#"{"name":"A Different Name","url":"https://example.org/"}"#;
        let proposal = entity_proposal(
            ProposalKind::Organization,
            ProposalOperation::Change,
            "organization-008",
            payload,
            ProposalStatus::Submitted,
        );
        let scope = AgentScope::with_proposals(&agents, &[proposal]);
        assert_eq!(
            scope.get("organization-008").map(|agent| agent.label.as_str()),
            Some("Dokumentationsbibliothek St. Moritz")
        );
    }

    #[test]
    fn a_change_proposal_does_not_offer_its_entity_twice_in_the_listing() {
        // The listing has to agree with the lookup: a change proposal names an id
        // the published store already holds.
        let (agents, _) = committed();
        let proposal = entity_proposal(
            ProposalKind::Organization,
            ProposalOperation::Change,
            "organization-008",
            r#"{"name":"A Different Name","url":"https://example.org/"}"#,
            ProposalStatus::Submitted,
        );
        let scope = AgentScope::with_proposals(&agents, &[proposal]);
        assert_eq!(scope.len(), committed_total(), "a change proposal adds no agent");
        assert_eq!(
            scope.all().filter(|agent| agent.id == "organization-008").count(),
            1,
            "organization-008 must be offered exactly once"
        );
    }

    #[test]
    fn the_entity_id_column_overrides_an_id_inside_the_payload() {
        // The payload must not carry `id` at all, but if one arrives it cannot
        // be allowed to win: the allocator and the uniqueness index work on
        // `entity_id`, so an entity resolving under a payload-supplied id would
        // be resolving under one nothing claimed.
        let (agents, _) = committed();
        let proposal = entity_proposal(
            ProposalKind::Person,
            ProposalOperation::New,
            UNPUBLISHED_PERSON,
            r#"{"id":"person-999","givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[]}"#,
            ProposalStatus::Submitted,
        );
        let scope = AgentScope::with_proposals(&agents, &[proposal]);
        assert!(scope.get(UNPUBLISHED_PERSON).is_some(), "the allocated id resolves");
        assert!(scope.get("person-999").is_none(), "the payload's id does not");
    }

    #[test]
    fn an_unparsable_proposal_payload_resolves_to_nothing_and_does_not_panic() {
        let (agents, _) = committed();
        for payload in ["{}", "not json"] {
            let proposal = entity_proposal(
                ProposalKind::Person,
                ProposalOperation::New,
                UNPUBLISHED_PERSON,
                payload,
                ProposalStatus::Submitted,
            );
            let scope = AgentScope::with_proposals(&agents, &[proposal]);
            assert!(!scope.has(UNPUBLISHED_PERSON), "{payload}");
            assert_eq!(scope.len(), committed_total());
        }
    }

    #[test]
    fn all_yields_the_published_agents_in_id_order_then_the_proposed_ones() {
        let (agents, _) = committed();
        let payload = r#"{"givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[]}"#;
        let proposal = entity_proposal(
            ProposalKind::Person,
            ProposalOperation::New,
            UNPUBLISHED_PERSON,
            payload,
            ProposalStatus::Submitted,
        );
        let scope = AgentScope::with_proposals(&agents, &[proposal]);
        let ids: Vec<&str> = scope.all().map(|agent| agent.id.as_str()).collect();
        // Boundary assertion rather than re-deriving the published set's own order, which
        // `the_committed_entity_store_loads_without_errors` and its siblings already pin.
        assert_eq!(ids.first(), Some(&"organization-001"));
        assert_eq!(ids.last(), Some(&UNPUBLISHED_PERSON));
    }

    /// A store in a fresh temp directory: `(persons, organizations)` file bodies by file name.
    fn store_in(name: &str, persons: &[(&str, &str)], organizations: &[(&str, &str)]) -> Agents {
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("persons")).expect("subdir");
        std::fs::create_dir_all(dir.join("organizations")).expect("subdir");
        for (file, body) in persons {
            std::fs::write(dir.join("persons").join(file), body).expect("write");
        }
        for (file, body) in organizations {
            std::fs::write(dir.join("organizations").join(file), body).expect("write");
        }
        let (agents, errors) = Agents::load_from(&dir.join("persons"), &dir.join("organizations"));
        assert!(errors.is_empty(), "{errors:?}");
        let _ = std::fs::remove_dir_all(&dir);
        agents
    }

    const ORGANIZATION_ONE: &str = r#"{"id":"organization-1","name":"Universität Basel","url":"https://example.org/","alternativeName":{"de":"Uni Basel","en":"University of Basel"}}"#;
    const ORGANIZATION_TWO: &str = r#"{"id":"organization-2","name":"ETH Zürich","url":"https://example.org/"}"#;
    const PERSON_AFFILIATED_WITH_BOTH: &str = r#"{"id":"person-1","givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[],"affiliations":["organization-2","organization-missing","organization-1"]}"#;

    #[test]
    fn a_published_persons_detail_names_its_affiliation_organizations_in_order() {
        let agents = store_in(
            "editor-agents-detail-person",
            &[
                ("person-1.json", PERSON_AFFILIATED_WITH_BOTH),
                (
                    "person-2.json",
                    r#"{"id":"person-2","givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[],"affiliations":["organization-missing"]}"#,
                ),
            ],
            &[
                ("organization-1.json", ORGANIZATION_ONE),
                ("organization-2.json", ORGANIZATION_TWO),
            ],
        );
        assert_eq!(
            agents.get("person-1").and_then(|agent| agent.detail.as_deref()),
            Some("ETH Zürich, Universität Basel"),
            "the person's order, the unresolvable id skipped"
        );
        assert_eq!(agents.get("person-2").expect("loaded").detail, None, "nothing resolves");
    }

    #[test]
    fn an_organizations_detail_is_its_english_alternative_name() {
        let agents = store_in(
            "editor-agents-detail-organization",
            &[],
            &[
                ("organization-1.json", ORGANIZATION_ONE),
                ("organization-2.json", ORGANIZATION_TWO),
                (
                    "organization-3.json",
                    r#"{"id":"organization-3","name":"C","url":"https://example.org/","alternativeName":{"de":"Dritte","fr":"Troisième"}}"#,
                ),
                (
                    "organization-4.json",
                    r#"{"id":"organization-4","name":"D","url":"https://example.org/","alternativeName":{"en":"  "}}"#,
                ),
            ],
        );
        let detail = |id: &str| agents.get(id).expect("loaded").detail.clone();
        assert_eq!(detail("organization-1").as_deref(), Some("University of Basel"));
        assert_eq!(
            detail("organization-3").as_deref(),
            Some("Dritte"),
            "no English: the first value"
        );
        assert_eq!(detail("organization-2"), None, "no alternative name");
        assert_eq!(detail("organization-4"), None, "a blank one");
    }

    #[test]
    fn a_blank_alternative_name_is_skipped_before_one_is_chosen() {
        let agents = store_in(
            "editor-agents-detail-blank",
            &[],
            &[(
                "organization-1.json",
                r#"{"id":"organization-1","name":"A","url":"https://example.org/","alternativeName":{"en":"  ","de":"Uni Basel"}}"#,
            )],
        );
        assert_eq!(
            agents.get("organization-1").and_then(|agent| agent.detail.as_deref()),
            Some("Uni Basel")
        );
    }

    #[test]
    fn a_search_for_an_affiliation_organizations_name_finds_the_person() {
        let agents = store_in(
            "editor-agents-detail-search",
            &[("person-1.json", PERSON_AFFILIATED_WITH_BOTH)],
            &[
                ("organization-1.json", ORGANIZATION_ONE),
                ("organization-2.json", ORGANIZATION_TWO),
            ],
        );
        let scope = AgentScope::published_only(&agents);
        let found = scope.search("eth zür", &[]);
        let ids: Vec<&str> = found.offered().iter().map(|agent| agent.id.as_str()).collect();
        // The organization itself matches by label, the person by detail, in `all`'s id order.
        assert_eq!(ids, ["organization-2", "person-1"]);
        assert!(scope
            .search("University of Basel", &[])
            .offered()
            .iter()
            .any(|agent| agent.id == "organization-1"));
    }

    #[test]
    fn a_proposed_person_carries_the_name_of_the_proposed_organization_it_is_affiliated_with() {
        let agents = store_in(
            "editor-agents-detail-proposed",
            &[],
            &[("organization-1.json", ORGANIZATION_ONE)],
        );
        let organization = entity_proposal(
            ProposalKind::Organization,
            ProposalOperation::New,
            "organization-417",
            r#"{"name":"Proposed Institute","url":"https://example.org/","alternativeName":{"en":"PI"}}"#,
            ProposalStatus::Submitted,
        );
        let person = entity_proposal(
            ProposalKind::Person,
            ProposalOperation::New,
            "person-417",
            r#"{"givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[],"affiliations":["organization-417","organization-1"]}"#,
            ProposalStatus::Submitted,
        );
        let scope = AgentScope::with_proposals(&agents, &[person, organization]);
        assert_eq!(
            scope.get("person-417").and_then(|agent| agent.detail.as_deref()),
            Some("Proposed Institute, Universität Basel"),
            "the proposed organization by its proposed name, the published one by its published name"
        );
        assert_eq!(
            scope.get("organization-417").and_then(|agent| agent.detail.as_deref()),
            Some("PI")
        );
    }
}
