//! Load XML bytes into the IR.
//!
//! `IrDb::load_source_file(sf, xml)` is the single entry point. It runs
//! end-to-end under one SQLite transaction:
//!
//! 1. Pre-flight: explicit per-file DELETEs of dependent rows for `sf` (reload is idempotent; cf.
//!    step 1 / scope contract).
//! 2. Walk the XML stream with [`crate::tei::parser::parse_tei_for_load`].
//! 3. Insert one row per element / text node into `nodes`, with attributes mirrored into
//!    `attributes`, prefix definitions into `prefix_defs`, and pointer-attribute tokens into
//!    `pending_pointers`.
//! 4. UPDATE `subtree_end` on each `End` event so the row's range is closed.
//! 5. Stamp `source_files.content_hash` and `loaded_at`.
//!
//! Whitespace follows TEI P5's model (§1.3.1.1.6): a text node stores each
//! run of XML whitespace as one space, and loses it at its element's edges;
//! whitespace between two tags is no node but a [`Gap`] on `ws_before` /
//! `ws_trailing` (see [`StackFrame::next_gap`]).
//!
//! Comments / PIs / `Decl` / `DocType` are skipped.
//! `CData` is treated as `Text`. `xml:id` collisions are suffixed in the
//! stored `nodes.xml_id`; the source XML on disk is **never modified**.

use std::collections::HashMap;

use indexmap::IndexMap;
use quick_xml::events::Event;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use super::cancel::Cancel;
use super::durable_id::{self, IdBody};
use super::error::IrError;
use super::node_marker_classes::write_markers;
use super::prefixdef::PrefixDefCollector;
use super::spacing::{self, Marked, Matches};
use super::types::{Gap, LoadStats, NodeId, PointerConfig, SourceFileId, WhitespaceConfig};
use super::{content_model, IrDb};
use crate::core::ProcessingModel;
use crate::odd::conflict::ConflictMap;
use crate::odd::{ElementContext, SourceModelExtractor};
use crate::prefix::NO_PREFIX;
use crate::processing::selector_match::NodeFacts;
use crate::tei::parser::{is_namespaced_xml_id, parse_tei_for_load, TEI_NS, XML_NS};

/// In-transaction primitive used both by [`IrDb::load_source_file`]
/// (which opens its own transaction) and by lifecycle hooks running
/// inside [`super::lifecycle::LifecycleTx`] (which already have an
/// open `BEGIN IMMEDIATE`).
///
/// Caller must guarantee that `conn` is inside an open transaction.
/// The function issues raw SQL on the connection; statements run
/// inside whichever transaction is currently open.
///
/// This is the compatibility wrapper: callers without an ODD-derived
/// [`ProcessingModel`] use this signature and get no source-model
/// extractor markers (behaviour byte-identical to before extractors were
/// introduced). Callers that do have a `ProcessingModel` should use
/// [`load_in_conn_ex`] and pass extractors built from
/// [`crate::odd::extractors`].
pub fn load_in_conn(
    conn: &Connection,
    sf: SourceFileId,
    xml: &str,
    pointer_config: &PointerConfig,
    whitespace_config: &WhitespaceConfig,
    conflict_map: &ConflictMap,
) -> Result<LoadStats, IrError> {
    load_in_conn_ex(
        conn,
        sf,
        xml,
        pointer_config,
        whitespace_config,
        conflict_map,
        None,
        &[],
        Cancel::NEVER,
    )
}

