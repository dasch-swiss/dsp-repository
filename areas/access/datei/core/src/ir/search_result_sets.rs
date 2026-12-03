//! The reader search's result sets: named entities (an element, optionally
//! narrowed by an attribute and an ancestor) that a search hit is listed
//! under. A view stores them under `search.result_sets` as a JSON list; they
//! are read at query time and are not part of the index fingerprint.

use serde::{Deserialize, Serialize};

use super::search_dimensions::{require_dimension, Dimension, DimensionId};
use super::search_profile::{valid_name, AttrPredicate};
use super::CoreError;

/// The id reserved for the built-in set of all units.
pub const RESERVED_UNITS_ID: &str = "units";

/// The tokens a context snippet shows on each side of a hit, unless a set
/// says otherwise.
pub const DEFAULT_CONTEXT_TOKENS: u32 = 8;
const DEFAULT_ELEMENT_MAX_CHARS: u32 = 300;
/// The separator a snippet shows at a non-joining line break, unless a set
/// says otherwise.
pub const DEFAULT_LINE_BREAK: &str = " ";
/// The most tokens a context snippet may show on each side of a hit.
pub const MAX_CONTEXT_TOKENS: u32 = 100;
/// The most characters an element snippet may be configured to show.
pub const MAX_ELEMENT_CHARS: u32 = 2000;

/// The entities a result set lists or a dimension takes its values from: an
/// element, optionally narrowed by an attribute and an ancestor, with the
/// source of each entity's label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityCondition {
    /// The entity's element name.
    pub element: String,
    pub attr: Option<AttrPredicate>,
    /// An ancestor element name the entity must sit below.
    pub ancestor: Option<String>,
    /// An attribute the ancestor must carry; only with `ancestor`. Only a
    /// field definition's wire accepts it.
    pub ancestor_attr: Option<AttrPredicate>,
    /// Where an entity's label comes from; absent means the element name and
    /// position.
    pub label: Option<Label>,
}

impl EntityCondition {
    /// The condition when every name in it is a valid element or attribute
    /// name, else the problem.
    pub fn validated(self) -> Result<Self, String> {
        let mut names = vec![("element", self.element.as_str())];
        if let Some(attr) = &self.attr {
            names.push(("attribute", attr.name.as_str()));
        }
        if let Some(ancestor) = &self.ancestor {
            names.push(("ancestor", ancestor.as_str()));
        }
        if let Some(ancestor_attr) = &self.ancestor_attr {
            if self.ancestor.is_none() {
                return Err("an ancestor attribute needs an ancestor".into());
            }
            names.push(("ancestor attribute", ancestor_attr.name.as_str()));
        }
        match &self.label {
            Some(Label::Attribute(n)) => names.push(("label attribute", n.as_str())),
            Some(Label::Child(n)) => names.push(("label child", n.as_str())),
            None => {}
        }
        for (what, name) in names {
            if !valid_name(name) {
                return Err(format!("invalid {what} name {name:?}"));
            }
        }
        Ok(self)
    }
}

/// An attribute predicate as an SQL condition on the `nodes` alias `n`
/// (starting with ` AND `, empty for none) and the parameters it binds, the
/// first being `?{first}`. The predicate holds when the attribute is present
/// and, with `equals`, has that value; an `xml:id` is compared as
/// [`source_xml_id`] reads it.
pub fn attr_clause(attr: Option<&AttrPredicate>, first: usize) -> (String, Vec<String>) {
    let Some(attr) = attr else {
        return (String::new(), Vec::new());
    };
    let equals = attr.equals.clone();
    let p = first;
    let q = first + 1;
    match (attr.name == "xml:id", equals) {
        (true, None) => (" AND n.xml_id IS NOT NULL".into(), Vec::new()),
        // A collided id (`name__dup2`) is its source value; a source id
        // that itself contains `__dup` is told apart by the flag.
        (true, Some(eq)) => (
            format!(
                " AND ((n.xml_id_collision = 0 AND n.xml_id = ?{p}) \
                   OR (n.xml_id_collision != 0 \
                       AND substr(n.xml_id, 1, length(?{p})) = ?{p} \
                       AND substr(n.xml_id, length(?{p}) + 1) GLOB '__dup[0-9]*' \
                       AND substr(n.xml_id, length(?{p}) + 6) NOT GLOB '*[^0-9]*'))"
            ),
            vec![eq],
        ),
        (false, None) => (
            format!(" AND EXISTS (SELECT 1 FROM attributes a WHERE a.node_id = n.id AND a.name = ?{p})"),
            vec![attr.name.clone()],
        ),
        (false, Some(eq)) => (
            format!(
                " AND EXISTS (SELECT 1 FROM attributes a \
                              WHERE a.node_id = n.id AND a.name = ?{p} AND a.value = ?{q})"
            ),
            vec![attr.name.clone(), eq],
        ),
    }
}

