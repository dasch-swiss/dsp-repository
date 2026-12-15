//! The one read-only rendering of a stored value, as text: dispatched on the field's shape, with
//! agents named and no value summarised as a count. Its consumers are RDU's review page
//! ([`crate::pages::review`]), the depositor's locked, accepted and display-only fields
//! ([`super::widgets::stated`]), the list of values RDU changed before deciding
//! ([`crate::pages::section`]) and a read-only organisation address ([`crate::entity`]); a second
//! rendering would let them disagree on what a value says.

use editor_core::agents::AgentScope;
use editor_core::form::obligation::has_value;
use editor_core::form::registry::{self, source_label, Field};
use editor_core::form::{ChoiceSet, Shape};
use editor_core::multilingual::{as_multilingual, is_language_map, normalized_language_tag, DraftMultilingual};
use editor_core::proposals::ProposalKind;
use maud::{html, Markup};
use mosaic_tiles::link::link;
use serde_json::Value;
use shared_metadata::is_placeholder;

use crate::entity::{self, Precedence, ADDRESS_MEMBERS};

/// A grant's parts, as the funding control labels them too, so a grant reads as it was entered.
pub(crate) const FUNDER_LABEL: &str = "Funder";
pub(crate) const GRANT_NUMBER_LABEL: &str = "Grant number";
pub(crate) const GRANT_NAME_LABEL: &str = "Programme";
pub(crate) const GRANT_URL_LABEL: &str = "Link";

/// What is shown in place of a value the project does not have.
pub(crate) const NO_VALUE: &str = "Not set";

/// What a read-only value needs besides itself.
#[derive(Clone, Copy)]
pub(crate) struct Reading<'a> {
    /// Names the agents an id refers to. `None` renders an id bare, which is what a
    /// deployment with no data directory looks like.
    pub agents: Option<&'a AgentScope<'a>>,
    /// Which side of a `change` proposal names an agent: depositor views pass
    /// [`Precedence::Proposed`], RDU's review [`Precedence::Published`].
    pub precedence: Precedence,
    /// The ids of the elements naming the value, space-separated as `aria-labelledby`
    /// takes them. A value of several entries is a group they name; `None` renders the
    /// list without one.
    pub labelled_by: Option<&'a str>,
}

impl Reading<'_> {
    /// For a part of the value: only the outermost list is the labelled group.
    fn nested(self) -> Self {
        Self { labelled_by: None, ..self }
    }
}

/// The project member holding legal info, rendered by [`legal_info_display`].
const LEGAL_INFO: &str = "legalInfo";

/// The top-level project member the registry knows only by its two members.
pub(crate) const ACCESS_RIGHTS: &str = "accessRights";

/// What a project member is called: its registry label, the top-level `accessRights`
/// by its choice's label, any other member by its own name.
pub(crate) fn member_label(member: &str) -> &str {
    member_field(member).map_or(member, |field| field.label)
}

/// The registry field a project member stands for: its own, the top-level `accessRights` by its
/// choice, `None` for a member the registry does not know.
pub(crate) fn member_field(member: &str) -> Option<&'static Field> {
    match registry::field(member) {
        None if member == ACCESS_RIGHTS => registry::field(ACCESS_RIGHTS_CHOICE),
        found => found,
    }
}

/// The registry field holding the `accessRights` choice.
const ACCESS_RIGHTS_CHOICE: &str = "accessRights.accessRights";

/// What an agent id nothing holds is rendered with, after the id.
const AGENT_NOT_FOUND: &str = "(not found)";

/// A stored value, rendered for reading: dispatched on the field's `shape`, with
/// the members no shape describes (`legalInfo`, the top-level `accessRights`, an
/// organisation's `address`) picked out by name. A value that does not match its
/// shape, and a member with none, render structurally (text, list, members as a
/// definition list), so no value is ever summarised as a count.
///
/// A placeholder sentinel is not shown: `MISSING` and `CALCULATED` are filtered
/// out of DPE's UI and OAI-PMH output, so showing one here would present an
/// internal marker as a value.
pub(crate) fn read_only_value(
    shape: Option<Shape>,
    member: &str,
    value: Option<&Value>,
    reading: Reading<'_>,
) -> Markup {
    if member == LEGAL_INFO {
        return legal_info_display(value, reading.labelled_by);
    }
    let Some(value) = value.filter(|value| has_value(value)) else {
        return not_set();
    };
    match (shape, member) {
        (Some(shape), _) => shaped(shape, value, reading),
        (None, ACCESS_RIGHTS) => {
            let label = |id: &'static str| registry::field(id).map_or(id, |field| field.label);
            let known = [
                ("accessRights", label(ACCESS_RIGHTS_CHOICE)),
                ("embargoDate", label("accessRights.embargoDate")),
            ];
            members(value, &known, reading)
        }
        (None, entity::ADDRESS) => {
            let known: Vec<(&str, &str)> = ADDRESS_MEMBERS.iter().map(|member| (member.name, member.label)).collect();
            members(value, &known, reading)
        }
        (None, _) => structural(value, reading),
    }
}

