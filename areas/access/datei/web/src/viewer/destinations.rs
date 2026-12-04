//! The destinations of a reference: where each entry its row's lookup
//! yields leads. A node the page holds in a text cell is a fragment on the
//! page; any other node is a unit in each view of the surface whose units
//! hold it; an `http`, `https` or `mailto` URL leads out of the edition.
//! Any other entry leads nowhere. Several destinations are listed in a
//! popover, each labelled by where it leads.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use crate::ir::chunk_labels::stored_labels_by_position;
use crate::ir::cross_view::{node_targets_bulk, unit_positions_with_extents, ChunkExtents, NodeTarget};
use crate::ir::query::{durable_ids_bulk, RefTarget};
use crate::ir::view_files::views_bound_to_files;
use crate::ir::{IrError, NodeId, SourceFileId, ViewId};
use crate::processing::dom_generator_ir::{LinkKind, PopoverEntry};
use crate::viewer::entity_links::LinkSurface;
use crate::ReadHandle;

/// What an external target leads to by its scheme: `http` and `https` the
/// web, `mailto` mail; any other scheme nowhere. Load decides which tokens
/// are external targets at all (`ir::resolve::looks_like_url`).
fn external_kind(url: &str) -> Option<LinkKind> {
    if url.starts_with("http://") || url.starts_with("https://") {
        Some(LinkKind::Web)
    } else if url.starts_with("mailto:") {
        Some(LinkKind::Mail)
    } else {
        None
    }
}

/// The in-page address of the element with `durable_id`: its id,
/// percent-encoded, as a fragment.
pub(crate) fn fragment(durable_id: &str) -> String {
    format!("#{}", urlencoding::encode(durable_id))
}

/// Where a reference leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// A node the page holds in a text cell, at `#{durable id}`.
    OnPage { node: NodeId, href: String },
    /// The unit of a view that holds the node, landing on it.
    Unit {
        node: NodeId,
        href: String,
        view: ViewId,
        view_label: String,
        /// The unit's stored label; `None` for a unit without one and for
        /// the one unit of a view without chunks.
        unit_label: Option<String>,
        /// The unit's position in the view's display order, from 0.
        position: usize,
        /// The unit is in the painted view.
        same_view: bool,
    },
    /// An `http` or `https` URL (`LinkKind::Web`) or a `mailto` URL
    /// (`LinkKind::Mail`).
    External { url: String, kind: LinkKind },
}

/// What placing destinations has read of the views, kept for one render:
/// each view's stored unit labels by position and its chunk extents.
#[derive(Default)]
pub struct ViewReads {
    labels: HashMap<ViewId, Vec<Option<String>>>,
    extents: ChunkExtents,
}

/// The destinations of each source's `entries`, in their order and, for
/// one node, in the order of the views' ids; each URL once. `on_page` are
/// the nodes the page shows in its text cells; without a `surface` a node
/// elsewhere leads nowhere. A source with no destination is absent. What
/// it reads of a view goes through `reads`.
pub fn destinations_of(
    conn: &ReadHandle<'_>,
    surface: Option<&LinkSurface>,
    on_page: &HashSet<NodeId>,
    entries: HashMap<NodeId, Vec<RefTarget>>,
    reads: &mut ViewReads,
) -> Result<HashMap<NodeId, Vec<Destination>>, IrError> {
    let mut nodes: Vec<NodeId> = entries
        .values()
        .flatten()
        .filter_map(|t| match t {
            RefTarget::Node(n) => Some(*n),
            _ => None,
        })
        .collect();
    nodes.sort_unstable_by_key(|n| n.0);
    nodes.dedup();
    let durable_ids = durable_ids_bulk(conn, &nodes)?;

    let mut in_views: HashMap<NodeId, Vec<Destination>> = HashMap::new();
    if let Some(surface) = surface {
        let off_page: Vec<NodeId> = nodes
            .iter()
            .filter(|n| !on_page.contains(n) && durable_ids.contains_key(n))
            .copied()
            .collect();
        let mut targets: Vec<NodeTarget> = node_targets_bulk(conn, &off_page)?.into_values().collect();
        targets.sort_unstable_by_key(|t| t.node_id.0);
        let mut files: Vec<SourceFileId> = targets.iter().map(|t| t.source_file_id).collect();
        files.sort_unstable_by_key(|f| f.0);
        files.dedup();
        for view in views_bound_to_files(conn, &files)? {
            let Some(links) = surface.links_into(&view.slug, view.view_id) else {
                continue;
            };
            let positions = unit_positions_with_extents(conn, view.view_id, &targets, &mut reads.extents)?;
            if positions.is_empty() {
                continue;
            }
            let labels = match reads.labels.entry(view.view_id) {
                Entry::Occupied(held) => held.into_mut(),
                Entry::Vacant(slot) => slot.insert(stored_labels_by_position(conn, view.view_id)?),
            };
            for target in &targets {
                let Some(&position) = positions.get(&target.node_id) else {
                    continue;
                };
                in_views.entry(target.node_id).or_default().push(Destination::Unit {
                    node: target.node_id,
                    href: links.landing(&durable_ids[&target.node_id]),
                    view: view.view_id,
                    view_label: view.label.clone(),
                    unit_label: labels.get(position).cloned().flatten(),
                    position,
                    same_view: view.view_id == surface.view_id,
                });
            }
        }
    }

    let mut out = HashMap::new();
    for (source, source_entries) in entries {
        let mut hrefs = HashSet::new();
        let mut destinations = Vec::new();
        for target in source_entries {
            let found = match target {
                RefTarget::Node(node) if on_page.contains(&node) => durable_ids
                    .get(&node)
                    .map(|id| Destination::OnPage { node, href: fragment(id) })
                    .into_iter()
                    .collect(),
                RefTarget::Node(node) => in_views.get(&node).cloned().unwrap_or_default(),
                RefTarget::External(url) => external_kind(&url)
                    .map(|kind| Destination::External { url, kind })
                    .into_iter()
                    .collect(),
                RefTarget::Unresolved => Vec::new(),
            };
            for destination in found {
                let href = match &destination {
                    Destination::OnPage { href, .. } | Destination::Unit { href, .. } => href,
                    Destination::External { url, .. } => url,
                };
                if hrefs.insert(href.clone()) {
                    destinations.push(destination);
                }
            }
        }
        if !destinations.is_empty() {
            out.insert(source, destinations);
        }
    }
    Ok(out)
}