/// A stored `xml:id` without its collision suffix; any other value as it
/// is (`collision` 0).
pub fn source_xml_id(stored: Option<String>, collision: i64) -> Option<String> {
    stored.map(|v| match v.rsplit_once("__dup") {
        Some((source, _)) if collision != 0 => source.to_string(),
        _ => v,
    })
}

/// One result set of a view.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ResultSetWire")]
pub struct ResultSet {
    /// URL key: `[a-z0-9-]+`, unique per view.
    pub id: String,
    /// Display name, unique per view.
    pub name: String,
    pub condition: EntityCondition,
    /// A dimension of the project.
    pub grouping: Option<DimensionId>,
    pub snippets: Snippets,
    /// The separator a snippet shows at a non-joining line break; not
    /// empty.
    pub line_break: String,
}

/// A result set as stored: the condition's fields flat beside the set's own.
/// `serde(flatten)` cannot refuse unknown fields, so they are spelled out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultSetWire {
    id: String,
    name: String,
    element: String,
    #[serde(default)]
    attr: Option<AttrPredicate>,
    #[serde(default)]
    ancestor: Option<String>,
    #[serde(default)]
    label: Option<Label>,
    #[serde(default)]
    grouping: Option<DimensionId>,
    #[serde(default)]
    snippets: Snippets,
    #[serde(default = "default_line_break")]
    line_break: String,
}

impl TryFrom<ResultSetWire> for ResultSet {
    type Error = String;

    fn try_from(wire: ResultSetWire) -> Result<Self, String> {
        let condition = EntityCondition {
            element: wire.element,
            attr: wire.attr,
            ancestor: wire.ancestor,
            ancestor_attr: None,
            label: wire.label,
        }
        .validated()?;
        Ok(ResultSet {
            id: wire.id,
            name: wire.name,
            condition,
            grouping: wire.grouping,
            snippets: wire.snippets,
            line_break: wire.line_break,
        })
    }
}

/// The source of an entity's label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    /// The value of this attribute on the entity.
    Attribute(String),
    /// The text of this child element of the entity.
    Child(String),
}

/// How a hit's snippet is cut.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Snippets {
    /// No snippet. A struct variant so that extra keys are refused.
    Off {},
    /// A window of `tokens` tokens around the hit.
    Context {
        #[serde(default = "default_context_tokens")]
        tokens: u32,
    },
    /// The whole entity, up to `max_chars` characters.
    Element {
        #[serde(default = "default_element_max_chars")]
        max_chars: u32,
    },
}

impl Default for Snippets {
    fn default() -> Self {
        Snippets::Context { tokens: default_context_tokens() }
    }
}

fn default_context_tokens() -> u32 {
    DEFAULT_CONTEXT_TOKENS
}

fn default_element_max_chars() -> u32 {
    DEFAULT_ELEMENT_MAX_CHARS
}

fn default_line_break() -> String {
    DEFAULT_LINE_BREAK.into()
}

/// A set id's syntax, `[a-z0-9-]+` — the form a set takes in a URL.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn invalid(view: &str, problem: String) -> CoreError {
    CoreError::InvalidConfig(format!("view {view:?}: search.result_sets: {problem}"))
}