/// A value read by its shape; `None` from a shape's reader means the value does
/// not match it, and it renders structurally instead.
fn shaped(shape: Shape, value: &Value, reading: Reading<'_>) -> Markup {
    let rendered = match shape {
        Shape::Text(_) | Shape::Choice(_) => value.as_str().map(text_value),
        Shape::Url(_) => value.as_str().map(text_value).or_else(|| reference(value)),
        Shape::Multilingual => language_map(value),
        Shape::StringList(ChoiceSet::Languages(_)) => entries(value, reading, |item| {
            item.as_str().map(|code| {
                html! {
                    (language_name(code.trim()))
                }
            })
        }),
        Shape::StringList(_) | Shape::StringRows => entries(value, reading, |item| item.as_str().map(text_value)),
        Shape::ReferenceRows(_) => entries(value, reading, reference),
        Shape::TextOrReferenceRows(_) => entries(value, reading, |item| reference(item).or_else(|| language_map(item))),
        Shape::MultilingualRows => entries(value, reading, language_map),
        Shape::PublicationRows => entries(value, reading, publication),
        Shape::FundingRows => entries(value, reading, |item| grant(item, reading)),
        Shape::AttributionRows => attributions(value, reading),
        Shape::AgentRows => agent_list(value, reading),
    };
    rendered.unwrap_or_else(|| structural(value, reading))
}

/// Any value by its JSON structure alone: a string as text, a language map by
/// language, a list as a list, an object as its members.
fn structural(value: &Value, reading: Reading<'_>) -> Markup {
    match value {
        Value::String(text) => text_value(text),
        Value::Number(_) | Value::Bool(_) => text_value(&value.to_string()),
        Value::Array(items) => {
            let shown = items
                .iter()
                .filter(|item| has_value(item))
                .map(|item| structural(item, reading.nested()))
                .collect();
            list(shown, reading.labelled_by)
        }
        Value::Object(_) if is_language_map(value) => language_list(&as_multilingual(value)),
        Value::Object(_) => members(value, &[], reading),
        Value::Null => not_set(),
    }
}

/// An object's members as a definition list: `known` first, in its order and under
/// its labels, then any other member under its own name.
fn members(value: &Value, known: &[(&str, &str)], reading: Reading<'_>) -> Markup {
    let Some(object) = value.as_object() else {
        return structural(value, reading);
    };
    let inner = reading.nested();
    let labelled = known.iter().filter_map(|(name, label)| Some((*label, object.get(*name)?)));
    let unknown = object
        .iter()
        .filter(|(name, _)| !known.iter().any(|(known, _)| known == name))
        .map(|(name, member)| (name.as_str(), member));
    let rows: Vec<(&str, Markup)> = labelled
        .chain(unknown)
        .filter(|(_, member)| has_value(member))
        .map(|(label, member)| (label, structural(member, inner)))
        .collect();
    definitions(&rows)
}

/// A list value's entries, each read by `read`, or `None` when the value is not a
/// list. An entry `read` does not recognise renders structurally.
fn entries(value: &Value, reading: Reading<'_>, read: impl Fn(&Value) -> Option<Markup>) -> Option<Markup> {
    let shown = value
        .as_array()?
        .iter()
        .filter(|item| has_value(item))
        .map(|item| read(item).unwrap_or_else(|| structural(item, reading.nested())))
        .collect();
    Some(list(shown, reading.labelled_by))
}

