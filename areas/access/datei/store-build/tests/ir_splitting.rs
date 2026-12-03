//! Splitting via `route_map` rebuild.
//!
//! Per-file vs per-element-milestone vs per-element-structural split
//! rules produce the correct number of `(root_node_id, doc_order_end)`
//! chunks. This file only covers row counts and chunk shape.
//!
//! Fixture: an inline TEI document with five `<pb/>` boundaries inside
//! `<body>`, plus several `<div>` elements at depths 2 and 3, so we can
//! exercise all three split rules against the same document.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`.

use std::path::PathBuf;

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig, SourceFileId, ViewId};
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn set_per_element_milestone(db: &mut IrDb, view: ViewId, sf: SourceFileId, element_name: &str) {
    let name = element_name.to_string();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(tx, view, &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf }, &name)?;
        Ok(())
    })
    .unwrap();
}

fn set_per_element_structural(db: &mut IrDb, view: ViewId, sf: SourceFileId, path: &[&str]) {
    let segs: Vec<datei_store_build::config::SplitSegment> = path
        .iter()
        .map(|n| datei_store_build::config::SplitSegment { name: n.to_string(), attributes: Vec::new() })
        .collect();
    let path_json = serde_json::to_string(&segs).unwrap();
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
            &ViewConfigKey::SplitConfigSplitPath { source_file_id: sf },
            &path_json,
        )?;
        Ok(())
    })
    .unwrap();
}

/// Give content before the first boundary element its own chunk instead
/// of merging it into the first chunk (the merge is the default). Used
/// by tests whose fixtures carry pre-boundary content and want the
/// leading matter isolated so the boundary-rooted chunks line up 1:1
/// with the matched elements after chunk 0.
fn set_preamble_as_separate_chunk(db: &mut IrDb, view: ViewId) {
    db.with_lifecycle_tx(|tx| {
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok(())
    })
    .unwrap();
}

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<p>preamble paragraph before any pb</p>
<pb n="1"/>
<div type="chapter">
<head>Chapter 1</head>
<p>page one</p>
</div>
<pb n="2"/>
<div type="chapter">
<head>Chapter 2</head>
<p>page two</p>
<div type="section">
<head>2.1</head>
<p>nested</p>
</div>
</div>
<pb n="3"/>
<p>standalone</p>
<pb n="4"/>
<div type="chapter">
<head>Chapter 3</head>
<p>page four</p>
</div>
<pb n="5"/>
<p>tail after final pb</p>
</body>
</text>
</TEI>"##;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