/// Extended form of [`load_in_conn`] that additionally accepts an
/// ODD-derived [`ProcessingModel`] and a slice of registered
/// [`SourceModelExtractor`]s. When both are provided, every extractor whose
/// `applies_to()` returns true contributes marker classes to matching
/// elements alongside the existing `datei-no-*` markers from
/// [`ConflictMap`]. `cancel` is asked between the XML events of the walk.
#[allow(clippy::too_many_arguments)]
pub fn load_in_conn_ex(
    conn: &Connection,
    sf: SourceFileId,
    xml: &str,
    pointer_config: &PointerConfig,
    whitespace_config: &WhitespaceConfig,
    conflict_map: &ConflictMap,
    processing_model: Option<&ProcessingModel>,
    extractors: &[Box<dyn SourceModelExtractor>],
    cancel: Cancel<'_>,
) -> Result<LoadStats, IrError> {
    let sf_id = sf.0;

    // --- Extractor activation (once per load) --------------------------
    // Publisher-agnostic: load asks each registered extractor whether it
    // applies to the current ProcessingModel. Extractors that say "no" are
    // dropped for the entire walk so we pay no per-element cost for them.
    //
    // When `processing_model` is `None` we simply have no source model to
    // consult and skip all extractors — the existing `datei-no-*` markers
    // stamped from `conflict_map` still work unchanged.
    let active_extractors: Vec<&dyn SourceModelExtractor> = match processing_model {
        Some(pm) => extractors.iter().map(|e| e.as_ref()).filter(|e| e.applies_to(pm)).collect(),
        None => Vec::new(),
    };
    if let Some(pm) = processing_model {
        tracing::debug!(
            source_file = sf_id,
            active_extractors = active_extractors.len(),
            processing_model_ident = %pm.ident,
            "load: source-model extractors activated"
        );
    }

    // The ids this file carried before this load replaced it. Read here,
    // ahead of the deletes below, because reload is delete-then-insert
    // inside one transaction — so both sides of the diff are available
    // without any snapshot. Empty on a first load.
    let ids_before: std::collections::HashSet<String> = {
        let mut stmt = conn.prepare(
            "SELECT durable_id FROM nodes              WHERE source_file_id = ?1 AND durable_id IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![sf_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<_, _>>()?
    };

    // The search index and the field values are built from the rows this
    // load replaces.
    super::db::clear_built_indexes(conn)?;

    // The images this file's anchors bind, which go with its nodes below.
    let images_before = super::image_resolve::images_of_file(conn, sf)?;

    // --- 1. Pre-flight: clear dependent rows for this source file -------
    // Order matters because of FK constraints, even though we do not rely
    // on cascades through nodes.parent_id.
    //
    // `route_map.root_node_id` references `nodes(id)` with no CASCADE —
    // deliberately, so chunk geometry cannot be silently orphaned — so
    // a chunk rooted in this file blocks the `DELETE FROM nodes` below
    // unless it goes first. Only this file's chunks go, across every
    // view that binds it: those nodes are about to cease to exist, so
    // no view may keep a chunk rooted in one. A rebuild re-derives
    // them. `chunk_labels` / `chunk_orders` rows for those roots go
    // with the `nodes` delete below, which they do cascade from — the
    // same outcome those tables give a root that stops being a chunk.
    conn.execute(
        "DELETE FROM route_map WHERE root_node_id IN \
         (SELECT id FROM nodes WHERE source_file_id = ?1)",
        params![sf_id],
    )?;
    conn.execute(
        "DELETE FROM ref_edges WHERE source_node_id IN \
         (SELECT id FROM nodes WHERE source_file_id = ?1)",
        params![sf_id],
    )?;
    conn.execute(
        "DELETE FROM ref_edges WHERE target_node_id IN \
         (SELECT id FROM nodes WHERE source_file_id = ?1)",
        params![sf_id],
    )?;
    conn.execute("DELETE FROM pending_pointers WHERE source_file_id = ?1", params![sf_id])?;
    conn.execute("DELETE FROM prefix_defs WHERE source_file_id = ?1", params![sf_id])?;
    conn.execute(
        "DELETE FROM attributes WHERE node_id IN \
         (SELECT id FROM nodes WHERE source_file_id = ?1)",
        params![sf_id],
    )?;
    conn.execute("DELETE FROM nodes WHERE source_file_id = ?1", params![sf_id])?;

    // The file half of every `durable_id` in this file. One query and one
    // hash per file — never per element.
    let file_token: String = {
        let path: String =
            conn.query_row("SELECT original_path FROM source_files WHERE id = ?1", params![sf_id], |r| {
                r.get(0)
            })?;
        durable_id::file_token(&path)
    };

    // --- 2. Walk the XML stream -----------------------------------------
    let mut reader = parse_tei_for_load(xml);
    let mut buf = Vec::with_capacity(8192);

    let mut stack: Vec<StackFrame> = Vec::with_capacity(64);
    let mut doc_order: i64 = 0;
    let mut root_child_ordinal: i64 = 0; // ordinal counter when stack is empty
                                         // Position among the *element* nodes of this file,
                                         // 1-based. Counted separately from `doc_order` (which
                                         // advances for text nodes too) so pretty-printing the XML
                                         // cannot renumber a durable id.
    let mut element_ordinal: u64 = 0;
    let mut xml_id_seen: HashMap<String, u32> = HashMap::new();
    let mut prefix_collector = PrefixDefCollector::new();

    let mut stats = LoadStats::default();

    let overrides = spacing::compile(&whitespace_config.overrides)?;
    let mut marked: Vec<Marked> = Vec::new();

    // Prepared statements (cached for the duration of the TX).
    //
    // `depth` is written directly at load time so the render path
    // can read it without walking `parent_id`. Element rows get
    // `depth = parent.depth + 1` (root = 0); text rows get the same
    // depth as their parent + 1.
    //
    // `namespace` records the element's namespace URI. TEI default-NS
    // and unbound element names map to NULL; foreign-NS elements
    // (e.g. SVG, MathML) store the URI verbatim so the renderer can
    // emit `<tei-x-{name} data-ns="{uri}">`. Text rows always store
    // NULL.
    let mut insert_element = conn.prepare_cached(
        "INSERT INTO nodes(source_file_id, parent_id, ordinal, doc_order, subtree_end, \
         kind, element_name, xml_id, xml_id_collision, text_value, depth, namespace, \
         durable_id, ws_before) \
         VALUES(?1, ?2, ?3, ?4, ?5, 'element', ?6, ?7, ?8, NULL, ?9, ?10, ?11, ?12)",
    )?;
    let mut insert_text = conn.prepare_cached(
        "INSERT INTO nodes(source_file_id, parent_id, ordinal, doc_order, subtree_end, \
         kind, element_name, xml_id, xml_id_collision, text_value, depth, namespace, \
         durable_id, ws_before) \
         VALUES(?1, ?2, ?3, ?4, ?5, 'text', NULL, NULL, 0, ?6, ?7, NULL, NULL, ?8)",
    )?;
    let mut insert_attribute =
        conn.prepare_cached("INSERT INTO attributes(node_id, name, value) VALUES(?1, ?2, ?3)")?;
    let mut insert_pending_pointer = conn.prepare_cached(
        "INSERT INTO pending_pointers(source_node_id, source_file_id, attr_name, position, raw_token) \
         VALUES(?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut close_element = conn.prepare_cached("UPDATE nodes SET subtree_end = ?1, ws_trailing = ?2 WHERE id = ?3")?;

    for event_idx in 0.. {
        cancel.check_row(event_idx)?;
        let event = reader.read_event_into(&mut buf).map_err(|e| {
            IrError::Tei(crate::core::TeiParseError::XmlParse { position: doc_order as usize, message: e.to_string() })
        })?;

        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_empty = matches!(event, Event::Empty(_));

                let (elem_ns, local) = reader.resolver().resolve_element(e.name());
                let element_name = std::str::from_utf8(local.as_ref())
                    .map_err(|err| {
                        IrError::Tei(crate::core::TeiParseError::XmlParse {
                            position: doc_order as usize,
                            message: format!("non-UTF8 element name: {err}"),
                        })
                    })?
                    .to_string();

                // Schema v4: record the element's namespace URI for
                // anything that is NOT the TEI default namespace and NOT
                // unbound. TEI-NS and unbound elements both render as
                // plain `<tei-{name}>` so we collapse them to NULL.
                let namespace_uri: Option<String> = match &elem_ns {
                    quick_xml::name::ResolveResult::Bound(ns) if ns.as_ref() == TEI_NS => None,
                    quick_xml::name::ResolveResult::Bound(ns) => Some(
                        std::str::from_utf8(ns.as_ref())
                            .map_err(|err| {
                                IrError::Tei(crate::core::TeiParseError::XmlParse {
                                    position: doc_order as usize,
                                    message: format!("non-UTF8 element namespace URI: {err}"),
                                })
                            })?
                            .to_string(),
                    ),
                    quick_xml::name::ResolveResult::Unbound | quick_xml::name::ResolveResult::Unknown(_) => None,
                };

                // The parent's character data before this tag is its own
                // child, ahead of this element in document order.
                if let Some(frame) = stack.last_mut() {
                    frame.note_start_edge();
                    flush_text(frame, false, &mut insert_text, sf_id, &mut doc_order, &mut stats)?;
                }

                // Compute parent_id and ordinal *before* incrementing
                // doc_order, so this row's doc_order is the current
                // counter post-increment.
                doc_order += 1;
                let (parent_id, ordinal, depth, ws_before) = match stack.last_mut() {
                    Some(frame) => {
                        let gap = frame.next_gap();
                        let ord = frame.child_ordinal;
                        frame.child_ordinal += 1;
                        (Some(frame.node_id), ord, frame.depth + 1, gap)
                    }
                    None => {
                        let ord = root_child_ordinal;
                        root_child_ordinal += 1;
                        (None, ord, 0u32, Gap::None)
                    }
                };
                if ws_before.prints_space() {
                    if let Some(own) = stack.last_mut().and_then(|f| f.own_text.as_mut()) {
                        own.push(' ');
                    }
                }
                let element_only =
                    content_model::is_element_only(whitespace_config, &element_name, namespace_uri.is_none());

                // --- attribute pass: we need xml:id for the nodes row,
                // and we want to scan attributes only once.
                let mut xml_id_value: Option<String> = None;
                // Collected (name, value) pairs that will go into attributes.
                let mut attr_rows: Vec<(String, String)> = Vec::new();
                // Collected prefixDef triple if applicable.
                let mut prefix_ident: Option<String> = None;
                let mut prefix_match: Option<String> = None;
                let mut prefix_replacement: Option<String> = None;

                for attr_result in e.attributes() {
                    let attr = attr_result.map_err(|err| {
                        IrError::Tei(crate::core::TeiParseError::XmlParse {
                            position: doc_order as usize,
                            message: err.to_string(),
                        })
                    })?;

                    let (attr_ns, attr_local) = reader.resolver().resolve_attribute(attr.key);
                    let local_name = std::str::from_utf8(attr_local.as_ref())
                        .map_err(|err| {
                            IrError::Tei(crate::core::TeiParseError::XmlParse {
                                position: doc_order as usize,
                                message: format!("non-UTF8 attribute name: {err}"),
                            })
                        })?
                        .to_string();

                    let raw_value = std::str::from_utf8(&attr.value).map_err(|err| {
                        IrError::Tei(crate::core::TeiParseError::XmlParse {
                            position: doc_order as usize,
                            message: format!("non-UTF8 attribute value: {err}"),
                        })
                    })?;
                    let value = quick_xml::escape::unescape(raw_value)
                        .map_err(|err| {
                            IrError::Tei(crate::core::TeiParseError::XmlParse {
                                position: doc_order as usize,
                                message: err.to_string(),
                            })
                        })?
                        .to_string();

                    // Skip xmlns declarations entirely; namespace decls are not preserved.
                    if local_name == "xmlns" {
                        continue;
                    }
                    if matches!(&attr_ns, quick_xml::name::ResolveResult::Bound(ns) if ns.as_ref() == b"http://www.w3.org/2000/xmlns/")
                    {
                        continue;
                    }

                    // Namespaced xml:id only.
                    if is_namespaced_xml_id(&attr_ns, &local_name) {
                        xml_id_value = Some(value);
                        continue;
                    }

                    // For non-xml:id attributes bound to the XML namespace
                    // (e.g. `xml:lang`, `xml:space`, `xml:base`), qualify
                    // the stored name with an `xml:` prefix so the row
                    // does not collide with a bare attribute of the same
                    // local name (e.g. user-defined `lang`). Bare `id`
                    // (no namespace) is NOT xml:id and stays
                    // as `id`.
                    let attr_name = if matches!(
                        &attr_ns,
                        quick_xml::name::ResolveResult::Bound(ns) if ns.as_ref() == XML_NS
                    ) {
                        format!("xml:{local_name}")
                    } else {
                        local_name
                    };

                    // Capture prefixDef-relevant attributes when on a
                    // <prefixDef> element. We still write the attribute
                    // row normally below; this is purely an additional
                    // mirror into prefix_defs.
                    if element_name == "prefixDef" {
                        match attr_name.as_str() {
                            "ident" => prefix_ident = Some(value.clone()),
                            "matchPattern" => prefix_match = Some(value.clone()),
                            "replacementPattern" => prefix_replacement = Some(value.clone()),
                            _ => {}
                        }
                    }

                    attr_rows.push((attr_name, value));
                }

                // Normalise xml:id (collision handling).
                let (xml_id_stored, xml_id_collision) = match xml_id_value {
                    None => (None, 0u32),
                    Some(orig) => {
                        let count = xml_id_seen.entry(orig.clone()).or_insert(0);
                        *count += 1;
                        if *count == 1 {
                            (Some(orig), 0)
                        } else {
                            let occurrence = *count;
                            tracing::warn!(
                                "duplicate xml:id '{}' (occurrence {}) in source_file_id {}",
                                orig,
                                occurrence,
                                sf_id
                            );
                            stats.xml_id_collisions += 1;
                            (Some(format!("{orig}__dup{occurrence}")), occurrence)
                        }
                    }
                };

                // Durable id. This arm serves both `Start` and `Empty`,
                // so a self-closing element is numbered here too.
                //
                // A collided `xml:id` falls back to the ordinal body: the
                // `__dup{n}` suffix is assigned by document-order
                // occurrence, so inserting an earlier duplicate would
                // renumber the later ones — and a doubly-declared id is
                // not a usable anchor anyway.
                element_ordinal += 1;
                let durable = durable_id::build(
                    &file_token,
                    match (&xml_id_stored, xml_id_collision) {
                        (Some(id), 0) => IdBody::XmlId(id),
                        _ => IdBody::Ordinal(element_ordinal),
                    },
                );

                // Insert the element row.
                // subtree_end placeholder == doc_order; UPDATEd on End.
                // For Empty events we never UPDATE because the element
                // is a leaf and its subtree ends at its own doc_order.
                let subtree_end_placeholder = doc_order;
                insert_element.execute(params![
                    sf_id,
                    parent_id,
                    ordinal,
                    doc_order,
                    subtree_end_placeholder,
                    element_name,
                    xml_id_stored,
                    xml_id_collision,
                    depth,
                    namespace_uri,
                    durable,
                    ws_before.as_i64(),
                ])?;
                let node_id = conn.last_insert_rowid();
                stats.elements += 1;
                let mut matches = if overrides.is_empty() {
                    None
                } else {
                    overrides.matching(&NodeFacts::from_open(&element_name, &attr_rows, None))
                };
                if namespace_uri.is_none()
                    && stack.last().is_some_and(|f| !f.element_only)
                    && spacing::breaks_inside_a_word(&element_name, &attr_rows)
                {
                    matches.get_or_insert_default().add_break_inside_a_word();
                }

                // Insert attribute rows.
                for (name, value) in &attr_rows {
                    insert_attribute.execute(params![node_id, name, value])?;
                    stats.attributes += 1;

                    // Pointer-attribute tokenisation.
                    if pointer_config.matches(name, &element_name) {
                        for (position, token) in (0_i64..).zip(value.split_whitespace()) {
                            insert_pending_pointer.execute(params![node_id, sf_id, name, position, token,])?;
                            stats.pending_pointers += 1;
                        }
                    }
                }

                // --- Marker-class stamping (conflict markers + extractors) ----
                // Two independent sources contribute marker classes for a
                // node, both persisted into the same `node_marker_classes`
                // table:
                //
                // 1. Conflict-analyser `datei-no-{attr}` markers. For each attribute referenced by
                //    ANY model on this element's elementSpec, stamp `datei-no-{attr}` iff the
                //    element does NOT carry that attribute. The lookup is done with the lowercased
                //    element name so `<persName>` ↔ analyser key `persname` matches.
                //
                // 2. Source-model extractor markers (e.g. Publisher behaviour/level). Each active
                //    extractor is asked what it wants stamped on this element; the returned strings
                //    are treated as opaque here — load owes no knowledge of publisher vocabulary.
                //
                // We only issue the single `write_markers` call if at
                // least one source contributed a marker.
                let element_key_lc = element_name.to_ascii_lowercase();
                let mut markers: Vec<String> = Vec::new();

                if let Some(referenced) = conflict_map.attrs_referenced.get(&element_key_lc) {
                    if !referenced.is_empty() {
                        // Build a quick set of this element's attribute
                        // names for membership testing. Attribute names
                        // are case-sensitive in TEI, but the analyser's
                        // `attrs_referenced` keys are stored verbatim
                        // (from predicates like `@rend='bold'`), so we
                        // compare directly without case-folding.
                        let present: std::collections::HashSet<&str> =
                            attr_rows.iter().map(|(name, _)| name.as_str()).collect();
                        markers.extend(
                            referenced
                                .iter()
                                .filter(|attr| !present.contains(attr.as_str()))
                                .map(|attr| format!("{NO_PREFIX}{}", attr.to_ascii_lowercase())),
                        );
                    }
                }

                if !active_extractors.is_empty() {
                    // Materialise ancestor-name list (outermost first) from
                    // the stack. Cheap enough to rebuild per element; the
                    // stack depth is small in practice.
                    let ancestor_names: Vec<String> = stack.iter().map(|f| f.element_name.clone()).collect();
                    // Attributes as IndexMap<String, String> for the
                    // neutral ElementContext contract. Duplicate attribute
                    // names cannot occur (XML forbids them), so overwrite
                    // is a no-op in practice.
                    let mut attrs_map: IndexMap<String, String> = IndexMap::with_capacity(attr_rows.len());
                    for (name, value) in &attr_rows {
                        attrs_map.insert(name.clone(), value.clone());
                    }
                    let ctx = ElementContext {
                        element_name: &element_key_lc,
                        attributes: &attrs_map,
                        ancestor_names: &ancestor_names,
                    };
                    if let Some(pm) = processing_model {
                        for ext in &active_extractors {
                            let resolved = ext.resolve(pm, &ctx);
                            markers.extend(resolved.marker_classes);
                        }
                    }
                }

                if !markers.is_empty() {
                    // Determinism: write markers in sorted order so the
                    // table contents are reproducible across reloads
                    // (HashSet iteration is unordered, extractor order
                    // is stable but we sort anyway for byte-equivalence
                    // with the pre-extractor emission).
                    markers.sort();
                    markers.dedup();
                    let class_refs: Vec<&str> = markers.iter().map(String::as_str).collect();
                    write_markers(conn, NodeId(node_id), &class_refs)?;
                }

                // prefixDef mirror (in addition to attribute rows).
                if element_name == "prefixDef" {
                    prefix_collector.capture(
                        prefix_ident.as_deref(),
                        prefix_match.as_deref(),
                        prefix_replacement.as_deref(),
                    );
                }

                if !is_empty {
                    // `xml:space` opens or closes a preserve scope; any value
                    // other than `preserve` counts as `default`.
                    let preserve = whitespace_config.honour_xml_space
                        && match attr_rows.iter().find(|(name, _)| name == "xml:space") {
                            Some((_, value)) => value == "preserve",
                            None => stack.last().is_some_and(|f| f.preserve),
                        };
                    let gathers = matches.as_ref().is_some_and(|m| !m.before_patterned.is_empty())
                        || stack.last().is_some_and(|f| f.own_text.is_some());
                    stack.push(StackFrame {
                        node_id,
                        child_ordinal: 0,
                        depth,
                        element_name: element_key_lc.clone(),
                        element_only,
                        text: String::new(),
                        gap_has_ws: false,
                        preserve,
                        parent_id,
                        ordinal,
                        matches,
                        own_text: gathers.then(String::new),
                        start_edge_ws: false,
                    });
                } else if let (Some(m), Some(parent_id)) = (matches, parent_id) {
                    marked.push(Marked {
                        parent_id,
                        ordinal,
                        before: [m.before, overrides.decided(&m.before_patterned, "")].concat(),
                        after: m.after,
                        after_patterned: m.after_patterned,
                        moved_start: None,
                        moved_end: None,
                    });
                }
                // Empty: no stack push, no subtree_end UPDATE needed
                // (placeholder already equals doc_order).
            }

            Event::Text(ref t) => {
                let decoded = t.decode().map_err(|err| {
                    IrError::Tei(crate::core::TeiParseError::XmlParse {
                        position: doc_order as usize,
                        message: err.to_string(),
                    })
                })?;
                // Character data outside the root element is not content.
                if let Some(frame) = stack.last_mut() {
                    frame.text.push_str(&decoded);
                }
            }

            // A character reference or one of XML's five predefined
            // entities, in text: its character joins the text around it.
            Event::GeneralRef(ref r) => {
                let parse_error = |message: String| {
                    IrError::Tei(crate::core::TeiParseError::XmlParse { position: doc_order as usize, message })
                };
                let resolved = match r.resolve_char_ref().map_err(|err| parse_error(err.to_string()))? {
                    Some(ch) => ch.to_string(),
                    None => {
                        let name = r.decode().map_err(|err| parse_error(err.to_string()))?;
                        quick_xml::escape::resolve_predefined_entity(&name)
                            .ok_or_else(|| parse_error(format!("unrecognized entity `{name}`")))?
                            .to_string()
                    }
                };
                if let Some(frame) = stack.last_mut() {
                    frame.text.push_str(&resolved);
                }
            }

            Event::CData(ref t) => {
                let decoded = std::str::from_utf8(t.as_ref()).map_err(|err| {
                    IrError::Tei(crate::core::TeiParseError::XmlParse {
                        position: doc_order as usize,
                        message: format!("non-UTF8 cdata: {err}"),
                    })
                })?;
                if let Some(frame) = stack.last_mut() {
                    frame.text.push_str(decoded);
                }
            }

            Event::End(_) => {
                // Pop one frame; UPDATE its subtree_end to the current
                // doc_order counter. No new node has been inserted since
                // its last descendant, so doc_order points at that
                // descendant (or at the element itself for an empty
                // <foo></foo> pair).
                let mut frame = stack
                    .pop()
                    .ok_or_else(|| IrError::Invariant("load stack underflow on End event"))?;
                frame.note_start_edge();
                // An element holding whitespace only has one edge space:
                // its start edge takes it.
                let whitespace_only = frame.child_ordinal == 0 && frame.text.chars().all(is_xml_whitespace);
                let end_edge_ws = !frame.preserve
                    && !whitespace_only
                    && (frame.text.ends_with(is_xml_whitespace) || (frame.text.is_empty() && frame.gap_has_ws));
                flush_text(&mut frame, true, &mut insert_text, sf_id, &mut doc_order, &mut stats)?;

                // A space before an end tag is the element's edge: TEI's
                // model deletes it, a preserve scope keeps it.
                let trailing = if frame.preserve && frame.gap_has_ws {
                    Gap::Space
                } else {
                    Gap::None
                };
                close_element.execute(params![doc_order, trailing.as_i64(), frame.node_id])?;

                let own = frame.own_text.take();
                if let (Some(m), Some(parent_id)) = (frame.matches.take(), frame.parent_id) {
                    let own_text = own.as_deref().unwrap_or("").trim_matches(' ');
                    marked.push(Marked {
                        parent_id,
                        ordinal: frame.ordinal,
                        before: [m.before, overrides.decided(&m.before_patterned, own_text)].concat(),
                        after: m.after,
                        after_patterned: m.after_patterned,
                        moved_start: m.move_edges_out.filter(|_| frame.start_edge_ws),
                        moved_end: m.move_edges_out.filter(|_| end_edge_ws),
                    });
                }
                if let (Some(own), Some(parent_own)) = (own, stack.last_mut().and_then(|f| f.own_text.as_mut())) {
                    parent_own.push_str(&own);
                }
            }

            Event::Eof => break,

            // Skip silently: comments / PIs / decl / doctype are not
            // preserved. Other quick-xml variants
            // (e.g. GeneralRef) are matched by earlier arms above; the
            // compiler now considers this list exhaustive.
            Event::Comment(_) | Event::PI(_) | Event::Decl(_) | Event::DocType(_) => {}
        }

        buf.clear();
    }

    if !stack.is_empty() {
        return Err(IrError::Invariant("load finished with non-empty element stack"));
    }

    // --- 3. Drop prepared statements before the prefix-defs flush ------
    // Required so the borrow on `conn` is released and we can prepare a
    // fresh statement for the prefix-defs insert.
    drop(insert_element);
    drop(insert_text);
    drop(insert_attribute);
    drop(insert_pending_pointer);
    drop(close_element);

    spacing::apply(conn, &overrides, marked)?;

    // --- 3a. Report durable ids this reload dropped -------------------
    // Lost only, never added: on a first load every id is new, which on
    // a real corpus would be millions of lines. A loss means a URL that
    // used to resolve no longer does — warn and proceed, never block.
    if !ids_before.is_empty() {
        let mut lost: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT durable_id FROM nodes                  WHERE source_file_id = ?1 AND durable_id IS NOT NULL",
            )?;
            let now: std::collections::HashSet<String> = stmt
                .query_map(params![sf_id], |r| r.get::<_, String>(0))?
                .collect::<Result<_, _>>()?;
            ids_before.difference(&now).cloned().collect()
        };
        if !lost.is_empty() {
            lost.sort_unstable();
            const MAX_LOGGED: usize = 20;
            for id in lost.iter().take(MAX_LOGGED) {
                tracing::warn!("durable id '{}' no longer resolves in source_file_id {}", id, sf_id);
            }
            if lost.len() > MAX_LOGGED {
                tracing::warn!(
                    "… and {} further durable ids no longer resolve in source_file_id {}",
                    lost.len() - MAX_LOGGED,
                    sf_id
                );
            }
        }
        stats.durable_ids_lost = lost.len() as u64;
    }

    // --- 4. Flush prefix_defs ------------------------------------------
    if !prefix_collector.is_empty() {
        let mut insert_prefix = conn.prepare_cached(
            "INSERT INTO prefix_defs(source_file_id, ident, match_pattern, replacement_pattern) \
             VALUES(?1, ?2, ?3, ?4)",
        )?;
        for row in prefix_collector.rows() {
            insert_prefix.execute(params![sf_id, row.ident, row.match_pattern, row.replacement_pattern,])?;
            stats.prefix_defs += 1;
        }
    }

    // --- 5. Stamp source_files row -------------------------------------
    let hash = {
        let mut h = Sha256::new();
        h.update(xml.as_bytes());
        format!("{:x}", h.finalize())
    };
    conn.execute(
        "UPDATE source_files \
         SET content_hash = ?1, \
             loaded_at = strftime('%Y-%m-%dT%H:%M:%fZ','now'), \
             whitespace_config_json = ?2 \
         WHERE id = ?3",
        params![hash, serde_json::to_string(whitespace_config)?, sf_id],
    )?;

    // --- 6. Bind the loaded image maps' images to this file ------------
    super::image_resolve::resolve_file(conn, sf, &images_before)?;

    Ok(stats)
}