/// Contributors, each named with their roles.
fn attributions(value: &Value, reading: Reading<'_>) -> Option<Markup> {
    let items: Vec<&Value> = value.as_array()?.iter().filter(|item| has_value(item)).collect();
    let names = named(items.iter().map(|item| contributor(item)).collect(), reading);
    let shown = items
        .iter()
        .zip(names)
        .map(|(item, name)| {
            let Some(name) = name else {
                return structural(item, reading.nested());
            };
            let roles: Vec<&str> = item
                .get("contributorType")
                .and_then(Value::as_array)
                .map(|roles| {
                    roles
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|role| !role.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            html! {
                span class="text-neutral-900" { (name) }
                @if !roles.is_empty() {
                    span class="text-neutral-600" { ": " (roles.join(", ")) }
                }
            }
        })
        .collect();
    Some(list(shown, reading.labelled_by))
}

/// A contributor's id; a placeholder counts as none, so the entry is not named after it.
fn contributor(item: &Value) -> Option<&str> {
    item.get("contributor")
        .and_then(Value::as_str)
        .filter(|id| is_shown(id))
        .map(str::trim)
}

/// Agent ids, each named.
fn agent_list(value: &Value, reading: Reading<'_>) -> Option<Markup> {
    let items: Vec<&Value> = value.as_array()?.iter().filter(|item| has_value(item)).collect();
    let names = named(items.iter().map(|item| item.as_str().map(str::trim)).collect(), reading);
    let shown = items
        .iter()
        .zip(names)
        .map(|(item, name)| match name {
            Some(name) => html! {
                (name)
            },
            None => structural(item, reading.nested()),
        })
        .collect();
    Some(list(shown, reading.labelled_by))
}

/// [`agent_names`] for entries that may not hold an id: one answer per entry, in
/// order, `None` where the entry held none.
fn named(ids: Vec<Option<&str>>, reading: Reading<'_>) -> Vec<Option<String>> {
    let held: Vec<&str> = ids.iter().flatten().copied().collect();
    let mut names = agent_names(&held, reading).into_iter();
    ids.iter().map(|id| id.and_then(|_| names.next())).collect()
}

/// What each id is called, in order, through [`entity::entity_labels`] so two equal
/// names are told apart. Each entity is labelled once: one agent in two entries
/// (two attributions of one person) is not a collision, so it gets no id. An id
/// nothing holds is named as such; with no scope, every id is shown as it is.
fn agent_names(ids: &[&str], reading: Reading<'_>) -> Vec<String> {
    let Some(scope) = reading.agents else {
        return ids.iter().map(|id| (*id).to_string()).collect();
    };
    let mut found: Vec<(ProposalKind, &str)> = Vec::new();
    for id in ids {
        if found.iter().any(|(_, seen)| seen == id) {
            continue;
        }
        if let Some(agent) = entity::find_agent(scope, id, reading.precedence) {
            found.push((ProposalKind::from(agent.kind), id));
        }
    }
    let labels = entity::entity_labels(found.iter().copied(), Some(scope), reading.precedence);
    ids.iter()
        .map(|id| match found.iter().position(|(_, seen)| seen == id) {
            Some(at) => labels[at].clone(),
            None => format!("{id} {AGENT_NOT_FOUND}"),
        })
        .collect()
}

/// One grant: its funders by name, its number, programme and link; `None` for an
/// object holding none of them, so its other members are still shown.
fn grant(item: &Value, reading: Reading<'_>) -> Option<Markup> {
    let grant = item.as_object()?;
    let funders: Vec<&str> = grant
        .get("funders")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .filter(|id| is_shown(id))
                .map(str::trim)
                .collect()
        })
        .unwrap_or_default();
    let mut rows: Vec<(&str, Markup)> = Vec::new();
    if !funders.is_empty() {
        rows.push((
            FUNDER_LABEL,
            html! {
                (agent_names(&funders, reading).join(", "))
            },
        ));
    }
    for (member, label) in [
        ("number", GRANT_NUMBER_LABEL),
        ("name", GRANT_NAME_LABEL),
        ("url", GRANT_URL_LABEL),
    ] {
        if let Some(text) = grant.get(member).and_then(Value::as_str).filter(|text| is_shown(text)) {
            rows.push((label, link_or_text(text)));
        }
    }
    (!rows.is_empty()).then(|| definitions(&rows))
}

/// A citation and its persistent identifier.
fn publication(item: &Value) -> Option<Markup> {
    let text = item.get("text")?.as_str()?;
    let pid = item
        .get("pid")
        .and_then(|pid| pid.get("url"))
        .and_then(Value::as_str)
        .filter(|pid| is_shown(pid));
    Some(html! {
        p class="whitespace-pre-line break-words text-neutral-900" { (text) }
        @if let Some(pid) = pid {
            p class="text-sm" { (link_or_text(pid)) }
        }
    })
}

/// An authority reference: what it is shown as, its link and its source; `None` when it shows
/// neither text nor link, so a bare source is not rendered as a reference to nothing.
fn reference(item: &Value) -> Option<Markup> {
    let url = item.get("url")?.as_str()?;
    let text = item.get("text").and_then(Value::as_str).filter(|text| is_shown(text));
    if text.is_none() && !is_shown(url) {
        return None;
    }
    let source = item.get("type").and_then(Value::as_str).filter(|source| is_shown(source));
    Some(html! {
        span class="flex flex-wrap items-baseline gap-x-2" {
            @if let Some(text) = text {
                span class="text-neutral-900" { (text) }
            }
            @if is_shown(url) { (link_or_text(url)) }
            @if let Some(source) = source {
                span class="text-sm text-neutral-600" { "(" (source_label(source)) ")" }
            }
        }
    })
}

fn language_map(item: &Value) -> Option<Markup> {
    is_language_map(item).then(|| language_list(&as_multilingual(item)))
}

