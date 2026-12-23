//! The referrers of entries: the inverse of the reference rows' lookups,
//! for the rows that declare a `back_link`.

use std::collections::{HashMap, HashSet};

use crate::ir::cross_view::node_targets_bulk;
use crate::ir::query::{
    element_name_spellings, elements_bulk, elements_with_xml_id_in_files, elements_with_xml_ids_in_files,
    fetch_attributes_bulk, fetch_marker_classes_bulk, file_roots, nodes_by_xml_id_in_file_of, ref_sources_bulk,
    ElementRow,
};
use crate::ir::{IrError, NodeId, SourceFileId};
use crate::processing::references::{candidate_rows, CompiledEntry, CompiledRow};
use crate::processing::selector_match::NodeFacts;
use crate::ReadHandle;

/// An element referring to an entry.
#[derive(Debug)]
pub struct Referrer<'r> {
    pub node: NodeId,
    pub refers: Refers<'r>,
}

/// What makes an element a referrer of an entry.
#[derive(Debug)]
pub enum Refers<'r> {
    /// This row, which declares a `back_link`: the row the unit decided
    /// for the referrer in the current state, or a referrer's first
    /// candidate row when it has no condition, which decides in every
    /// state.
    Under(&'r CompiledRow),
    /// Its [`candidate_rows`], the first of which has a condition; one of
    /// them yields the pair and declares a `back_link`. They decide the
    /// referrer in the state the reader arrives in.
    Candidates(Vec<usize>),
}

/// How a row's lookup leads from a referrer to an entry.
#[derive(Debug, Clone, Copy)]
pub enum Via {
    /// A resolved pointer token of the referrer, as every `pointer` row
    /// looks it up.
    Pointer,
    /// The `id_rule` row of this index: its rule on the referrer's `xml:id`.
    Rule(usize),
}

/// An element a row declaring a `back_link` could make a referrer of an
/// entry.
#[derive(Debug)]
pub struct Referral {
    pub entry: NodeId,
    pub referrer: NodeId,
    pub via: Via,
}

/// What the unit being rendered decided for an element it holds.
pub enum OnUnit<'r> {
    /// No row decides it.
    Undecided,
    /// `row` decides it, keeping its pairs with `entries`.
    Decided { row: &'r CompiledRow, entries: Vec<NodeId> },
}

/// The elements among `in_text_cells` a reference can have as its entry, the
/// only ones with referrers: an element carrying an `xml:id` (`named`),
/// which a fragment, a register or an id rule names, and a file's root
/// element, which a path without a fragment names (`ir::resolve`).
pub(crate) fn nameable(
    conn: &ReadHandle<'_>,
    in_text_cells: &HashSet<NodeId>,
    named: &HashSet<NodeId>,
) -> Result<HashSet<NodeId>, IrError> {
    let roots = file_roots(conn)?;
    Ok(in_text_cells
        .iter()
        .filter(|n| named.contains(n) || roots.contains(n))
        .copied()
        .collect())
}