/// Where the painted page is: its view's label, and its unit's position
/// and stored label, as [`Destination::Unit`] has them.
#[derive(Debug)]
pub(crate) struct PagePlace {
    pub(crate) view_label: String,
    pub(crate) unit_label: Option<String>,
    pub(crate) position: usize,
}

/// A destination in the edition, placed for its label.
struct Placed<'d> {
    node: NodeId,
    href: &'d str,
    view_label: &'d str,
    unit_label: Option<&'d str>,
    position: usize,
    same_view: bool,
}

/// The popover entries of `destinations`, a destination on the page placed
/// at `here`. An entry reads "view label: unit label"; the unit label alone
/// when every destination is in the painted view (a URL is in no view); the
/// view label alone for a unit without a label. An entry that would read
/// the same as one at another position adds its unit's position, from 1, in
/// parentheses; entries that would then still read the same, in one unit,
/// each add their ordinal among them, from 1, after a space ("Briefe (3) 1",
/// "Briefe (3) 2"). Entries are sorted by view label, unit label, position
/// and node, which is document order within a file; external entries,
/// labelled by their URL, follow in their own order.
pub(crate) fn popover_entries(destinations: &[Destination], here: &PagePlace) -> Vec<PopoverEntry> {
    let mut placed = Vec::new();
    let mut external = Vec::new();
    for destination in destinations {
        match destination {
            Destination::OnPage { node, href } => placed.push(Placed {
                node: *node,
                href,
                view_label: &here.view_label,
                unit_label: here.unit_label.as_deref(),
                position: here.position,
                same_view: true,
            }),
            Destination::Unit { node, href, view_label, unit_label, position, same_view, .. } => placed.push(Placed {
                node: *node,
                href,
                view_label,
                unit_label: unit_label.as_deref(),
                position: *position,
                same_view: *same_view,
            }),
            Destination::External { url, kind } => {
                external.push(PopoverEntry { href: url.clone(), kind: *kind, label: url.clone() })
            }
        }
    }
    placed.sort_by_key(|p| (p.view_label, p.unit_label, p.position, p.node.0));
    let units_only = external.is_empty() && placed.iter().all(|p| p.same_view);
    let texts: Vec<String> = placed
        .iter()
        .map(|p| match p.unit_label {
            Some(unit) if units_only => unit.to_string(),
            Some(unit) => format!("{}: {unit}", p.view_label),
            None => p.view_label.to_string(),
        })
        .collect();
    // Per text, the position of its first entry, and whether another
    // entry reading the same sits at a different position.
    let mut positions: HashMap<&str, (usize, bool)> = HashMap::new();
    for (p, text) in placed.iter().zip(&texts) {
        let (first, several) = positions.entry(text).or_insert((p.position, false));
        *several |= *first != p.position;
    }
    let labels: Vec<String> = placed
        .iter()
        .zip(&texts)
        .map(|(p, text)| {
            if positions[text.as_str()].1 {
                format!("{text} ({})", p.position + 1)
            } else {
                text.clone()
            }
        })
        .collect();
    // Per label, how many entries carry it, and how many of them are
    // numbered so far; sorting put them in document order.
    let mut alike: HashMap<&str, (usize, usize)> = HashMap::new();
    for label in &labels {
        alike.entry(label).or_default().0 += 1;
    }
    let mut entries: Vec<PopoverEntry> = placed
        .iter()
        .zip(&labels)
        .map(|(p, label)| {
            let (count, numbered) = alike.get_mut(label.as_str()).expect("counted");
            *numbered += 1;
            PopoverEntry {
                href: p.href.to_string(),
                kind: LinkKind::Edition,
                label: if *count > 1 {
                    format!("{label} {numbered}")
                } else {
                    label.clone()
                },
            }
        })
        .collect();
    entries.extend(external);
    entries
}
