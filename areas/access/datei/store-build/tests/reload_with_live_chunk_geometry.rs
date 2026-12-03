//! Reloading one file of a configured view succeeds, and drops only
//! that file's chunk geometry.
//!
//! `route_map.root_node_id` references `nodes(id)` with no CASCADE —
//! the one `nodes` reference that does not cascade, so chunk geometry
//! cannot be silently orphaned. That makes a chunk rooted in a file a
//! blocker for replacing that file's nodes, which is exactly what
//! re-uploading a TEI file does (`ReconcileAction::Replace` →
//! `load_in_conn_ex`). The load therefore clears this file's
//! `route_map` rows itself, the way it already clears the file's
//! `attributes`, `ref_edges`, `pending_pointers` and `prefix_defs`.
//!
//! The whole-project reload handler wipes `route_map` wholesale
//! before it starts; this covers the per-file path, which cannot.

use datei_store_build::ir::route::rebuild_route_map_in_conn;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, SourceFileId, ViewId};
use tempfile::TempDir;

/// Two pages, so the file contributes two chunks under a `pb` split.
const A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="1"/><p>a, page one</p><pb n="2"/><p>a, page two</p>
</body></text></TEI>"#;
const B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="1"/><p>b, page one</p><pb n="2"/><p>b, page two</p>
</body></text></TEI>"#;
/// B, corrected — same structure, different prose.
const B_V2: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="1"/><p>b, page one, corrected</p><pb n="2"/><p>b, page two, corrected</p>
</body></text></TEI>"#;

fn split_per_pb(db: &mut IrDb, view: ViewId, sf: SourceFileId) {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};
    db.with_lifecycle_tx(|tx| {
        view_config::set(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set(
            tx,
            view,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )
    })
    .expect("split rule");
}

/// `route_map` rows for a view, grouped by the file their root sits in.
fn chunks_per_file(db: &mut IrDb, view: ViewId) -> Vec<(i64, i64)> {
    db.with_lifecycle_tx(|tx| {
        let mut stmt = tx.conn().prepare(
            "SELECT n.source_file_id, COUNT(*) FROM route_map rm \
             JOIN nodes n ON n.id = rm.root_node_id \
             WHERE rm.view_id = ?1 GROUP BY n.source_file_id \
             ORDER BY n.source_file_id",
        )?;
        let rows = stmt.query_map([view.0], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })
    .expect("chunks per file")
}

#[test]
fn reloading_one_file_of_a_chunked_view_succeeds() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir");
    let path = root.join(".tei-ir.sqlite");

    let mut db = IrDb::open(&path).expect("open");
    let sf_a = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register a");
    let sf_b = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("b.xml").unwrap(),
            "b.xml",
            ViewFileKind::Tei,
        )
        .expect("register b");
    db.load_source_file(sf_a, A, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load a");
    db.load_source_file(sf_b, B, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load b");

    let view = db.ensure_view("reading").expect("view");
    db.bind_view_file(view, sf_a, ViewFileKind::Tei, 0).expect("bind a");
    db.bind_view_file(view, sf_b, ViewFileKind::Tei, 1).expect("bind b");
    split_per_pb(&mut db, view, sf_a);
    split_per_pb(&mut db, view, sf_b);
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    assert_eq!(
        chunks_per_file(&mut db, view),
        vec![(sf_a.0, 2), (sf_b.0, 2)],
        "both files contribute two chunks before the reload"
    );

    // Reload B with live chunk geometry in place — the upload path's
    // replace flow, with nothing cleared beforehand.
    db.load_source_file(sf_b, B_V2, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("reloading one file must not be blocked by its own chunks");

    // Only B's geometry went; A's is untouched, which is what makes this
    // a per-file clear rather than a wipe.
    assert_eq!(
        chunks_per_file(&mut db, view),
        vec![(sf_a.0, 2)],
        "B's chunks are gone with B's nodes; A keeps its own"
    );

    // And the rebuild restores B's, so the view is whole again.
    db.with_lifecycle_tx(|tx| rebuild_route_map_in_conn(tx.conn(), view))
        .expect("rebuild");
    assert_eq!(
        chunks_per_file(&mut db, view),
        vec![(sf_a.0, 2), (sf_b.0, 2)],
        "the rebuild re-derives B's chunks from the new nodes"
    );

    // The corrected prose is what renders now.
    let body: String = db
        .with_lifecycle_tx(|tx| {
            Ok(tx.conn().query_row(
                "SELECT COUNT(*) FROM nodes WHERE source_file_id = ?1 \
                 AND text_value LIKE '%corrected%'",
                [sf_b.0],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .expect("count")
        .to_string();
    assert_ne!(body, "0", "the reloaded text replaced the old");

    db.close().unwrap();
}
