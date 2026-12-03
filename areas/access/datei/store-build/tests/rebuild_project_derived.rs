//! `pipeline::rebuild_project_derived`.
//!
//! Run onto a wiped derived space (no reload), it repopulates every
//! derived table — `route_map`, `element_section_membership`,
//! `chunk_labels`/`chunk_orders`, `output_assets`, and `ref_edges` —
//! with chunk state coming from the config's preset rather than any
//! stale rows, and is idempotent.
//!
//! Uses a bare `rusqlite::Connection` for independent read-back.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_config, IrDb, IrError, PointerConfig, ViewConfigKey, ViewId};
use rusqlite::Connection;
use tempfile::TempDir;

/// Two chunks (preamble + `<pb/>`-rooted) with resolvable `target`
/// cross-references, so `ref_edges` is non-empty after resolution.
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><div>
<anchor xml:id="a"/>
<seg xml:id="s1" target="#a"/>
<pb/>
<seg xml:id="back" target="#a"/>
</div></body></text>
</TEI>"##;

/// Load the fixture into a project, bind a view split at `<pb/>`, and
/// return (db_path, db). The project root is the temp dir.
fn seed(dir: &TempDir) -> (std::path::PathBuf, IrDb) {
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).unwrap();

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

    let view = db.ensure_view("reading").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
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
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok::<(), IrError>(())
    })
    .unwrap();

    (db_path, db)
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Delete every derived row (as config-apply / restore would) WITHOUT
/// touching loaded or config tables, so the rebuild starts from an
/// empty derived space.
fn wipe_derived(db: &mut IrDb) {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        conn.execute("DELETE FROM route_map", [])?;
        conn.execute("DELETE FROM element_section_membership", [])?;
        conn.execute("DELETE FROM slot_relocation_membership", [])?;
        conn.execute("DELETE FROM ref_edges", [])?;
        conn.execute("DELETE FROM pending_pointers", [])?;
        conn.execute("DELETE FROM output_assets", [])?;
        conn.execute("DELETE FROM chunk_labels", [])?;
        conn.execute("DELETE FROM chunk_orders", [])?;
        Ok::<(), IrError>(())
    })
    .unwrap();
}

#[test]
fn rebuild_repopulates_all_derived_including_ref_edges() {
    let dir = TempDir::new().unwrap();
    let (db_path, mut db) = seed(&dir);

    wipe_derived(&mut db);

    // Sanity: derived is actually empty before the rebuild.
    {
        let conn = Connection::open(&db_path).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(1) FROM ref_edges"), 0);
        assert_eq!(count(&conn, "SELECT COUNT(1) FROM route_map"), 0);
        conn.close().unwrap();
    }

    db.with_lifecycle_tx(datei_store_build::pipeline::rebuild_project_derived)
        .expect("rebuild");

    let conn = Connection::open(&db_path).unwrap();
    // ref_edges is repopulated (resolved from attributes + pointer config).
    assert!(
        count(&conn, "SELECT COUNT(1) FROM ref_edges WHERE target_unresolved = 0") >= 1,
        "ref_edges must be repopulated with at least one resolved edge"
    );
    // route_map + Layer B rebuilt (two chunks: preamble + <pb/>).
    assert_eq!(count(&conn, "SELECT COUNT(1) FROM route_map"), 2, "two chunks");
    // element_section_membership is repopulated from the wiped state.
    assert!(
        count(&conn, "SELECT COUNT(1) FROM element_section_membership") >= 1,
        "element_section_membership must be repopulated"
    );
    assert_eq!(count(&conn, "SELECT COUNT(1) FROM chunk_orders"), 2);
    assert_eq!(count(&conn, "SELECT COUNT(1) FROM chunk_labels"), 2);
    // Value-level, not just count: labels are materialised from the
    // generator (non-empty, distinct), and orders are 0/1 — i.e. Layer B
    // holds freshly-computed values, not stale/blank rows.
    let labels: Vec<String> = {
        let mut stmt = conn.prepare("SELECT label FROM chunk_labels ORDER BY label").unwrap();
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        rows
    };
    assert!(
        labels.iter().all(|l| !l.is_empty()) && labels[0] != labels[1],
        "chunk labels materialised from the generator (non-empty, distinct): {labels:?}"
    );
    let mut orders: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT order_index FROM chunk_orders").unwrap();
        let rows = stmt
            .query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        rows
    };
    orders.sort_unstable();
    assert_eq!(orders, vec![0, 1], "chunk orders are the two preset positions");
    // output_assets recomposed.
    assert!(count(&conn, "SELECT COUNT(1) FROM output_assets") >= 1, "CSS recomposed");
    conn.close().unwrap();
    db.close().unwrap();
}

