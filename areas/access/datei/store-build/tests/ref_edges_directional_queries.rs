//! Phase 3 acceptance gate — page-setup slot model
//! (`docs/specs/2026-07-13-page-setup-slot-model-plan.md`).
//!
//! Covers `list_ref_edges_outgoing_from_chunk` and
//! `list_ref_edges_incoming_to_chunk` in `src/ir/query.rs`. Both
//! helpers scope a `ref_edges` lookup to a single chunk via
//! `route_map` and filter to resolved edges only
//! (`target_unresolved = 0`).
//!
//! The fixture is a two-chunk TEI file split at `<pb/>`. Chunk 0
//! (preamble) contains an anchor `#a`, a target-bearing element
//! pointing at `#a`, and one at `#missing`. Chunk 1 (post-pb)
//! contains an anchor `#b` and an element that points BACK to `#a`
//! in chunk 0. This gives us:
//!
//! - chunk 0 outgoing: one resolved edge (target=#a in chunk 0); the `#missing` edge is filtered
//!   out by `target_unresolved=1`.
//! - chunk 0 incoming: one resolved edge (source is in chunk 1, target is #a in chunk 0).
//! - chunk 1 outgoing: one resolved edge (source is #back, target is #a in chunk 0). Same edge as
//!   chunk 0's incoming, viewed from the other side — confirms the two helpers are duals.
//! - chunk 1 incoming: zero resolved edges (nothing points at #b).
//!
//! Also asserts the empty-result / unknown-chunk cases per the
//! plan's Phase 3 acceptance criteria.

use datei_store_build::ir::query::{list_ref_edges_incoming_to_chunk, list_ref_edges_outgoing_from_chunk};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_config, IrDb, IrError, NodeId, PointerConfig, ViewConfigKey, ViewId};
use tempfile::NamedTempFile;

// Two chunks split at <pb/>. Preamble carries the resolvable
// `target="#a"` and the unresolvable `target="#missing"`. Post-pb
// carries `target="#a"` pointing back into the preamble.
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<div>
<anchor xml:id="a"/>
<seg xml:id="s1" target="#a"/>
<seg xml:id="s_missing" target="#missing"/>
<pb/>
<anchor xml:id="b"/>
<seg xml:id="back" target="#a"/>
</div>
</body>
</text>
</TEI>"##;

fn seed() -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();

    // Explicit narrow config — `target` alone is enough for the
    // fixture and keeps the assertions terse. The Phase 2 default
    // (target/ref/from/to) would also work but we spell it out so
    // the test doesn't drift with future default changes.
    db.set_pointer_config(&PointerConfig::PositiveList { attributes: vec!["target".to_string()], elements: None })
        .unwrap();

    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();

    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();

    // Promote to per_element/pb so we get two chunks: preamble
    // (chunk 0) up to and excluding the <pb/>, and the <pb/>-rooted
    // remainder (chunk 1).
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )?;
        // Keep the pre-<pb> content as its own chunk so the fixture
        // yields two chunks for the directional ref-edge queries.
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();

    let chunks = db.list_route_map(view).unwrap();
    assert!(
        chunks.len() >= 2,
        "fixture must produce at least 2 chunks, got {}",
        chunks.len()
    );

    (tmp, db, view)
}

/// Resolve a chunk position to its `root_node_id` — the key the
/// directional queries take. `None` when the position is out of range,
/// which the callers below turn into an id no node can have so the
/// "unknown chunk" cases still exercise the `Ok(None)` branch.
fn chunk_root_at(db: &IrDb, view: ViewId, chunk_idx: usize) -> Option<NodeId> {
    db.list_route_map(view).unwrap().get(chunk_idx).map(|c| c.root_node_id)
}

/// `nodes.id` is a SQLite rowid and therefore always positive, so this
/// stands in for "a chunk root that cannot exist".
const ABSENT_CHUNK_ROOT: NodeId = NodeId(-1);

