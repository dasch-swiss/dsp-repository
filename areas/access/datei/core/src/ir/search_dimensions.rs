//! The project's search dimensions: named sets of entities whose labels are
//! values readers filter results by and listings group their entries by. The
//! list is stored in `project_meta.search_dimensions_json`; a unit listing's
//! grouping lives in the view's `search.unit_listing`, the filters of its
//! view-scoped search in `search.scoped_filters`. All are read at query time
//! and are not part of the index fingerprint.

use std::borrow::Cow;
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::search_profile::AttrPredicate;
use super::search_result_sets::{valid_id, EntityCondition, Label};
use super::CoreError;

/// A value as readers and URLs see it: whitespace runs collapsed to one
/// space, trimmed, case kept. An empty result is no value. Borrows `text`
/// when it is already so.
pub fn normalise_value(text: &str) -> Cow<'_, str> {
    let mut after_space = true;
    let normalised = text.chars().all(|c| {
        let ok = !c.is_whitespace() || (c == ' ' && !after_space);
        after_space = c.is_whitespace();
        ok
    });
    if normalised && (!after_space || text.is_empty()) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

/// The id of the built-in View dimension; no configured dimension may take it.
pub const VIEW_DIMENSION_ID: &str = "view";

/// The most dimensions a project may offer readers as filters, besides the
/// built-in View filter.
pub const MAX_FILTER_DIMENSIONS: usize = 8;

/// The name of the built-in View filter; no configured dimension may take it.
pub const BUILT_IN_VIEW_NAME: &str = "View";

/// A dimension id: `[a-z0-9-]+`, not [`VIEW_DIMENSION_ID`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DimensionId(String);

impl DimensionId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for DimensionId {
    type Error = String;

    fn try_from(id: String) -> Result<Self, String> {
        if !valid_id(&id) {
            return Err(format!("dimension id {id:?} must match [a-z0-9-]+"));
        }
        if id == VIEW_DIMENSION_ID {
            return Err(format!("dimension id {id:?} is reserved"));
        }
        Ok(DimensionId(id))
    }
}

impl From<DimensionId> for String {
    fn from(id: DimensionId) -> String {
        id.0
    }
}

/// The label a reader sees for one value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayLabel {
    pub value: String,
    pub label: String,
}

/// One dimension: its entities and where their values come from, and
/// whether readers can filter by it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "DimensionWire", into = "DimensionWire")]
pub struct Dimension {
    pub id: DimensionId,
    /// Shown to readers; unique in the project, compared trimmed, and not
    /// "View", the name of the built-in View filter.
    pub name: String,
    /// Its `label` is always set: it is where an entity's value comes from.
    pub condition: EntityCondition,
    pub display_labels: Vec<DisplayLabel>,
    /// Whether readers can filter by this dimension; a dimension that is not
    /// a filter is a grouping only.
    pub filter: bool,
}

/// A dimension as stored: the condition's fields flat beside the
/// dimension's own. `serde(flatten)` cannot refuse unknown fields, so they
/// are spelled out.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DimensionWire {
    id: DimensionId,
    name: String,
    element: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attr: Option<AttrPredicate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ancestor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<Label>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    display_labels: Vec<DisplayLabel>,
    filter: bool,
}

impl TryFrom<DimensionWire> for Dimension {
    type Error = String;

    fn try_from(wire: DimensionWire) -> Result<Self, String> {
        let condition = EntityCondition {
            element: wire.element,
            attr: wire.attr,
            ancestor: wire.ancestor,
            ancestor_attr: None,
            label: wire.label,
        }
        .validated()?;
        if condition.label.is_none() {
            return Err(format!("dimension {:?}: a label is required", wire.id.as_str()));
        }
        Ok(Dimension {
            id: wire.id,
            name: wire.name,
            condition,
            display_labels: wire.display_labels,
            filter: wire.filter,
        })
    }
}

impl From<Dimension> for DimensionWire {
    fn from(d: Dimension) -> Self {
        DimensionWire {
            id: d.id,
            name: d.name,
            element: d.condition.element,
            attr: d.condition.attr,
            ancestor: d.condition.ancestor,
            label: d.condition.label,
            display_labels: d.display_labels,
            filter: d.filter,
        }
    }
}