#[test]
fn per_file_produces_one_chunk_spanning_the_whole_file() {
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();

    db.rebuild_route_map(view).unwrap();

    let chunks = db.list_route_map(view).unwrap();
    assert_eq!(chunks.len(), 1, "PerFile = 1 chunk per source file");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    // Chunk root is the file's TEI root (lowest doc_order, parent_id NULL).
    let (root_id, root_subtree_end): (i64, i64) = conn
        .query_row(
            "SELECT id, subtree_end FROM nodes \
             WHERE source_file_id = ?1 AND parent_id IS NULL AND kind='element'",
            [sf.0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(chunks[0].root_node_id.0, root_id);
    assert_eq!(chunks[0].doc_order_end, root_subtree_end);
}

#[test]
fn per_element_milestone_pb_produces_six_chunks() {
    // 5 `<pb/>` boundaries → preamble + 4 middle + final = 6 chunks.
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    set_per_element_milestone(&mut db, view, sf, "pb");
    // Keep the pre-pb content as its own chunk so the shape is a
    // separate preamble plus one chunk per pb cut.
    set_preamble_as_separate_chunk(&mut db, view);

    db.rebuild_route_map(view).unwrap();
    let chunks = db.list_route_map(view).unwrap();
    assert_eq!(chunks.len(), 6, "5 milestones → 1 preamble + 5 cuts = 6");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // Fetch the 5 pb milestones in document order.
    let pbs: Vec<(i64, i64)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, doc_order FROM nodes \
                 WHERE source_file_id = ?1 AND element_name = 'pb' \
                 ORDER BY doc_order",
            )
            .unwrap();
        stmt.query_map([sf.0], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(pbs.len(), 5);

    let (root_id, root_subtree_end): (i64, i64) = conn
        .query_row(
            "SELECT id, subtree_end FROM nodes \
             WHERE source_file_id = ?1 AND parent_id IS NULL AND kind='element'",
            [sf.0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();

    // Chunk 0 (preamble): root → first pb's doc_order - 1.
    assert_eq!(chunks[0].root_node_id.0, root_id);
    assert_eq!(chunks[0].doc_order_end, pbs[0].1 - 1);

    // Chunks 1..=4: pb_i → pb_{i+1}.doc_order - 1.
    for i in 0..4 {
        assert_eq!(chunks[i + 1].root_node_id.0, pbs[i].0);
        assert_eq!(chunks[i + 1].doc_order_end, pbs[i + 1].1 - 1);
    }
    // Chunk 5 (final): last pb → root's subtree_end.
    assert_eq!(chunks[5].root_node_id.0, pbs[4].0);
    assert_eq!(chunks[5].doc_order_end, root_subtree_end);
}

#[test]
fn per_element_milestone_with_no_matches_yields_one_full_file_chunk() {
    // No `<lb/>` in the fixture → one chunk equal to the file root's full
    // range, identical to PerFile.
    let (_tmp, _path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    set_per_element_milestone(&mut db, view, sf, "lb");

    db.rebuild_route_map(view).unwrap();
    let chunks = db.list_route_map(view).unwrap();
    assert_eq!(chunks.len(), 1, "no milestones → single full-file chunk");
}

#[test]
fn per_element_structural_div_depth_2_matches_chapter_divs() {
    // `<div type="chapter">` lives 3 element ancestors below the file
    // root (TEI > text > body > div). The nested `<div type="section">`
    // sits at depth 4 and must NOT be a boundary for depth=3.
    //
    // The structural split tiles the file at those div boundaries the
    // same way milestones do. With the pre-div preamble kept as its own
    // chunk, chunk 0 is the file-root preamble and chunks 1..=3 are
    // rooted at the three chapter divs.
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    set_per_element_structural(&mut db, view, sf, &["text", "body", "div"]);
    set_preamble_as_separate_chunk(&mut db, view);

    db.rebuild_route_map(view).unwrap();
    let chunks = db.list_route_map(view).unwrap();
    // Preamble chunk + three chapter-div boundaries.
    assert_eq!(chunks.len(), 4, "preamble + 3 div@depth=3 chunks");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    // Chunk 0 is the preamble, rooted at the file's TEI root.
    let (chunk0_name, chunk0_parent): (String, Option<i64>) = conn
        .query_row(
            "SELECT element_name, parent_id FROM nodes WHERE id = ?1",
            [chunks[0].root_node_id.0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(chunk0_name, "TEI");
    assert!(chunk0_parent.is_none(), "preamble chunk root is the file root");

    // Chunks 1..=3 are rooted at chapter divs whose parent is `<body>`.
    for c in &chunks[1..] {
        let (en, parent): (String, Option<i64>) = conn
            .query_row(
                "SELECT element_name, parent_id FROM nodes WHERE id = ?1",
                [c.root_node_id.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(en, "div");
        // Parent must be `<body>`.
        let parent_id = parent.expect("chapter div has parent");
        let parent_name: String = conn
            .query_row("SELECT element_name FROM nodes WHERE id = ?1", [parent_id], |r| r.get(0))
            .unwrap();
        assert_eq!(parent_name, "body");
    }
}

#[test]
fn per_element_structural_div_depth_4_matches_only_section() {
    // The nested `<div type="section">` is the only div at depth 4
    // (TEI > text > body > div@chapter > div@section). It is the single
    // boundary, so with the pre-boundary content kept as its own chunk
    // the file tiles into two chunks: the preamble (file root) and the
    // section-rooted chunk that runs to the file end.
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    set_per_element_structural(&mut db, view, sf, &["text", "body", "div", "div"]);
    set_preamble_as_separate_chunk(&mut db, view);

    db.rebuild_route_map(view).unwrap();
    let chunks = db.list_route_map(view).unwrap();
    assert_eq!(chunks.len(), 2, "preamble + the single section-div chunk");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    // The second chunk is rooted at the lone section div.
    let typ: Option<String> = conn
        .query_row(
            "SELECT a.value FROM attributes a \
             WHERE a.node_id = ?1 AND a.name = 'type'",
            [chunks[1].root_node_id.0],
            |r| r.get(0),
        )
        .ok();
    assert_eq!(typ.as_deref(), Some("section"));
}

// ---------------------------------------------------------------------
// Step 13.2 — per-file override resolution at the splitting layer
// ---------------------------------------------------------------------

#[test]
fn per_file_override_shadows_view_level_granularity() {
    // Contract: `compute_chunks` resolves the effective split rule via
    // `view_config::resolve_granularity`, which lets per-file keys
    // (`split_config.{source_file_id}.{mode,split_element,split_depth}`)
    // shadow the view-level keys field-by-field. Same source file, same
    // TEI input, two configs, two different chunk counts.
    //
    // This is the regression that motivated the previous PR: per-file
    // overrides must actually change the chunk count after a rebuild.
    let (_tmp, _path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V_override").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();

    // Stage 1 — view-level `per_file`, no per-file override.
    // (Don't write GranularityMode at all: the default is `per_file`,
    // and `is_default()` would skip the row anyway.)
    db.rebuild_route_map(view).unwrap();
    let chunks_default = db.list_route_map(view).unwrap();
    assert_eq!(chunks_default.len(), 1, "view-level default = PerFile → 1 chunk");

    // Stage 2 — write a per-file override that promotes this single
    // source file to per_element/pb. The view-level default stays
    // PerFile (untouched); only the override should affect the rebuild.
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
        Ok(())
    })
    .unwrap();
    // Keep the pre-pb content as its own chunk so the count is the
    // preamble plus one chunk per pb cut; the override behaviour under
    // test is independent of this flag.
    set_preamble_as_separate_chunk(&mut db, view);

    db.rebuild_route_map(view).unwrap();
    let chunks_override = db.list_route_map(view).unwrap();
    // The FIXTURE has 5 `<pb/>` boundaries → 1 preamble + 5 cuts = 6 chunks.
    assert_eq!(
        chunks_override.len(),
        6,
        "per-file override per_element/pb → 6 chunks (preamble + 5 pb cuts)"
    );

    // Belt-and-braces: the resolver itself returns the overridden config
    // for this source file, not the view-level default.
    let resolved = db.resolve_granularity(view, sf).unwrap();
    assert_eq!(resolved.mode, datei_store_build::config::GranularityMode::PerElement);
    assert_eq!(resolved.split_element.as_deref(), Some("pb"));

    // Suppress "field never read" if the helper is ever silenced — we
    // pin a known SourceFileId import too, since this test is the only
    // one in the file that names that type at the use-site.
    let _ = SourceFileId(0);
}

// ---------------------------------------------------------------------
// Step 16 — dense-monotonic chunk_idx across multiple source files
// ---------------------------------------------------------------------

#[test]
fn two_source_view_emits_dense_monotonic_chunk_indices() {
    // Pin the invariant promised by `route_map(view_id, chunk_idx)`:
    // `chunk_idx` is dense (0..N-1, no gaps) and monotonically increasing
    // in `view_files.sort_index` order across the view's bound source
    // files. A regression where `compute_chunks` resets `chunk_idx` per
    // source file (a tempting "simplification" now that the schema is
    // keyed by `(view_id, chunk_idx)`) would fail this test loudly.
    //
    // Source A: 3 `<pb/>` boundaries → 4 chunks (per_element/pb).
    // Source B: 1 `<pb/>` boundary    → 2 chunks (per_element/pb).
    // Total chunks for the view: 6. To keep this test aligned with the
    // §Step 16 contract wording (A:3, B:2, total:5) we trim A to two
    // pbs (3 chunks) and B to one pb (2 chunks).
    const SOURCE_A: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p>A preamble</p>
<pb n="a1"/>
<p>A page one</p>
<pb n="a2"/>
<p>A page two</p>
</body></text>
</TEI>"##;
    const SOURCE_B: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p>B preamble</p>
<pb n="b1"/>
<p>B page one</p>
</body></text>
</TEI>"##;

    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();

    let sf_a = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf_a, SOURCE_A, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let sf_b = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("b.xml").unwrap(),
            "b.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf_b, SOURCE_B, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V_multi").unwrap();
    // Bind in deliberate sort_index order: A first, then B.
    db.bind_view_file(view, sf_a, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.bind_view_file(view, sf_b, datei_store_build::ir::view_files::ViewFileKind::Tei, 1)
        .unwrap();
    // Per-file split config applies per (view, source_file); set it for
    // both bound files so the whole view splits at <pb/>.
    set_per_element_milestone(&mut db, view, sf_a, "pb");
    set_per_element_milestone(&mut db, view, sf_b, "pb");
    // Both fixtures carry a preamble; isolate it so each file's chunk
    // count is preamble + pb cuts (A: 3, B: 2), matching the dense
    // 0..=4 index contract asserted below.
    set_preamble_as_separate_chunk(&mut db, view);

    db.rebuild_route_map(view).unwrap();

    // A: 2 pbs → 3 chunks. B: 1 pb → 2 chunks. Total: 5.
    let chunks = db.list_route_map(view).unwrap();
    assert_eq!(chunks.len(), 5, "A(3 chunks) + B(2 chunks) = 5 dense rows in route_map");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // Per-chunk: (view_id, chunk_idx) → nodes.source_file_id partition.
    let rows: Vec<(i64, i64, i64)> = {
        let mut stmt = conn
            .prepare(
                "SELECT rm.chunk_idx, n.source_file_id, n.doc_order \
                 FROM route_map rm \
                 JOIN nodes n ON n.id = rm.root_node_id \
                 WHERE rm.view_id = ?1 \
                 ORDER BY rm.chunk_idx",
            )
            .unwrap();
        stmt.query_map([view.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };

    // chunk_idx values must be dense 0..5.
    let idxs: Vec<i64> = rows.iter().map(|r| r.0).collect();
    assert_eq!(idxs, vec![0, 1, 2, 3, 4], "chunk_idx must be dense and monotonic: got {idxs:?}");

    // chunks 0..=2 belong to source A; chunks 3..=4 belong to source B.
    let a_id = sf_a.0;
    let b_id = sf_b.0;
    for (idx, sfid, _doc) in &rows {
        let expected = if *idx <= 2 { a_id } else { b_id };
        assert_eq!(
            *sfid, expected,
            "chunk {idx}: expected source_file_id={expected}, got {sfid} \
             (A=0..=2, B=3..=4 per sort_index order)"
        );
    }

    // doc_order is monotonically increasing WITHIN each source file
    // (rank-within-source). It is NOT globally monotonic across the two
    // files since each file's nodes have their own doc_order numbering.
    let a_docs: Vec<i64> = rows.iter().filter(|r| r.1 == a_id).map(|r| r.2).collect();
    let b_docs: Vec<i64> = rows.iter().filter(|r| r.1 == b_id).map(|r| r.2).collect();
    assert!(
        a_docs.windows(2).all(|w| w[0] < w[1]),
        "rank-within-A must be monotonic: {a_docs:?}"
    );
    assert!(
        b_docs.windows(2).all(|w| w[0] < w[1]),
        "rank-within-B must be monotonic: {b_docs:?}"
    );
    assert_eq!(a_docs.len(), 3, "3 A-rooted chunks");
    assert_eq!(b_docs.len(), 2, "2 B-rooted chunks");
}