/// Store `frame`'s gathered character data as a text node, with each run of
/// XML whitespace reduced to one space. A run directly after the start tag
/// loses its leading space, and one directly before the end tag (`at_end`)
/// its trailing space: TEI's model deletes spaces at an element's edges.
/// Text in element-only content keeps no space at either end. A preserve
/// scope keeps both, and still reduces each run to one space. A run of
/// whitespace only stores nothing and marks the gap between the two tags
/// around it.
fn flush_text(
    frame: &mut StackFrame,
    at_end: bool,
    insert_text: &mut rusqlite::CachedStatement<'_>,
    sf_id: i64,
    doc_order: &mut i64,
    stats: &mut LoadStats,
) -> Result<(), IrError> {
    let raw = std::mem::take(&mut frame.text);
    if raw.is_empty() {
        return Ok(());
    }
    if raw.chars().all(is_xml_whitespace) {
        frame.gap_has_ws = true;
        return Ok(());
    }
    let collapsed = collapse_whitespace(&raw);
    let mut text = collapsed.as_str();
    if !frame.preserve && (frame.child_ordinal == 0 || frame.element_only) {
        text = text.trim_start_matches(' ');
    }
    if !frame.preserve && (at_end || frame.element_only) {
        text = text.trim_end_matches(' ');
    }
    if let Some(own) = frame.own_text.as_mut() {
        own.push_str(text);
    }
    let ws_before = frame.next_gap();
    *doc_order += 1;
    let ordinal = frame.child_ordinal;
    frame.child_ordinal += 1;
    insert_text.execute(params![
        sf_id,
        frame.node_id,
        ordinal,
        *doc_order,
        *doc_order, // subtree_end == doc_order for text
        text,
        frame.depth + 1,
        ws_before.as_i64(),
    ])?;
    stats.text_nodes += 1;
    Ok(())
}