/// The search configuration of a view's unit listing, stored under
/// `search.unit_listing`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitListing {
    /// A dimension of the project.
    #[serde(default)]
    pub grouping: Option<DimensionId>,
}

pub fn invalid(problem: String) -> CoreError {
    CoreError::InvalidConfig(format!("search dimensions: {problem}"))
}

/// Parse the stored JSON list and validate it as a whole. Every refusal
/// names the dimension, by id where it can be identified, else by list
/// index.
pub fn parse(json: &str) -> Result<Vec<Dimension>, CoreError> {
    let values: Vec<serde_json::Value> =
        serde_json::from_str(json).map_err(|e| invalid(format!("not a valid list: {e}")))?;
    let mut dimensions = Vec::with_capacity(values.len());
    for (index, value) in values.into_iter().enumerate() {
        let which = match value.get("id").and_then(|v| v.as_str()) {
            Some(id) => format!("dimension {id:?} (entry {index})"),
            None => format!("entry {index}"),
        };
        let dimension: Dimension = serde_json::from_value(value).map_err(|e| invalid(format!("{which}: {e}")))?;
        dimensions.push(dimension);
    }
    validate(&dimensions)?;
    Ok(dimensions)
}

/// Refuse a list of more than [`MAX_FILTER_DIMENSIONS`] filters, or whose
/// ids or names repeat, whose names are blank or take the built-in View
/// filter's name, or whose display labels repeat a value or are blank.
/// Names are compared trimmed, display-label values as [`normalise_value`]
/// reads them.
pub fn validate(dimensions: &[Dimension]) -> Result<(), CoreError> {
    let filters = dimensions.iter().filter(|d| d.filter).count();
    if filters > MAX_FILTER_DIMENSIONS {
        return Err(invalid(format!(
            "{filters} dimensions are filters; a project may have at most \
             {MAX_FILTER_DIMENSIONS}"
        )));
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for d in dimensions {
        let id = d.id.as_str();
        let bad = |problem: String| invalid(format!("dimension {id:?}: {problem}"));
        if !ids.insert(id) {
            return Err(bad("id is used twice".into()));
        }
        if d.name.trim().is_empty() {
            return Err(bad("name is empty".into()));
        }
        let name = d.name.trim();
        if name.eq_ignore_ascii_case(BUILT_IN_VIEW_NAME) {
            return Err(bad(format!("name {:?} is the name of the built-in View filter", d.name)));
        }
        if !names.insert(name) {
            return Err(bad(format!("name {:?} is used twice", d.name)));
        }
        let mut values = HashSet::new();
        for shown in &d.display_labels {
            if !values.insert(normalise_value(&shown.value).into_owned()) {
                return Err(bad(format!("display label for value {:?} is given twice", shown.value)));
            }
            if shown.label.trim().is_empty() {
                return Err(bad(format!("display label for value {:?} is empty", shown.value)));
            }
        }
    }
    Ok(())
}

/// The problem when `grouping` names no dimension of `dimensions`.
pub fn require_dimension(grouping: &DimensionId, dimensions: &[Dimension]) -> Result<(), String> {
    if dimensions.iter().any(|d| d.id == *grouping) {
        Ok(())
    } else {
        Err(format!("grouping {:?} is not a dimension of the project", grouping.as_str()))
    }
}

fn listing_invalid(view: &str, problem: String) -> CoreError {
    CoreError::InvalidConfig(format!("view {view:?}: search.unit_listing: {problem}"))
}

/// Parse a view's stored unit listing, leaving its grouping unchecked
/// against the project's dimensions. Every refusal names the view.
pub fn parse_unit_listing_syntax(view: &str, json: &str) -> Result<UnitListing, CoreError> {
    serde_json::from_str(json).map_err(|e| listing_invalid(view, e.to_string()))
}

/// Parse a view's stored unit listing and check its grouping against the
/// project's dimensions. Every refusal names the view.
pub fn parse_unit_listing(view: &str, json: &str, dimensions: &[Dimension]) -> Result<UnitListing, CoreError> {
    let listing = parse_unit_listing_syntax(view, json)?;
    if let Some(grouping) = &listing.grouping {
        require_dimension(grouping, dimensions).map_err(|p| listing_invalid(view, p))?;
    }
    Ok(listing)
}

fn scoped_filters_invalid(view: &str, problem: String) -> CoreError {
    CoreError::InvalidConfig(format!("view {view:?}: search.scoped_filters: {problem}"))
}

/// Parse a view's stored `search.scoped_filters`, leaving its ids unchecked
/// against the project's dimensions: a list of dimension ids, none twice.
/// Every refusal names the view.
pub fn parse_scoped_filters_syntax(view: &str, json: &str) -> Result<Vec<DimensionId>, CoreError> {
    let ids: Vec<DimensionId> = serde_json::from_str(json).map_err(|e| scoped_filters_invalid(view, e.to_string()))?;
    for (i, id) in ids.iter().enumerate() {
        if ids[..i].contains(id) {
            return Err(scoped_filters_invalid(view, format!("{:?} is named twice", id.as_str())));
        }
    }
    Ok(ids)
}

/// Parse a view's stored `search.scoped_filters` and check every id is a
/// filter dimension of `dimensions`. Every refusal names the view.
pub fn parse_scoped_filters(view: &str, json: &str, dimensions: &[Dimension]) -> Result<Vec<DimensionId>, CoreError> {
    let ids = parse_scoped_filters_syntax(view, json)?;
    for id in &ids {
        if !dimensions.iter().any(|d| d.id == *id && d.filter) {
            return Err(scoped_filters_invalid(
                view,
                format!("{:?} is not a filter dimension of the project", id.as_str()),
            ));
        }
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(json: &str) -> String {
        match parse(json) {
            Err(CoreError::InvalidConfig(m)) => m,
            other => panic!("{json}: expected InvalidConfig, got {other:?}"),
        }
    }

    #[test]
    fn a_dimension_refuses_an_ancestor_attribute() {
        let m = err(
            r#"[{"id":"d","name":"D","element":"p","ancestor":"div","ancestor_attr":{"name":"type"},"label":{"attribute":"n"},"filter":false}]"#,
        );
        assert!(m.contains(r#""d""#), "{m}");
    }

    /// `n` dimensions, the first `filters` of them filters.
    fn dimensions(n: usize, filters: usize) -> String {
        let each: Vec<String> = (0..n)
            .map(|i| {
                format!(
                    r#"{{"id":"d{i}","name":"D{i}","element":"p","label":{{"attribute":"n"}},"filter":{}}}"#,
                    i < filters
                )
            })
            .collect();
        format!("[{}]", each.join(","))
    }

    #[test]
    fn a_project_offers_at_most_eight_filter_dimensions() {
        assert!(parse(&dimensions(MAX_FILTER_DIMENSIONS, MAX_FILTER_DIMENSIONS)).is_ok());
        // Grouping-only dimensions do not count.
        assert!(parse(&dimensions(12, MAX_FILTER_DIMENSIONS)).is_ok());
        let message = err(&dimensions(9, 9));
        assert!(message.contains("9 dimensions are filters"), "{message}");
        assert!(message.contains("at most 8"), "{message}");
    }

    #[test]
    fn refusals_name_the_dimension() {
        // (list, fragment the message must contain)
        let cases: &[(&str, &str)] = &[
            ("not json", "not a valid list"),
            (r#"{"id":"a"}"#, "not a valid list"),
            (
                r#"[{"id":"Bad","name":"A","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                "[a-z0-9-]+",
            ),
            (
                r#"[{"id":"","name":"A","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                "entry 0",
            ),
            (
                r#"[{"id":"view","name":"A","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                "is reserved",
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true},{"id":"a","name":"B","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                r#"dimension "a": id is used twice"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true},{"id":"b","name":"A","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                r#"dimension "b": name "A" is used twice"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true},{"id":"b","name":" A ","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                r#"dimension "b": name " A " is used twice"#,
            ),
            (
                r#"[{"id":"a","name":" view ","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                r#"dimension "a": name " view " is the name of the built-in View filter"#,
            ),
            (
                r#"[{"id":"a","name":"View","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                "built-in View filter",
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true,"display_labels":[{"value":"x","label":"X"},{"value":" x ","label":"Y"}]}]"#,
                r#"dimension "a": display label for value " x " is given twice"#,
            ),
            (
                r#"[{"id":"a","name":" ","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                r#"dimension "a": name is empty"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p q","label":{"attribute":"n"},"filter":true}]"#,
                r#"dimension "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"attr":{"name":"a b"},"filter":true}]"#,
                r#"dimension "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"ancestor":"a/b","filter":true}]"#,
                r#"dimension "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"child":""},"filter":true}]"#,
                r#"dimension "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true,"display_labels":[{"value":"x","label":"X"},{"value":"x","label":"Y"}]}]"#,
                r#"dimension "a": display label for value "x" is given twice"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true,"display_labels":[{"value":"x","label":" "}]}]"#,
                r#"dimension "a": display label for value "x" is empty"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true,"display_labels":[{"value":"x","label":"X","colour":"red"}]}]"#,
                r#"dimension "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true,"colour":"red"}]"#,
                r#"dimension "a""#,
            ),
            (r#"[{"id":"a","name":"A","element":"p"}]"#, "filter"),
            (
                r#"[{"id":"a","name":"A","element":"p","filter":true}]"#,
                r#"dimension "a": a label is required"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true,"display_labels":[{"value":"a  b","label":"X"},{"value":"a b","label":"Y"}]}]"#,
                r#"dimension "a": display label for value "a b" is given twice"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true,"display_labels":[{"value":"a\u00a0b","label":"X"},{"value":"a b","label":"Y"}]}]"#,
                r#"dimension "a": display label for value "a b" is given twice"#,
            ),
            (
                r#"[{"name":"A","element":"p","label":{"attribute":"n"},"filter":true}]"#,
                "entry 0",
            ),
        ];
        for (json, fragment) in cases {
            let m = err(json);
            assert!(m.contains(fragment), "{json}: {m}");
        }
    }

    #[test]
    fn a_dimension_keeps_its_fields_and_the_list_its_order() {
        let json = r#"[
            {"id":"witness","name":"Witness","element":"TEI","label":{"attribute":"xml:id"},
             "display_labels":[{"value":"w1","label":"First"}],"filter":true},
            {"id":"book","name":"Book","element":"div","label":{"attribute":"n"},"attr":{"name":"type","equals":"book"},
             "ancestor":"body","filter":false}
        ]"#;
        let parsed = parse(json).unwrap();
        let ids: Vec<&str> = parsed.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["witness", "book"]);
        assert_eq!(parsed[0].display_labels[0].label, "First");
        assert!(!parsed[1].filter);
        let again = parse(&serde_json::to_string(&parsed).unwrap()).unwrap();
        assert_eq!(again, parsed);
    }

    #[test]
    fn a_unit_listing_refuses_an_unknown_grouping() {
        let dimensions =
            parse(r#"[{"id":"witness","name":"Witness","element":"TEI","label":{"attribute":"n"},"filter":false}]"#)
                .unwrap();
        assert_eq!(
            parse_unit_listing("reading", "{}", &dimensions).unwrap(),
            UnitListing::default()
        );
        assert!(parse_unit_listing("reading", r#"{"grouping":"witness"}"#, &dimensions)
            .unwrap()
            .grouping
            .is_some());
        for (json, fragment) in [
            (r#"{"grouping":"book"}"#, r#"grouping "book""#),
            (r#"{"grouping":"view"}"#, "reserved"),
            (r#"{"colour":"red"}"#, "colour"),
        ] {
            let Err(CoreError::InvalidConfig(m)) = parse_unit_listing("reading", json, &dimensions) else {
                panic!("{json} must be refused");
            };
            assert!(m.contains(r#"view "reading""#) && m.contains(fragment), "{m}");
        }
    }
}
