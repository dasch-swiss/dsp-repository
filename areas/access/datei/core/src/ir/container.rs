//! The container definition — one element plus attribute predicates on
//! the node itself — and the node matcher it is resolved with.
//!
//! The definition is display-unit configuration in `view_config` under
//! `container.*`. The matcher reads `@xml:id` from the native
//! `nodes.xml_id` column and every other attribute from `attributes`,
//! one attribute query per file.

use std::collections::HashMap;

use super::types::{SlotPickerAttribute, SlotPickerAttributeOp};

pub fn parse_json_or_default<T: for<'de> serde::Deserialize<'de> + Default>(json: Option<&str>) -> T {
    json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default()
}

/// The container definition: which element's occurrences are a view's
/// display units.
///
/// This is display-unit configuration, stored in `view_config` under
/// `container.*`. Read it with
/// [`resolve_container_def`].
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerDef {
    /// The comparison/display unit element.
    pub element: String,
    /// Attribute predicates narrowing it (e.g. `type = "chapter"`).
    pub filter: Vec<SlotPickerAttribute>,
}

/// `true` iff the node satisfies every attribute predicate. `xml:id`
/// lives on the native `nodes.xml_id` column, never in `attributes`.
pub fn matches_filter(
    xml_id: Option<&str>,
    attrs: Option<&HashMap<String, String>>,
    predicates: &[SlotPickerAttribute],
) -> bool {
    predicates.iter().all(|pred| {
        let value = if pred.attr == "xml:id" {
            xml_id
        } else {
            attrs.and_then(|a| a.get(&pred.attr)).map(String::as_str)
        };
        match pred.op {
            SlotPickerAttributeOp::Eq => value == pred.value.as_deref(),
            SlotPickerAttributeOp::Present => value.is_some(),
            SlotPickerAttributeOp::Absent => value.is_none(),
        }
    })
}

/// Whether resolving the container needs `attributes` rows at all: any
/// filter predicate naming a non-`xml:id` attribute. `xml:id` alone is
/// served by the candidates' native column.
pub fn needs_attr_rows(predicates: &[SlotPickerAttribute]) -> bool {
    predicates.iter().any(|p| p.attr != "xml:id")
}

/// One node [`matching_nodes`] returns.
pub struct MatchedNode {
    pub id: i64,
    pub doc_order: i64,
    pub subtree_end: i64,
    pub parent_id: Option<i64>,
}
