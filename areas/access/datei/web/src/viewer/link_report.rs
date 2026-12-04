//! The link report: the targets a view's reference rows would link that
//! resolve to nothing.

use crate::ir::query::{
    element_name_spellings, elements_with_xml_id_in_files, nodes_by_xml_id_in_file_of, unnamed_rule_targets,
    unresolved_tokens_in_files, ElementRow, UnresolvedTarget,
};
use crate::ir::view_config::resolve_reference_rows;
use crate::ir::view_files::{list_bindings, ViewFileKind};
use crate::ir::{IrError, ViewId};
use crate::processing::references::CompiledEntry;
use crate::viewer::back_links::candidate_rows_bulk;
use crate::ReadHandle;

/// The unresolved targets of the elements of `view`'s TEI files, under
/// every row that could decide an element in some state (its
/// [`candidate_rows`](crate::processing::references::candidate_rows)):
/// each unresolved pointer token of an element with a `pointer` candidate
/// row, and for each `id_rule` candidate row of an element, the `xml:id`
/// its rule names when no element of its file carries it. By file path, then in document order,
/// then as [`unresolved_tokens_in_files`] orders one element's tokens.
pub fn unresolved_targets(conn: &ReadHandle<'_>, view: ViewId) -> Result<Vec<UnresolvedTarget>, IrError> {
    let rows = resolve_reference_rows(conn, view)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let files: Vec<_> = list_bindings(conn, view)?
        .into_iter()
        .filter(|b| b.kind == ViewFileKind::Tei)
        .map(|b| b.source_file_id)
        .collect();
    let tokens = unresolved_tokens_in_files(conn, &files)?;
    let mut sources: Vec<ElementRow> = tokens.iter().map(|t| t.source.clone()).collect();
    sources.sort_unstable_by_key(|e| e.node_id.0);
    sources.dedup_by_key(|e| e.node_id);
    let candidates = candidate_rows_bulk(conn, &rows, &sources)?;
    let mut out: Vec<UnresolvedTarget> = tokens
        .into_iter()
        .filter(|t| {
            candidates
                .get(&t.source.node_id)
                .is_some_and(|candidates| candidates.iter().any(|&i| matches!(rows[i].entry, CompiledEntry::Pointer)))
        })
        .collect();
    let mut rule_elements: Vec<&str> = rows
        .iter()
        .filter(|r| matches!(r.entry, CompiledEntry::IdRule { .. }))
        .map(|r| r.selector.element())
        .collect();
    rule_elements.sort_unstable();
    rule_elements.dedup();
    if !rule_elements.is_empty() {
        let names = element_name_spellings(conn, &rule_elements)?;
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let elements = elements_with_xml_id_in_files(conn, &files, &names)?;
        let rule_candidates = candidate_rows_bulk(conn, &rows, &elements)?;
        let mut wanted: Vec<(ElementRow, String)> = Vec::new();
        for e in elements {
            let (Some(candidates), Some(xml_id)) = (rule_candidates.get(&e.node_id), e.xml_id.as_deref()) else {
                continue;
            };
            let mut named: Vec<String> = Vec::new();
            for &i in candidates {
                if let Some(id) = rows[i].entry.named_id(xml_id) {
                    if !named.contains(&id) {
                        named.push(id);
                    }
                }
            }
            wanted.extend(named.into_iter().map(|id| (e.clone(), id)));
        }
        let pairs: Vec<_> = wanted.iter().map(|(e, id)| (e.node_id, id.clone())).collect();
        let found = nodes_by_xml_id_in_file_of(conn, &pairs)?;
        wanted.retain(|(e, id)| !found.contains_key(&(e.node_id, id.clone())));
        out.extend(unnamed_rule_targets(conn, wanted)?);
    }
    // Stable: one element's tokens keep their order.
    out.sort_by(|a, b| (&a.source_path, a.doc_order).cmp(&(&b.source_path, b.doc_order)));
    Ok(out)
}