/// A list of entries, as a group the field's label names where there is one.
fn list(entries: Vec<Markup>, labelled_by: Option<&str>) -> Markup {
    if entries.is_empty() {
        return not_set();
    }
    html! {
        div role=[labelled_by.map(|_| "group")] aria-labelledby=[labelled_by] {
            ul class="flex flex-col gap-2" {
                @for entry in entries {
                    li class="break-words" { (entry) }
                }
            }
        }
    }
}

/// Labelled parts of one value, as [`legal_info_entry`] lays them out.
fn definitions(rows: &[(&str, Markup)]) -> Markup {
    if rows.is_empty() {
        return not_set();
    }
    html! {
        dl class=(DEFINITIONS) {
            @for (label, value) in rows {
                dt class="text-sm font-bold text-neutral-600" { (label) }
                dd class="break-words text-neutral-900" { (value) }
            }
        }
    }
}

const DEFINITIONS: &str = "grid grid-cols-1 sm:grid-cols-[10rem_minmax(0,1fr)] gap-x-3 gap-y-1";

/// A text value for reading: a link where it is a web address, "Not set" where it
/// is empty or a placeholder.
pub(crate) fn text_value(text: &str) -> Markup {
    if !is_shown(text) {
        return not_set();
    }
    if is_web_address(text.trim()) {
        return html! {
            p { (link_or_text(text)) }
        };
    }
    html! {
        p class="whitespace-pre-line break-words text-neutral-900" { (text) }
    }
}

/// A link only when the text is a web address: a stored value is not trusted to
/// be one, and `javascript:` in an `href` would run.
fn link_or_text(text: &str) -> Markup {
    let text = text.trim();
    if is_web_address(text) {
        html! {
            span class="break-all" { (link(text, text).rel("noopener noreferrer")) }
        }
    } else {
        html! {
            span class="break-words" { (text) }
        }
    }
}

fn is_web_address(text: &str) -> bool {
    (text.starts_with("https://") || text.starts_with("http://")) && !text.contains(char::is_whitespace)
}

fn not_set() -> Markup {
    html! {
        p class="italic text-neutral-600" { (NO_VALUE) }
    }
}

const LICENCE_URI: &str = "Licence URI";

/// The licence, copyright holder and authorship of each legal-info entry, read-only.
///
/// Members are read from the JSON rather than through `LegalInfo`, which fails a
/// whole entry on one missing member and would make it vanish.
fn legal_info_display(value: Option<&Value>, labelled_by: Option<&str>) -> Markup {
    let entries: Vec<Vec<(&str, String)>> = match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter(|item| item.as_object().is_some_and(|members| !members.is_empty()))
            .map(legal_info_rows)
            .collect(),
        _ => Vec::new(),
    };
    html! {
        div role=[labelled_by.map(|_| "group")] aria-labelledby=[labelled_by] {
            @if entries.is_empty() {
                p class="italic text-neutral-600" { (NO_VALUE) }
            } @else if entries.len() == 1 { (legal_info_entry(&entries[0], 1)) } @else {
                ul class="flex flex-col gap-3" {
                    @for (index, rows) in entries.iter().enumerate() {
                        li class="border-t border-neutral-300 pt-3 first:border-t-0 first:pt-0" {
                            (legal_info_entry(rows, index + 1))
                        }
                    }
                }
            }
        }
    }
}

fn legal_info_rows(item: &Value) -> Vec<(&'static str, String)> {
    let license = item.get("license");
    let from_license = |key: &str| license.and_then(|license| member_text(license, key));
    let authorship = item.get("authorship").and_then(Value::as_array).map(|names| {
        names
            .iter()
            .filter_map(Value::as_str)
            .filter(|name| is_shown(name))
            .collect::<Vec<_>>()
            .join(", ")
    });
    [
        ("Licence", from_license("licenseIdentifier")),
        ("Licence date", from_license("licenseDate")),
        (LICENCE_URI, from_license("licenseURI")),
        ("Copyright holder", member_text(item, "copyrightHolder")),
        ("Authorship", authorship.filter(|names| !names.is_empty())),
    ]
    .into_iter()
    .filter_map(|(label, text)| Some((label, text?)))
    .collect()
}

fn member_text(parent: &Value, key: &str) -> Option<String> {
    parent
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| is_shown(text))
        .map(str::to_owned)
}

fn is_shown(text: &str) -> bool {
    !is_placeholder(text) && !text.trim().is_empty()
}

fn legal_info_entry(rows: &[(&str, String)], number: usize) -> Markup {
    html! {
        @if rows.is_empty() {
            p class="italic text-neutral-600" { "Entry " (number) " could not be read." }
        } @else {
            dl class=(DEFINITIONS) {
                @for (label, text) in rows {
                    dt class="text-sm font-bold text-neutral-600" { (label) }
                    dd class="break-words text-neutral-900" {
                        @if *label == LICENCE_URI { (link_or_text(text)) } @else { (text) }
                    }
                }
            }
        }
    }
}