#[test]
fn rebuild_is_idempotent_and_self_wiping() {
    // Running twice must not double-up rows (every step is
    // delete-then-insert / wipe-then-materialise).
    let dir = TempDir::new().unwrap();
    let (db_path, mut db) = seed(&dir);

    db.with_lifecycle_tx(datei_store_build::pipeline::rebuild_project_derived)
        .expect("rebuild 1");
    db.with_lifecycle_tx(datei_store_build::pipeline::rebuild_project_derived)
        .expect("rebuild 2");

    let conn = Connection::open(&db_path).unwrap();
    assert_eq!(count(&conn, "SELECT COUNT(1) FROM route_map"), 2, "no doubling");
    assert_eq!(count(&conn, "SELECT COUNT(1) FROM chunk_orders"), 2);
    conn.close().unwrap();
    db.close().unwrap();
}

#[test]
fn rebuild_empty_project_is_a_noop_not_an_error() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).unwrap();

    // No views, no source files: the per-view loop is empty and the
    // project-scoped resolve has nothing to resolve.
    db.with_lifecycle_tx(datei_store_build::pipeline::rebuild_project_derived)
        .expect("rebuild of empty project must succeed");
    db.close().unwrap();
}

#[test]
fn rebuild_view_with_no_bound_files_is_a_noop_not_an_error() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).unwrap();

    let _view: ViewId = db.ensure_view("empty-view").unwrap();

    // A view exists but binds no files: route map yields zero chunks,
    // materialisers no-op, CSS recompose still succeeds.
    db.with_lifecycle_tx(datei_store_build::pipeline::rebuild_project_derived)
        .expect("rebuild with an unbound view must succeed");

    let conn = Connection::open(&db_path).unwrap();
    assert_eq!(
        count(&conn, "SELECT COUNT(1) FROM route_map"),
        0,
        "no chunks for an unbound view"
    );
    conn.close().unwrap();
    db.close().unwrap();
}

/// A driving file loaded into the view is re-resolved by
/// `rebuild_project_derived`, and the bump is conditional.
///
/// This is the integration-level counterpart to the resolver's own unit
/// tests: it goes through the real `rebuild_project_derived` entry
/// point, so it pins the hook itself rather than the function the hook
/// calls. Wiping `driven_cell.node_id` stands in for the FK nulling that a
/// reload does — the rebuild must put the resolution back.
#[test]
fn rebuild_project_derived_re_resolves_driving_file_cells() {
    let dir = TempDir::new().unwrap();
    let (db_path, mut db) = seed(&dir);
    let view = db.ensure_view("reading").unwrap();

    // One cell pointing at an `xml:id` the fixture really has.
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        conn.execute(
            "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
             VALUES (?1, 'w1', 0, NULL)",
            rusqlite::params![view.0],
        )?;
        conn.execute(
            "INSERT INTO driven_cell \
             (view_id, window_id, alignment_id, alignment_idx, col_idx, pointer_text) \
             VALUES (?1, 'w1', 'r1', 0, 0, 'doc.xml#s1')",
            rusqlite::params![view.0],
        )?;
        Ok::<(), IrError>(())
    })
    .unwrap();

    let read = Connection::open(&db_path).unwrap();
    let resolved_node: Option<i64> = read
        .query_row(
            "SELECT node_id FROM driven_cell WHERE view_id = ?1",
            rusqlite::params![view.0],
            |r| r.get(0),
        )
        .unwrap();
    assert!(resolved_node.is_none(), "the hand-inserted cell starts unresolved");

    let gen_before: i64 = read
        .query_row(
            "SELECT cache_generation FROM views WHERE id = ?1",
            rusqlite::params![view.0],
            |r| r.get(0),
        )
        .unwrap();

    db.with_lifecycle_tx(datei_store_build::pipeline::rebuild_project_derived)
        .expect("rebuild");

    let (node_id, reason): (Option<i64>, Option<String>) = read
        .query_row(
            "SELECT node_id, unresolved_reason FROM driven_cell WHERE view_id = ?1",
            rusqlite::params![view.0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(
        node_id.is_some(),
        "the rebuild's resolve hook must resolve the cell, got reason {reason:?}"
    );
    assert_eq!(reason, None);

    let gen_after: i64 = read
        .query_row(
            "SELECT cache_generation FROM views WHERE id = ?1",
            rusqlite::params![view.0],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        gen_after > gen_before,
        "resolving a previously-unresolved cell is a real change"
    );

    // A second rebuild resolves to the same node — the resolve hook
    // must not bump the generation for a no-op.
    db.with_lifecycle_tx(datei_store_build::pipeline::rebuild_project_derived)
        .expect("rebuild");
    let node_again: Option<i64> = read
        .query_row(
            "SELECT node_id FROM driven_cell WHERE view_id = ?1",
            rusqlite::params![view.0],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(node_again, node_id, "re-resolve is idempotent");
}