/// Parse the stored JSON list and validate it as a whole, leaving each
/// grouping unchecked against the project's dimensions. Every refusal names
/// the view and, where it can be identified, the set (by id, else by list
/// index).
pub fn parse_syntax(view: &str, json: &str) -> Result<Vec<ResultSet>, CoreError> {
    let values: Vec<serde_json::Value> =
        serde_json::from_str(json).map_err(|e| invalid(view, format!("not a valid list: {e}")))?;
    let mut sets = Vec::with_capacity(values.len());
    for (index, value) in values.into_iter().enumerate() {
        let which = match value.get("id").and_then(|v| v.as_str()) {
            Some(id) => format!("set {id:?} (entry {index})"),
            None => format!("entry {index}"),
        };
        let set: ResultSet = serde_json::from_value(value).map_err(|e| invalid(view, format!("{which}: {e}")))?;
        sets.push(set);
    }
    validate(view, &sets)?;
    Ok(sets)
}

/// [`parse_syntax`], then each grouping against the project's `dimensions`.
pub fn parse(view: &str, json: &str, dimensions: &[Dimension]) -> Result<Vec<ResultSet>, CoreError> {
    let sets = parse_syntax(view, json)?;
    for set in &sets {
        if let Some(grouping) = &set.grouping {
            require_dimension(grouping, dimensions).map_err(|p| invalid(view, format!("set {:?}: {p}", set.id)))?;
        }
    }
    Ok(sets)
}