/// The writes of this module over [`IrDb`].
pub trait IrDbLoad {
    /// Load an XML source file into the IR under one SQLite transaction.
    ///
    /// **Reload semantics.** Individual rows are never edited. A
    /// reload of `sf` first deletes every dependent row
    /// (`ref_edges`, `pending_pointers`, `prefix_defs`, `attributes`,
    /// `nodes`) for that `source_file_id`, then bulk-inserts fresh
    /// rows. The `source_files` row itself is preserved (its
    /// `content_hash` and `loaded_at` are updated).
    fn load_source_file(
        &mut self,
        sf: SourceFileId,
        xml: &str,
        conflict_map: &ConflictMap,
    ) -> Result<LoadStats, IrError>;
}

impl IrDbLoad for IrDb {
    /// Load an XML source file into the IR under one SQLite transaction.
    ///
    /// **Reload semantics.** Individual rows are never edited. A
    /// reload of `sf` first deletes every dependent row
    /// (`ref_edges`, `pending_pointers`, `prefix_defs`, `attributes`,
    /// `nodes`) for that `source_file_id`, then bulk-inserts fresh
    /// rows. The `source_files` row itself is preserved (its
    /// `content_hash` and `loaded_at` are updated).
    fn load_source_file(
        &mut self,
        sf: SourceFileId,
        xml: &str,
        conflict_map: &ConflictMap,
    ) -> Result<LoadStats, IrError> {
        // Read the whitespace configuration once at the start of the
        // transaction so the entire load sees a single value.
        let pointer_config = self.get_pointer_config()?;
        let whitespace_config = self.get_whitespace_config()?;
        let conn = self.conn_mut();
        let tx = conn.transaction()?;
        let stats = load_in_conn(&tx, sf, xml, &pointer_config, &whitespace_config, conflict_map)?;
        tx.commit()?;
        Ok(stats)
    }
}

