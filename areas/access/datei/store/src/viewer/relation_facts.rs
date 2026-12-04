//! The relation facts a condition's `hasDescendant` / `hasAncestor`
//! family reads: the attribute values of a subject's descendants or
//! ancestors, gathered in bulk before evaluation.

use std::collections::HashMap;

pub use datei_core::viewer::dt_paint::subject_relation_calls;

use crate::ir::error::IrError;
use crate::ir::query::{element_name_spellings, relation_attribute_values, RelativeAxis};
use crate::ir::types::NodeId;
use crate::processing::dt_condition::{Relation, RelationCall};

/// The stored spellings of each relation-call element, resolved once
/// per render by [`resolve_spellings`].
pub type Spellings = HashMap<String, Vec<String>>;

/// The stored spellings the IR holds for every element `calls` name,
/// from one pass over the element names.
pub fn resolve_spellings(conn: &impl crate::Reads, calls: &[RelationCall]) -> Result<Spellings, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out: Spellings = HashMap::new();
    if calls.is_empty() {
        return Ok(out);
    }
    let elements: Vec<&str> = calls.iter().map(|c| c.element.as_str()).collect();
    let stored = element_name_spellings(conn, &elements)?;
    for call in calls {
        out.entry(call.element.clone()).or_insert_with(|| {
            stored
                .iter()
                .filter(|s| s.eq_ignore_ascii_case(&call.element))
                .cloned()
                .collect()
        });
    }
    Ok(out)
}

/// For each of `subjects`, the attribute values every call finds on its
/// relatives. One bulk query per call; none when `calls` is empty.
pub fn gather(
    conn: &impl crate::Reads,
    calls: &[RelationCall],
    spellings: &Spellings,
    subjects: &[NodeId],
) -> Result<HashMap<NodeId, HashMap<RelationCall, Vec<String>>>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out: HashMap<NodeId, HashMap<RelationCall, Vec<String>>> = HashMap::new();
    if subjects.is_empty() {
        return Ok(out);
    }
    for call in calls {
        let axis = match call.relation {
            Relation::Descendant => RelativeAxis::Descendant,
            Relation::Ancestor => RelativeAxis::Ancestor,
        };
        let names = spellings.get(&call.element).map(Vec::as_slice).unwrap_or_default();
        let found = relation_attribute_values(conn, axis, subjects, names, &call.attr)?;
        for (node, values) in found {
            out.entry(node).or_default().insert(call.clone(), values);
        }
    }
    Ok(out)
}