fn validate(view: &str, sets: &[ResultSet]) -> Result<(), CoreError> {
    let mut ids = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for set in sets {
        let id = &set.id;
        let bad = |problem: String| invalid(view, format!("set {id:?}: {problem}"));
        if !valid_id(id) {
            return Err(bad("id must match [a-z0-9-]+".into()));
        }
        if id == RESERVED_UNITS_ID {
            return Err(bad("id is reserved".into()));
        }
        if !ids.insert(id.as_str()) {
            return Err(bad("id is used twice".into()));
        }
        if set.name.trim().is_empty() {
            return Err(bad("name is empty".into()));
        }
        if !names.insert(set.name.as_str()) {
            return Err(bad(format!("name {:?} is used twice", set.name)));
        }
        match set.snippets {
            Snippets::Context { tokens: 0 } => return Err(bad("tokens must be at least 1".into())),
            Snippets::Context { tokens } if tokens > MAX_CONTEXT_TOKENS => {
                return Err(bad(format!("tokens must be at most {MAX_CONTEXT_TOKENS}")))
            }
            Snippets::Element { max_chars: 0 } => return Err(bad("max_chars must be at least 1".into())),
            Snippets::Element { max_chars } if max_chars > MAX_ELEMENT_CHARS => {
                return Err(bad(format!("max_chars must be at most {MAX_ELEMENT_CHARS}")))
            }
            _ => {}
        }
        if set.line_break.is_empty() {
            return Err(bad("line_break is empty".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(json: &str) -> String {
        match parse("reading", json, &[]) {
            Err(CoreError::InvalidConfig(m)) => m,
            other => panic!("{json}: expected InvalidConfig, got {other:?}"),
        }
    }

    #[test]
    fn refusals_name_the_view_and_the_set() {
        // (list, fragment the message must contain besides the view)
        let cases: &[(&str, &str)] = &[
            ("not json", "not a valid list"),
            (r#"{"id":"a"}"#, "not a valid list"),
            (r#"[{"id":"Bad","name":"A","element":"p"}]"#, r#"set "Bad""#),
            (r#"[{"id":"","name":"A","element":"p"}]"#, r#"set """#),
            (r#"[{"id":"units","name":"A","element":"p"}]"#, r#"set "units""#),
            (
                r#"[{"id":"a","name":"A","element":"p"},{"id":"a","name":"B","element":"p"}]"#,
                r#"set "a": id is used twice"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p"},{"id":"b","name":"A","element":"p"}]"#,
                r#"set "b": name"#,
            ),
            (r#"[{"id":"a","name":"","element":"p"}]"#, r#"set "a": name is empty"#),
            (r#"[{"id":"a","name":"  ","element":"p"}]"#, r#"set "a": name is empty"#),
            (r#"[{"id":"a","name":"A","element":"p q"}]"#, r#"set "a""#),
            (r#"[{"id":"a","name":"A","element":"p","attr":{"name":"a b"}}]"#, r#"set "a""#),
            (r#"[{"id":"a","name":"A","element":"p","ancestor":"a/b"}]"#, r#"set "a""#),
            (r#"[{"id":"a","name":"A","element":"p","label":{"child":""}}]"#, r#"set "a""#),
            (
                r#"[{"id":"a","name":"A","element":"p","label":{"attribute":"a","child":"b"}}]"#,
                r#"set "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","snippets":{"mode":"context","tokens":0}}]"#,
                r#"set "a": tokens"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","snippets":{"mode":"context","token":3}}]"#,
                r#"set "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","snippets":{"mode":"off","tokens":3}}]"#,
                r#"set "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","snippets":{"mode":"bogus"}}]"#,
                r#"set "a""#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","snippets":{"mode":"element","max_chars":0}}]"#,
                r#"set "a": max_chars"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","snippets":{"mode":"context","tokens":101}}]"#,
                r#"set "a": tokens must be at most 100"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","snippets":{"mode":"element","max_chars":2001}}]"#,
                r#"set "a": max_chars must be at most 2000"#,
            ),
            (
                r#"[{"id":"a","name":"A","element":"p","line_break":""}]"#,
                r#"set "a": line_break is empty"#,
            ),
            (r#"[{"id":"a","name":"A","element":"p","colour":"red"}]"#, r#"set "a""#),
            (r#"[{"name":"A","element":"p"}]"#, "entry 0"),
            (r#"[{"id":"a","name":"A","element":"p","grouping":"Bad"}]"#, r#"set "a""#),
            (r#"[{"id":"a","name":"A","element":"p","grouping":"view"}]"#, r#"set "a""#),
            (
                r#"[{"id":"a","name":"A","element":"p","grouping":"witness"}]"#,
                r#"set "a": grouping "witness" is not a dimension"#,
            ),
        ];
        for (json, fragment) in cases {
            let m = err(json);
            assert!(m.contains(r#"view "reading""#), "{json}: {m}");
            assert!(m.contains(fragment), "{json}: {m}");
        }
    }

    #[test]
    fn a_set_refuses_an_ancestor_attribute() {
        let m = err(r#"[{"id":"a","name":"A","element":"p","ancestor":"div","ancestor_attr":{"name":"type"}}]"#);
        assert!(m.contains(r#"view "reading""#) && m.contains(r#"set "a""#), "{m}");
    }

    #[test]
    fn the_snippet_limits_are_accepted() {
        let ok = r#"[
            {"id":"a","name":"A","element":"p","snippets":{"mode":"context","tokens":100}},
            {"id":"b","name":"B","element":"p","snippets":{"mode":"element","max_chars":2000},
             "line_break":" / "}]"#;
        let sets = parse("v", ok, &[]).unwrap();
        assert_eq!(sets[0].line_break, DEFAULT_LINE_BREAK);
        assert_eq!(sets[1].line_break, " / ");
    }

    #[test]
    fn snippets_off_parses_bare() {
        let ok = r#"[{"id":"a","name":"A","element":"p","snippets":{"mode":"off"}}]"#;
        assert_eq!(parse("v", ok, &[]).unwrap()[0].snippets, Snippets::Off {});
    }

    #[test]
    fn a_grouping_names_a_dimension_of_the_project() {
        let dimensions = crate::ir::search_dimensions::parse(
            r#"[{"id":"witness","name":"Witness","element":"TEI","label":{"attribute":"n"},"filter":false}]"#,
        )
        .unwrap();
        let ok = r#"[{"id":"a","name":"A","element":"p","grouping":"witness"}]"#;
        let sets = parse("v", ok, &dimensions).unwrap();
        assert_eq!(sets[0].grouping, Some(dimensions[0].id.clone()));
    }
}