fn outgoing(db: &mut IrDb, view: ViewId, chunk_idx: usize) -> Vec<(NodeId, NodeId)> {
    let root = chunk_root_at(db, view, chunk_idx).unwrap_or(ABSENT_CHUNK_ROOT);
    let mut out = Vec::new();
    db.with_lifecycle_tx(|tx| {
        out = list_ref_edges_outgoing_from_chunk(tx.conn(), view, root)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    out
}

fn incoming(db: &mut IrDb, view: ViewId, chunk_idx: usize) -> Vec<(NodeId, NodeId)> {
    let root = chunk_root_at(db, view, chunk_idx).unwrap_or(ABSENT_CHUNK_ROOT);
    let mut inc = Vec::new();
    db.with_lifecycle_tx(|tx| {
        inc = list_ref_edges_incoming_to_chunk(tx.conn(), view, root)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    inc
}

/// Look up a node id by `xml:id` — makes the assertions self-
/// documenting instead of raw integers.
fn node_by_xml_id(db: &mut IrDb, xml_id: &str) -> NodeId {
    let mut id = 0_i64;
    db.with_lifecycle_tx(|tx| {
        id = tx
            .conn()
            .query_row("SELECT id FROM nodes WHERE xml_id = ?1", rusqlite::params![xml_id], |r| {
                r.get::<_, i64>(0)
            })?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    NodeId(id)
}

#[test]
fn outgoing_from_chunk_zero_returns_only_resolved_edges() {
    let (_tmp, mut db, view) = seed();
    let s1 = node_by_xml_id(&mut db, "s1");
    let anchor_a = node_by_xml_id(&mut db, "a");

    let out = outgoing(&mut db, view, 0);

    // Exactly one edge: s1 → #a. The s_missing → #missing edge is
    // unresolved (target_unresolved = 1) and must be filtered out.
    assert_eq!(out, vec![(s1, anchor_a)], "chunk 0 outgoing resolved edges");
}

#[test]
fn incoming_to_chunk_zero_returns_all_edges_ending_in_chunk_zero() {
    let (_tmp, mut db, view) = seed();
    let s1 = node_by_xml_id(&mut db, "s1");
    let back = node_by_xml_id(&mut db, "back");
    let anchor_a = node_by_xml_id(&mut db, "a");

    let inc = incoming(&mut db, view, 0);

    // Two edges terminate on #a (which lives in chunk 0):
    //   s1 → #a         (source also in chunk 0 — intra-chunk)
    //   back → #a       (source in chunk 1 — cross-chunk)
    // "Incoming to chunk N" is defined by TARGET position; the
    // source's chunk membership is irrelevant. Both must be
    // returned; the s_missing edge is filtered out by
    // target_unresolved = 1.
    //
    // Ordering: `ORDER BY target_node_id ASC, source_node_id ASC`
    // — both share target #a, so source id ordering (s1 before
    // back, since s1 is loaded first) decides.
    assert_eq!(inc, vec![(s1, anchor_a), (back, anchor_a)], "chunk 0 incoming edges");
}

#[test]
fn outgoing_from_chunk_one_returns_the_backward_edge() {
    let (_tmp, mut db, view) = seed();
    let back = node_by_xml_id(&mut db, "back");
    let anchor_a = node_by_xml_id(&mut db, "a");

    let out = outgoing(&mut db, view, 1);

    // The `back` seg lives in chunk 1; its resolved target is #a
    // (in chunk 0). Same edge as chunk 0 incoming, seen from the
    // source side — the two helpers are duals.
    assert_eq!(out, vec![(back, anchor_a)], "chunk 1 outgoing edges");
}

#[test]
fn incoming_to_chunk_one_is_empty() {
    let (_tmp, mut db, view) = seed();

    // Nothing in the fixture points at any node inside chunk 1.
    let inc = incoming(&mut db, view, 1);
    assert!(inc.is_empty(), "chunk 1 has no incoming resolved edges, got: {inc:?}");
}

#[test]
fn unknown_chunk_returns_empty_vec_not_error() {
    let (_tmp, mut db, view) = seed();

    // chunk index way beyond the last emitted chunk → the helpers
    // treat it as "no matches" rather than an error. Callers rely
    // on this to render an empty slot cell without special-casing.
    let out = outgoing(&mut db, view, 999);
    let inc = incoming(&mut db, view, 999);
    assert!(out.is_empty());
    assert!(inc.is_empty());
}

#[test]
fn unknown_view_returns_empty_vec_not_error() {
    let (_tmp, mut db, _view) = seed();

    // A ViewId that isn't in `route_map` should behave identically
    // to an unknown chunk_idx: empty result, no error.
    let ghost = ViewId(999_999);
    let out = outgoing(&mut db, ghost, 0);
    let inc = incoming(&mut db, ghost, 0);
    assert!(out.is_empty());
    assert!(inc.is_empty());
}