/// One frame on the element stack.
struct StackFrame {
    /// `nodes.id` of this element row (returned from `last_insert_rowid`
    /// after the Start insert).
    node_id: i64,
    /// Number of children inserted under this element so far. Used to
    /// compute `ordinal` for the next child (text or element).
    child_ordinal: i64,
    /// Element-nesting depth of this frame's element row. Stored on
    /// `nodes.depth` directly so render-time queries do not have to
    /// walk `parent_id`. Children get `depth = parent.depth + 1`.
    depth: u32,
    /// Lowercased local name of this element. Used to build the
    /// `ElementContext.ancestor_names` slice passed to source-model
    /// extractors on descendant elements.
    element_name: String,
    /// Whether this element's content model is element-only
    /// ([`super::content_model`]); text is then no part of its content.
    element_only: bool,
    /// Character data (text and CDATA) since the last child or the start
    /// tag, gathered until the next tag so that comments and entity
    /// references do not split a run.
    text: String,
    /// Whether the source has whitespace in the gap after the last child.
    gap_has_ws: bool,
    /// Whether this element is in an `xml:space="preserve"` scope that load
    /// honours: every gap holding whitespace keeps one space, edges
    /// included.
    preserve: bool,
    /// The element's parent row and its position there (`None` for the
    /// root).
    parent_id: Option<i64>,
    ordinal: i64,
    /// The spacing overrides that apply to this element.
    matches: Option<Matches>,
    /// The element's text, gathered for an override pattern (and for any
    /// ancestor gathering its own).
    own_text: Option<String>,
    /// Whether load deleted whitespace at this element's start edge.
    start_edge_ws: bool,
}

