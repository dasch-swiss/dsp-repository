//! Cell value expressions for the DaTEI Table pipeline — the ordered
//! part sequence a cell paints, stored as JSON in
//! `dt_cells.value_json` and validated at save time. Evaluation is the
//! printer's job (it owns the subtree serializer the `node` part
//! needs); this module owns the wire shape and the validation.
//!
//! # Parts
//!
//! The sequence reuses the label-generator part vocabulary (`type`
//! serde tag, snake_case) plus the DaTEI-Table-specific `node` part:
//!
//! - `text` — static string, verbatim.
//! - `attribute_ref` — an attribute of the **matched node** (the firing's subject; no target
//!   selection — the firing context *is* the target), with the optional [`AttrRegex`] match/sub
//!   transform. `xml:id` is addressable (the printer's facts carry it).
//! - `counter` — the 1-based firing index of this row in this render.
//! - `node` — the matched element with its content, rendered through the shared subtree serializer
//!   (element wrappers keep their classes, so contents stay stylable). `exclude` drops whole
//!   subtrees of the named elements (the matched root itself is exempt).
//! - `milestone` — one attribute of the last milestone of one kind strictly before the matched
//!   node, in its file (the page a verse starts on). `kind` is the Milestone Handling kind token
//!   (`pb`, `milestone-chapter`), `attribute` the raw source name (`n`, `xml:id`). Nothing when no
//!   occurrence precedes the node.
//! - `link` — a component value part (`datei-link`) whose fields `href`, `text`, `target` and
//!   `title` are themselves value-part lists. A link cannot contain a link.
//! - `durable_id` — the matched node's durable id.
//! - `unit_link` — the relative URL of the unit of the view that holds the matched node
//!   (`?at={durable id}`); empty for a node in no unit of the view, and in a band cell of a driven
//!   view.
//!
//! An empty part sequence is legal: it paints an empty — but present
//! and stylable — cell (that is how dividers are drawn).

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::AttrRegex;

/// One part of a cell value, as stored in `dt_cells.value_json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DtValuePart {
    /// Static string, emitted verbatim.
    Text {
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
    },
    /// Attribute value of the matched node, optionally transformed.
    AttributeRef {
        attribute: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regex: Option<AttrRegex>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
    },
    /// 1-based firing index of this row within this render.
    Counter {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
    },
    /// The matched element's content via the shared subtree serializer.
    Node {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        exclude: Vec<String>,
    },
    /// An attribute of the last milestone of `kind` before the node.
    Milestone {
        kind: String,
        attribute: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
    },
    /// A `datei-link` component; each field is a value-part list.
    Link {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        href: Vec<DtValuePart>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        text: Vec<DtValuePart>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target: Vec<DtValuePart>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        title: Vec<DtValuePart>,
    },
    /// The matched node's durable id.
    DurableId {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
    },
    /// The URL of the unit holding the matched node.
    UnitLink {},
}

impl DtValuePart {
    /// The part lists nested inside this part: the four fields of a
    /// `link`, none for every other part.
    pub fn nested(&self) -> impl Iterator<Item = &[DtValuePart]> {
        let fields: [&[DtValuePart]; 4] = match self {
            DtValuePart::Link { href, text, target, title } => [href, text, target, title],
            DtValuePart::Text { .. }
            | DtValuePart::AttributeRef { .. }
            | DtValuePart::Counter { .. }
            | DtValuePart::Node { .. }
            | DtValuePart::Milestone { .. }
            | DtValuePart::DurableId { .. }
            | DtValuePart::UnitLink {} => [&[], &[], &[], &[]],
        };
        fields.into_iter()
    }

    /// The class this part's output is wrapped in, if it declares one.
    ///
    /// A cleared text field arrives as `""` rather than as an absent
    /// key, and an empty class attribute styles nothing — so blank
    /// reads as undeclared.
    ///
    /// `node` declares none: it emits the matched element's own
    /// `tei-*` wrappers, which the Elements tab styles.
    pub fn class(&self) -> Option<&str> {
        let class = match self {
            DtValuePart::Text { class, .. }
            | DtValuePart::AttributeRef { class, .. }
            | DtValuePart::Counter { class }
            | DtValuePart::DurableId { class }
            | DtValuePart::Milestone { class, .. } => class.as_deref(),
            DtValuePart::Node { .. } | DtValuePart::Link { .. } | DtValuePart::UnitLink {} => None,
        };
        class.map(str::trim).filter(|c| !c.is_empty())
    }
}

/// One save-time validation finding, addressed by part index —
/// the label-generator error shape, part-indexed the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtValueError {
    /// 0-based index into the part sequence.
    pub part_index: usize,
    pub message: String,
}

/// Parse a `dt_cells.value_json` blob. `None`/empty input means "empty
/// value" and is handled by the caller; this parses a present blob.
pub fn parse_value_json(json: &str) -> Result<Vec<DtValuePart>, String> {
    serde_json::from_str(json).map_err(|e| e.to_string())
}

/// Save-time validation: every finding, addressed by part index.
/// `attribute_ref` needs a non-empty attribute and compiling regex
/// patterns; `node` exclusions must be non-empty element names; a
/// `milestone` part names both its kind and its attribute; a `link`'s
/// fields hold valid parts and no link. A nested finding is addressed
/// by the outer link's index.
pub fn validate_value(parts: &[DtValuePart]) -> Vec<DtValueError> {
    parts
        .iter()
        .enumerate()
        .flat_map(|(i, part)| {
            part_findings(part)
                .into_iter()
                .map(move |message| DtValueError { part_index: i, message })
        })
        .collect()
}

fn part_findings(part: &DtValuePart) -> Vec<String> {
    let mut messages = Vec::new();
    match part {
        DtValuePart::Text { .. }
        | DtValuePart::Counter { .. }
        | DtValuePart::DurableId { .. }
        | DtValuePart::UnitLink {} => {}
        DtValuePart::AttributeRef { attribute, regex, .. } => {
            if attribute.is_empty() {
                messages.push("attribute name must not be empty".into());
            }
            let pattern = match regex {
                None => None,
                Some(AttrRegex::Match { pattern }) => Some(pattern),
                Some(AttrRegex::Sub { pattern, .. }) => Some(pattern),
            };
            if let Some(pattern) = pattern {
                if let Err(e) = Regex::new(pattern) {
                    messages.push(format!("invalid pattern: {e}"));
                }
            }
        }
        DtValuePart::Node { exclude } => {
            if exclude.iter().any(String::is_empty) {
                messages.push("excluded element names must not be empty".into());
            }
        }
        DtValuePart::Milestone { kind, attribute, .. } => {
            if kind.is_empty() {
                messages.push("milestone kind must not be empty".into());
            }
            if attribute.is_empty() {
                messages.push("milestone attribute must not be empty".into());
            }
        }
        DtValuePart::Link { .. } => {}
    }
    for nested in part.nested().flatten() {
        if matches!(nested, DtValuePart::Link { .. }) {
            messages.push("a link cannot contain a link".into());
        } else {
            messages.extend(part_findings(nested));
        }
    }
    messages
}