/// The referrals into `entries` under the rows declaring a `back_link`:
/// for a `pointer` row each element with a resolved pointer token into an
/// entry; for an `id_rule` row each element of an entry's file whose rule
/// names the entry, as the rule's lookup finds it. An element found both
/// ways is listed for each.
pub fn referrer_candidates(
    conn: &ReadHandle<'_>,
    rows: &[CompiledRow],
    entries: &HashSet<NodeId>,
) -> Result<Vec<Referral>, IrError> {
    let back_rows: Vec<(usize, &CompiledRow)> =
        rows.iter().enumerate().filter(|(_, r)| r.back_link.is_some()).collect();
    let mut entry_ids: Vec<NodeId> = entries.iter().copied().collect();
    entry_ids.sort_unstable_by_key(|n| n.0);
    let mut out = Vec::new();

    if back_rows.iter().any(|(_, r)| matches!(r.entry, CompiledEntry::Pointer)) {
        for (entry, sources) in ref_sources_bulk(conn, &entry_ids)? {
            out.extend(
                sources
                    .into_iter()
                    .map(|referrer| Referral { entry, referrer, via: Via::Pointer }),
            );
        }
    }

    let id_rule_rows: Vec<(usize, &CompiledRow)> = back_rows
        .iter()
        .filter(|(_, r)| matches!(r.entry, CompiledEntry::IdRule { .. }))
        .copied()
        .collect();
    let mut id_rule_elements: Vec<&str> = id_rule_rows.iter().map(|(_, r)| r.selector.element()).collect();
    id_rule_elements.sort_unstable();
    id_rule_elements.dedup();
    if !id_rule_elements.is_empty() {
        let mut files: Vec<SourceFileId> = node_targets_bulk(conn, &entry_ids)?
            .values()
            .map(|t| t.source_file_id)
            .collect();
        files.sort_unstable_by_key(|f| f.0);
        files.dedup();
        let names = element_name_spellings(conn, &id_rule_elements)?;
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let entry_xml_ids: HashSet<String> =
            elements_bulk(conn, &entry_ids)?.into_iter().filter_map(|e| e.xml_id).collect();
        // Per (element, named id), the rows whose rule names that id.
        let mut wanted: Vec<(NodeId, String)> = Vec::new();
        let mut rules: HashMap<(NodeId, String), Vec<usize>> = HashMap::new();
        let mut name_by = |element: &ElementRow, rows: &[(usize, &CompiledRow)]| {
            let Some(xml_id) = element.xml_id.as_deref() else {
                return;
            };
            for &(i, row) in rows {
                let Some(named) = row.entry.named_id(xml_id) else {
                    continue;
                };
                if !entry_xml_ids.contains(&named) {
                    continue;
                }
                let pair = (element.node_id, named);
                let naming = rules.entry(pair.clone()).or_default();
                if naming.is_empty() {
                    wanted.push(pair);
                }
                naming.push(i);
            }
        };
        // A rule that is exactly invertible can only name an entry from the
        // elements whose id is its prefix and the entry's id.
        let mut invertible: Vec<(usize, &CompiledRow, &str)> = Vec::new();
        let mut others: Vec<(usize, &CompiledRow)> = Vec::new();
        for &(i, row) in &id_rule_rows {
            match &row.entry {
                CompiledEntry::IdRule { inverse_prefix: Some(prefix), .. } => invertible.push((i, row, prefix)),
                _ => others.push((i, row)),
            }
        }
        for &(i, row, prefix) in &invertible {
            let mut ids: Vec<String> = entry_xml_ids.iter().map(|e| format!("{prefix}{e}")).collect();
            ids.sort_unstable();
            for element in elements_with_xml_ids_in_files(conn, &files, &ids, &names)? {
                name_by(&element, &[(i, row)]);
            }
        }
        if !others.is_empty() {
            for element in elements_with_xml_id_in_files(conn, &files, &names)? {
                name_by(&element, &others);
            }
        }
        for naming in rules.values_mut() {
            naming.sort_unstable();
        }
        for (pair, entry) in nodes_by_xml_id_in_file_of(conn, &wanted)? {
            if !entries.contains(&entry) {
                continue;
            }
            out.extend(
                rules[&pair]
                    .iter()
                    .map(|&i| Referral { entry, referrer: pair.0, via: Via::Rule(i) }),
            );
        }
    }
    Ok(out)
}