impl StackFrame {
    /// Note whitespace at the start edge, before the first child is
    /// stored: the gathered text holds the source's leading whitespace.
    fn note_start_edge(&mut self) {
        if self.child_ordinal == 0 && !self.preserve && self.text.starts_with(is_xml_whitespace) {
            self.start_edge_ws = true;
        }
    }

    /// Decide the gap before this element's next child (TEI P5
    /// §1.3.1.1.6): nothing at the start edge, a boundary between children
    /// of element-only content, and in mixed content a space where the
    /// source has whitespace between two tags. Whitespace next to text is
    /// in the text itself, so a gap with text on either side holds none.
    /// In a preserve scope a gap holding whitespace is always a space.
    /// A spacing override decides its gaps afterwards ([`spacing::apply`]).
    /// These gaps are the boundary commitment "Whitespace follows TEI"
    /// (`areas/access/datei/CONTEXT.md`), pinned by the store-build test
    /// `whitespace_follows_tei`.
    fn next_gap(&mut self) -> Gap {
        let has_ws = std::mem::take(&mut self.gap_has_ws);
        if self.preserve && has_ws {
            Gap::Space
        } else if self.child_ordinal == 0 {
            Gap::None
        } else if self.element_only {
            Gap::Boundary
        } else if has_ws {
            Gap::Space
        } else {
            Gap::None
        }
    }
}

/// The XML whitespace characters. Other Unicode spaces (a no-break space)
/// are content.
fn is_xml_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// `text` with each run of XML whitespace reduced to one space.
fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_ws = false;
    for c in text.chars() {
        if is_xml_whitespace(c) {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out
}