/// A read-only language map: one line per language, in the form's own order, a placeholder left
/// out like a blank.
pub(crate) fn language_list(value: &DraftMultilingual) -> Markup {
    html! {
        dl class="grid grid-cols-[6rem_minmax(0,1fr)] gap-x-3 gap-y-1" {
            @for (tag, text) in value.iter() {
                @if is_shown(text) {
                    dt class="text-sm font-bold text-neutral-600" { (language_name(tag)) }
                    dd  lang=[normalized_language_tag(tag)]
                        class="whitespace-pre-line break-words text-neutral-900"
                    { (text) }
                }
            }
        }
    }
}

/// The language a tag names, or the tag itself when it is not in the bundled list:
/// a wrong name is worse than a raw code.
pub(crate) fn language_name(tag: &str) -> &str {
    editor_core::languages::name_for_code(tag).unwrap_or(tag)
}

#[cfg(test)]
mod tests {
    use editor_core::draft::ProjectDraft;

    use super::*;
    use crate::form::widgets::{field_row, Mode, Rows};
    use crate::test_support::agent_corpus;

    fn legal_info_display_of(value: serde_json::Value) -> String {
        let reading = Reading {
            agents: None,
            precedence: Precedence::Proposed,
            labelled_by: Some("legalInfo-label"),
        };
        read_only_value(None, LEGAL_INFO, Some(&value), reading).into_string()
    }