/// Per entry, its referrers among `candidates` whose row declares a
/// `back_link`, in node order. A referrer the unit holds (`on_unit`)
/// refers under its deciding row, to the entries that row kept. Any other
/// is decided by its [`candidate_rows`]: a first one without a condition
/// decides it in every state ([`Refers::Under`]); otherwise they decide it
/// in the state the reader arrives in ([`Refers::Candidates`]). Only a
/// row with the referral's lookup and a `back_link` makes it a referrer.
/// An element is not its own referrer.
pub fn referrers<'r>(
    conn: &ReadHandle<'_>,
    rows: &'r [CompiledRow],
    candidates: &[Referral],
    on_unit: &HashMap<NodeId, OnUnit<'r>>,
) -> Result<HashMap<NodeId, Vec<Referrer<'r>>>, IrError> {
    let mut elsewhere: Vec<NodeId> = candidates
        .iter()
        .map(|c| c.referrer)
        .filter(|n| !on_unit.contains_key(n))
        .collect();
    elsewhere.sort_unstable_by_key(|n| n.0);
    elsewhere.dedup();
    let elsewhere_rows = candidate_rows_bulk(conn, rows, &elements_bulk(conn, &elsewhere)?)?;

    // Per pair of entry and referrer outside the unit, the lookups that
    // lead from the referrer to the entry.
    let mut lookups: HashMap<(NodeId, NodeId), Vec<Via>> = HashMap::new();
    let mut found: Vec<(NodeId, NodeId, Option<&'r CompiledRow>)> = Vec::new();
    for c in candidates {
        if c.entry == c.referrer {
            continue;
        }
        match on_unit.get(&c.referrer) {
            Some(OnUnit::Undecided) => {}
            Some(OnUnit::Decided { row, entries }) => {
                if row.back_link.is_some() && entries.contains(&c.entry) {
                    found.push((c.entry, c.referrer, Some(*row)));
                }
            }
            None => {
                let vias = lookups.entry((c.entry, c.referrer)).or_default();
                if vias.is_empty() {
                    found.push((c.entry, c.referrer, None));
                }
                vias.push(c.via);
            }
        }
    }

    found.sort_by_key(|(entry, referrer, _)| (entry.0, referrer.0));
    found.dedup_by_key(|(entry, referrer, _)| (*entry, *referrer));
    let mut out: HashMap<NodeId, Vec<Referrer<'r>>> = HashMap::new();
    for (entry, referrer, decided) in found {
        let refers = match decided {
            Some(row) => Refers::Under(row),
            None => {
                let vias = &lookups[&(entry, referrer)];
                // The row makes the pair a referral with a back-link.
                let refers = |i: usize| {
                    rows[i].back_link.is_some()
                        && vias.iter().any(|via| match via {
                            Via::Pointer => matches!(rows[i].entry, CompiledEntry::Pointer),
                            Via::Rule(rule) => *rule == i,
                        })
                };
                let Some(pair_rows) = elsewhere_rows.get(&referrer) else {
                    continue;
                };
                match pair_rows.as_slice() {
                    [first, ..] if rows[*first].condition.is_none() => {
                        if !refers(*first) {
                            continue;
                        }
                        Refers::Under(&rows[*first])
                    }
                    _ if pair_rows.iter().any(|&i| refers(i)) => Refers::Candidates(pair_rows.clone()),
                    _ => continue,
                }
            }
        };
        out.entry(entry).or_default().push(Referrer { node: referrer, refers });
    }
    Ok(out)
}

/// The [`candidate_rows`] of each of `elements` that has any.
pub(crate) fn candidate_rows_bulk(
    conn: &ReadHandle<'_>,
    rows: &[CompiledRow],
    elements: &[ElementRow],
) -> Result<HashMap<NodeId, Vec<usize>>, IrError> {
    let nodes: Vec<NodeId> = elements.iter().map(|e| e.node_id).collect();
    let attributes = fetch_attributes_bulk(conn, &nodes)?;
    let markers = fetch_marker_classes_bulk(conn, &nodes)?;
    let mut out = HashMap::new();
    for element in elements {
        let attrs: Vec<(String, String)> = attributes
            .get(&element.node_id)
            .into_iter()
            .flatten()
            .map(|a| (a.name.clone(), a.value.clone()))
            .collect();
        let facts = NodeFacts::from_open(&element.name, &attrs, markers.get(&element.node_id));
        let candidates = candidate_rows(rows, &facts);
        if !candidates.is_empty() {
            out.insert(element.node_id, candidates);
        }
    }
    Ok(out)
}