    #[test]
    fn a_legal_info_entry_shows_its_licence_holder_and_a_link_not_a_count() {
        let out = legal_info_display_of(serde_json::json!([{
            "license": {
                "licenseIdentifier": "CC BY 4.0",
                "licenseDate": "2024-05-01",
                "licenseURI": "https://creativecommons.org/licenses/by/4.0/"
            },
            "copyrightHolder": "University of Basel",
            "authorship": ["Jane Doe", "John Roe"]
        }]));

        assert!(out.contains("CC BY 4.0"), "{out}");
        assert!(out.contains("2024-05-01"), "{out}");
        assert!(out.contains(r#"href="https://creativecommons.org/licenses/by/4.0/""#), "{out}");
        assert!(out.contains("University of Basel"), "{out}");
        assert!(out.contains("Jane Doe, John Roe"), "{out}");
        assert!(!out.contains("entr"), "{out}");
    }

    #[test]
    fn a_serialised_legal_info_shows_all_five_members() {
        let legal_info = shared_metadata::project::LegalInfo {
            license: shared_metadata::project::License {
                license_identifier: "CC BY 4.0".to_owned(),
                license_date: "2024-05-01".to_owned(),
                license_uri: "https://creativecommons.org/licenses/by/4.0/".to_owned(),
            },
            copyright_holder: "University of Basel".to_owned(),
            authorship: vec!["Jane Doe".to_owned()],
        };
        let value = serde_json::to_value([legal_info]).expect("LegalInfo serialises");

        let out = legal_info_display_of(value);

        for label in ["Licence", "Licence date", LICENCE_URI, "Copyright holder", "Authorship"] {
            assert!(out.contains(label), "{label}: {out}");
        }
        for text in [
            "CC BY 4.0",
            "2024-05-01",
            "https://creativecommons.org/licenses/by/4.0/",
            "University of Basel",
            "Jane Doe",
        ] {
            assert!(out.contains(text), "{text}: {out}");
        }
    }

    #[test]
    fn a_legal_info_placeholder_member_is_left_out_with_its_row() {
        let out = legal_info_display_of(serde_json::json!([{
            "license": {
                "licenseIdentifier": "CC BY 4.0",
                "licenseDate": "MISSING",
                "licenseURI": "https://creativecommons.org/licenses/by/4.0/"
            },
            "copyrightHolder": "University of Basel",
            "authorship": ["CALCULATED"]
        }]));

        assert!(out.contains("CC BY 4.0"), "{out}");
        for absent in ["MISSING", "CALCULATED", "Licence date", "Authorship"] {
            assert!(!out.contains(absent), "{absent} in {out}");
        }
    }

    #[test]
    fn a_legal_info_that_is_only_the_missing_placeholder_reads_as_no_value() {
        let out = legal_info_display_of(serde_json::json!(["MISSING"]));

        assert!(out.contains(NO_VALUE), "{out}");
    }

    #[test]
    fn a_legal_info_address_that_is_not_a_web_address_is_text_not_a_link() {
        let out = legal_info_display_of(serde_json::json!([{
            "license": {
                "licenseIdentifier": "CC BY 4.0",
                "licenseDate": "2024-05-01",
                "licenseURI": "javascript:alert(1)"
            },
            "copyrightHolder": "University of Basel",
            "authorship": []
        }]));

        assert!(out.contains("javascript:alert(1)"), "{out}");
        assert!(!out.contains("href"), "{out}");
    }

    #[test]
    fn every_legal_info_entry_is_shown_in_a_list_and_a_link_opts_out_of_the_opener() {
        let out = legal_info_display_of(serde_json::json!([
            {
                "license": {
                    "licenseIdentifier": "CC BY 4.0",
                    "licenseDate": "2024-05-01",
                    "licenseURI": "https://creativecommons.org/licenses/by/4.0/"
                },
                "copyrightHolder": "University of Basel",
                "authorship": ["Jane Doe"]
            },
            {
                "license": {
                    "licenseIdentifier": "CC0 1.0",
                    "licenseDate": "2023-01-01",
                    "licenseURI": "MISSING"
                },
                "copyrightHolder": "ETH Zurich",
                "authorship": ["John Roe"]
            }
        ]));

        for shown in [
            "CC BY 4.0",
            "University of Basel",
            "Jane Doe",
            "CC0 1.0",
            "ETH Zurich",
            "John Roe",
        ] {
            assert!(out.contains(shown), "{shown} in {out}");
        }
        assert_eq!(out.matches("<li").count(), 2, "{out}");
        assert!(out.contains(r#"rel="noopener noreferrer""#), "{out}");
        assert!(out.contains(r#"aria-labelledby="legalInfo-label""#), "{out}");
    }

    #[test]
    fn a_legal_info_entry_with_only_a_holder_shows_only_the_holder() {
        let out = legal_info_display_of(serde_json::json!([{
            "license": {
                "licenseIdentifier": "MISSING",
                "licenseDate": "MISSING",
                "licenseURI": "MISSING"
            },
            "copyrightHolder": "University of Basel",
            "authorship": ["MISSING"]
        }]));

        assert!(out.contains("University of Basel"), "{out}");
        for absent in ["Licence", "Authorship", "MISSING", "could not be read"] {
            assert!(!out.contains(absent), "{absent} in {out}");
        }
    }

    #[test]
    fn a_legal_info_entry_missing_a_member_still_shows_the_rest() {
        let out = legal_info_display_of(serde_json::json!([{
            "license": {
                "licenseIdentifier": "CC BY 4.0",
                "licenseDate": "2024-05-01",
                "licenseURI": "https://creativecommons.org/licenses/by/4.0/"
            },
            "copyrightHolder": "University of Basel"
        }]));

        assert!(out.contains("CC BY 4.0"), "{out}");
        assert!(out.contains("University of Basel"), "{out}");
        assert!(!out.contains("Authorship"), "{out}");
    }

    #[test]
    fn a_legal_info_entry_with_nothing_readable_is_said_so_not_dropped() {
        let out = legal_info_display_of(serde_json::json!([{ "licence": "CC BY 4.0" }]));

        assert!(out.contains("Entry 1 could not be read."), "{out}");
        assert!(!out.contains(NO_VALUE), "{out}");
    }

    #[test]
    fn a_read_only_language_map_marks_each_value_with_its_language() {
        let mut value = DraftMultilingual::new();
        value.set("en", "Hello");
        value.set("de", "Hallo");
        value.set("not a tag", "Odd");

        let out = language_list(&value).into_string();

        assert!(
            out.contains(r#"<dd lang="en" class="whitespace-pre-line break-words text-neutral-900">Hello</dd>"#),
            "{out}"
        );
        assert!(
            out.contains(r#"<dd lang="de" class="whitespace-pre-line break-words text-neutral-900">Hallo</dd>"#),
            "{out}"
        );
        assert!(
            out.contains(r#"<dd class="whitespace-pre-line break-words text-neutral-900">Odd</dd>"#),
            "{out}"
        );
    }

    /// `member`'s registry field read for a depositor, with `scope` naming its agents.
    fn read(member: &str, value: serde_json::Value, scope: Option<&AgentScope<'_>>) -> String {
        let shape = editor_core::form::registry::field(member).and_then(|field| field.shape);
        let reading = Reading {
            agents: scope,
            precedence: Precedence::Proposed,
            labelled_by: Some("x-label"),
        };
        read_only_value(shape, member, Some(&value), reading).into_string()
    }

    /// What a value shows a reader, tags stripped.
    fn shown(markup: &str) -> String {
        let mut text = String::new();
        let mut in_tag = false;
        for c in markup.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => text.push(c),
                _ => {}
            }
        }
        text
    }

    fn agent_label(scope: &AgentScope<'_>, id: &str) -> String {
        scope.get(id).expect("a corpus agent").label.clone()
    }

    #[test]
    fn a_value_that_does_not_match_its_shape_renders_its_text_not_a_count() {
        let funding = read("funding", serde_json::json!("No external funding"), None);
        assert!(shown(&funding).contains("No external funding"), "{funding}");

        let url = read(
            "url",
            serde_json::json!(["https://app.dasch.swiss/0801", "https://example.org"]),
            None,
        );
        assert!(url.contains(r#"href="https://app.dasch.swiss/0801""#), "{url}");
        assert!(url.contains(r#"href="https://example.org""#), "{url}");
        for out in [funding, url] {
            assert!(!out.contains("entr"), "{out}");
        }
    }

    #[test]
    fn attributions_name_each_contributor_with_their_roles() {
        let agents = agent_corpus();
        let scope = AgentScope::published_only(&agents);
        let out = read(
            "attributions",
            serde_json::json!([
                { "contributor": "person-001", "contributorType": ["Project leader", " Editor "] },
                { "contributor": "organization-008", "contributorType": [] }
            ]),
            Some(&scope),
        );

        let text = shown(&out);
        assert!(text.contains(&agent_label(&scope, "person-001")), "{text}");
        assert!(text.contains("Project leader, Editor"), "{text}");
        assert!(text.contains(&agent_label(&scope, "organization-008")), "{text}");
        assert!(!text.contains("person-001"), "{text}");
        assert!(out.contains(r#"role="group" aria-labelledby="x-label""#), "{out}");
    }

    #[test]
    fn one_contributor_in_two_attributions_is_named_without_their_id() {
        let agents = agent_corpus();
        let scope = AgentScope::published_only(&agents);
        let out = read(
            "attributions",
            serde_json::json!([
                { "contributor": "person-001", "contributorType": ["Project leader"] },
                { "contributor": "person-001", "contributorType": ["Editor"] }
            ]),
            Some(&scope),
        );

        let text = shown(&out);
        assert_eq!(text.matches(&agent_label(&scope, "person-001")).count(), 2, "{text}");
        assert!(!text.contains("person-001"), "{text}");
    }

    #[test]
    fn contact_points_and_funders_are_named_and_an_unknown_id_is_said_to_be_not_found() {
        let agents = agent_corpus();
        let scope = AgentScope::published_only(&agents);
        let contacts = shown(&read(
            "contactPoint",
            serde_json::json!(["organization-008", "person-999999"]),
            Some(&scope),
        ));
        assert!(contacts.contains(&agent_label(&scope, "organization-008")), "{contacts}");
        assert!(contacts.contains("person-999999 (not found)"), "{contacts}");

        let funding = read(
            "funding",
            serde_json::json!([{ "funders": ["organization-008"], "number": "123", "url": "https://p3.snf.ch/123" }]),
            Some(&scope),
        );
        assert!(shown(&funding).contains(&agent_label(&scope, "organization-008")), "{funding}");
        assert!(funding.contains("123"), "{funding}");
        assert!(funding.contains(r#"href="https://p3.snf.ch/123""#), "{funding}");

        let bare = shown(&read("contactPoint", serde_json::json!(["person-999999"]), None));
        assert_eq!(bare.trim(), "person-999999", "with no scope an id is shown as it is");
    }

    #[test]
    fn language_rows_show_each_text_with_its_language() {
        for member in ["keywords", "alternativeNames"] {
            let out = read(
                member,
                serde_json::json!([{ "de": "Nomaden", "en": "Nomads" }, { "fr": "Bergers" }]),
                None,
            );
            let text = shown(&out);
            for expected in ["German", "Nomaden", "English", "Nomads", "French", "Bergers"] {
                assert!(text.contains(expected), "{member}: {expected} in {text}");
            }
        }
    }

    #[test]
    fn coverage_rows_show_a_reference_text_and_link_and_a_text_row_its_text() {
        for member in ["disciplines", "temporalCoverage"] {
            let out = read(
                member,
                serde_json::json!([
                    { "type": "Skos", "url": "https://skos.um.es/unesco6/5501", "text": "History" },
                    { "en": "Early modern period" }
                ]),
                None,
            );
            assert!(out.contains("History"), "{member}: {out}");
            assert!(out.contains(r#"href="https://skos.um.es/unesco6/5501""#), "{member}: {out}");
            assert!(out.contains("Early modern period"), "{member}: {out}");
        }
    }

    #[test]
    fn spatial_coverage_shows_the_place_and_its_source() {
        let out = read(
            "spatialCoverage",
            serde_json::json!([{ "type": "Geonames", "url": "https://www.geonames.org/2661604", "text": "Basel" }]),
            None,
        );
        let text = shown(&out);
        assert!(text.contains("Basel"), "{text}");
        assert!(text.contains("Geonames"), "{text}");
    }

    #[test]
    fn data_languages_show_language_names_not_codes() {
        let text = shown(&read("dataLanguage", serde_json::json!(["de", "fr"]), None));
        assert!(text.contains("German"), "{text}");
        assert!(text.contains("French"), "{text}");
    }

    #[test]
    fn publications_show_the_citation_and_a_link_to_the_identifier() {
        let out = read(
            "publications",
            serde_json::json!([{ "text": "Muster, A. (2020). Title.", "pid": { "url": "https://doi.org/10.1000/1" } }]),
            None,
        );
        assert!(out.contains("Muster, A. (2020). Title."), "{out}");
        assert!(out.contains(r#"href="https://doi.org/10.1000/1""#), "{out}");
        assert!(out.contains(r#"rel="noopener noreferrer""#), "{out}");
    }

    #[test]
    fn an_address_that_is_not_a_web_address_is_never_a_link() {
        for (member, value) in [
            ("additionalMaterial", serde_json::json!(["javascript:alert(1)"])),
            (
                "spatialCoverage",
                serde_json::json!([{ "type": "URL", "url": "javascript:alert(1)" }]),
            ),
            ("dataManagementPlan", serde_json::json!("javascript:alert(1)")),
        ] {
            let out = read(member, value, None);
            assert!(out.contains("javascript:alert(1)"), "{member}: {out}");
            assert!(!out.contains("href"), "{member}: {out}");
        }
    }

    #[test]
    fn a_member_outside_the_registry_renders_its_contents_not_a_count() {
        let out = read(
            "somethingNew",
            serde_json::json!([{ "label": "First", "parts": ["a", "b"] }, { "label": "Second" }]),
            None,
        );
        let text = shown(&out);
        for expected in ["label", "First", "a", "b", "Second"] {
            assert!(text.contains(expected), "{expected} in {text}");
        }
        assert!(!text.contains("entr"), "{text}");
    }

    #[test]
    fn a_locked_or_accepted_field_names_the_agents_it_refers_to() {
        let agents = agent_corpus();
        let scope = AgentScope::published_only(&agents);
        let field = editor_core::form::registry::field("contactPoint").expect("contactPoint is a known field");
        let mut draft = ProjectDraft::default();
        draft.set("contactPoint", serde_json::json!(["organization-008"]));
        let rows = Rows { agents: Some(&scope), ..Rows::default() };
        for mode in [Mode::ReadOnly, Mode::Accepted] {
            let out = shown(&field_row(field, &draft, mode, rows).into_string());
            assert!(out.contains(&agent_label(&scope, "organization-008")), "{mode:?}: {out}");
            assert!(!out.contains("organization-008"), "{mode:?}: {out}");
        }
    }

    #[test]
    fn names_stay_with_their_entries_whatever_comes_before_them() {
        let agents = agent_corpus();
        let scope = AgentScope::published_only(&agents);
        let contacts = shown(&read(
            "contactPoint",
            serde_json::json!(["person-999999", { "note": "x" }, "organization-008"]),
            Some(&scope),
        ));
        let unknown = contacts.find("person-999999 (not found)").expect("the unknown id");
        let known = contacts.find(&agent_label(&scope, "organization-008")).expect("the known name");
        assert!(unknown < known, "{contacts}");

        let attributions = shown(&read(
            "attributions",
            serde_json::json!([
                { "contributor": "MISSING", "contributorType": ["Editor"] },
                { "contributor": "person-001", "contributorType": ["Project leader"] }
            ]),
            Some(&scope),
        ));
        assert!(
            attributions.contains(&format!("{} (person): Project leader", agent_label(&scope, "person-001"))),
            "{attributions}"
        );
        assert!(!attributions.contains("MISSING"), "{attributions}");
    }

    #[test]
    fn a_grant_or_reference_with_nothing_recognised_still_shows_what_it_holds() {
        for funders in [serde_json::json!([]), serde_json::json!(["MISSING"])] {
            let grant = shown(&read(
                "funding",
                serde_json::json!([{ "funders": funders, "amount": "5000" }]),
                None,
            ));
            assert!(grant.contains("5000"), "{grant}");
            assert!(!grant.contains(NO_VALUE), "{grant}");
            assert!(!grant.contains("MISSING"), "{grant}");
        }

        let reference = read(
            "spatialCoverage",
            serde_json::json!([{ "type": "Geonames", "url": "MISSING", "text": "Basel" }]),
            None,
        );
        assert!(reference.contains("Basel"), "{reference}");
        assert!(!reference.contains("MISSING"), "{reference}");
    }

    #[test]
    fn a_placeholder_language_line_is_left_out() {
        let text = shown(&read(
            "keywords",
            serde_json::json!([{ "en": "MISSING", "de": "Nomaden" }]),
            None,
        ));
        assert!(text.contains("Nomaden"), "{text}");
        assert!(!text.contains("MISSING"), "{text}");
        assert!(!text.contains("English"), "{text}");
    }

    #[test]
    fn a_reference_with_neither_text_nor_link_is_not_read_as_a_reference() {
        let out = read(
            "spatialCoverage",
            serde_json::json!([{ "type": "Geonames", "url": "", "text": "" }]),
            None,
        );
        assert!(!shown(&out).contains("(Geonames)"), "{out}");
    }
}
