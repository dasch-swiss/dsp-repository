//! Planner statistics (`PRAGMA optimize`) and the index the chunk path
//! needs in order to benefit from them.
//!
//! `ir::db::optimize` and `idx_nodes_file_root` are correct only
//! together: statistics without that index make the planner treat
//! `parent_id IS NULL` as highly selective and serve
//! `file_root` / `file_root_full` from `idx_nodes_parent_ord`, which
//! holds one row per file and so scans all of them per lookup. These
//! tests pin both halves so the pair cannot drift apart.

use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::NamedTempFile;

/// A raw connection to an already-initialised IR DB. `IrDb::conn` is
/// `pub(crate)`, so integration tests reach SQLite directly — the same
/// boundary `tests/ir_schema_v13.rs` observes.
fn raw(path: &std::path::Path) -> Connection {
    Connection::open(path).expect("open sqlite")
}

const XML: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>T</title></titleStmt></fileDesc></teiHeader>
<text><body><p>one<pb n="1"/>two<pb n="2"/>three</p></body></text>
</TEI>"#;

/// Load several files so the planner has a population to reason about.
fn seed(path: &std::path::Path, files: usize) {
    let mut db = IrDb::open(path).unwrap();
    for i in 0..files {
        let name = format!("doc{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&name).unwrap(),
                &name,
                ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, XML, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
    }
    db.close().unwrap();
}

#[test]
fn schema_carries_the_file_root_index() {
    let tmp = NamedTempFile::new().unwrap();
    IrDb::open(tmp.path()).unwrap().close().unwrap();
    let conn = raw(tmp.path());
    let sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master \
             WHERE type = 'index' AND name = 'idx_nodes_file_root'",
            [],
            |r| r.get(0),
        )
        .expect("idx_nodes_file_root must exist");
    assert!(
        sql.contains("parent_id IS NULL"),
        "idx_nodes_file_root must be PARTIAL on `parent_id IS NULL` — a \
         full index on source_file_id does not make the root row seekable; \
         got: {sql}"
    );
}

#[test]
fn optimize_populates_statistics() {
    let tmp = NamedTempFile::new().unwrap();
    seed(tmp.path(), 8);
    let conn = raw(tmp.path());

    datei_store_build::ir::db::optimize(&conn).unwrap();

    let stat_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM sqlite_stat1", [], |r| r.get(0))
        .expect("sqlite_stat1 must exist after optimize");
    assert!(stat_rows > 0, "optimize must leave planner statistics behind");
}

/// The mask must analyse a corpus that already carries statistics for
/// some indexes. Bare `PRAGMA optimize` re-analyses a table only after
/// its row count changes about tenfold, which an incremental load
/// never does; `optimize` therefore sets `0x10000` to disregard that
/// heuristic. Without it, statistics would silently go stale on every
/// load after a project's first.
#[test]
fn optimize_analyses_regardless_of_row_count_change() {
    let tmp = NamedTempFile::new().unwrap();
    seed(tmp.path(), 8);

    // A connection that has not itself consulted `sqlite_stat1` — the
    // shape `optimize_at` produces, since it opens its own.
    let conn = raw(tmp.path());
    datei_store_build::ir::db::optimize(&conn).unwrap();
    let with_mask: i64 = conn
        .query_row("SELECT COUNT(*) FROM sqlite_stat1", [], |r| r.get(0))
        .expect("sqlite_stat1 must exist after optimize");
    assert!(
        with_mask > 0,
        "optimize must write statistics on a corpus whose row count did \
         not change tenfold; got {with_mask} rows"
    );

    // The bare pragma is what `optimize` must NOT be: on the same
    // corpus it declines to analyse at all.
    let bare = raw(tmp.path());
    bare.execute_batch("DROP TABLE IF EXISTS sqlite_stat1;").unwrap();
    bare.execute_batch("PRAGMA optimize;").unwrap();
    let without_mask: i64 = bare
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'sqlite_stat1'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        without_mask, 0,
        "bare PRAGMA optimize is expected to skip analysis here — if this \
         fails the mask in ir::db::optimize may no longer be needed"
    );
}

#[test]
fn file_root_lookup_stays_keyed_on_source_file_even_with_statistics() {
    let tmp = NamedTempFile::new().unwrap();
    seed(tmp.path(), 12);
    let conn = raw(tmp.path());
    datei_store_build::ir::db::optimize(&conn).unwrap();

    // The `file_root` / `file_root_full` shape from `ir::route`.
    let plan: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "EXPLAIN QUERY PLAN \
                 SELECT id, doc_order, subtree_end FROM nodes \
                  WHERE source_file_id = 1 AND parent_id IS NULL \
                    AND kind = 'element' LIMIT 1",
            )
            .unwrap();
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        rows
    };
    let plan = plan.join(" | ");

    assert!(
        !plan.contains("idx_nodes_parent_ord"),
        "with statistics present the per-file root lookup must NOT fall \
         back to idx_nodes_parent_ord — that walks every file's root row \
         per lookup. Plan was: {plan}"
    );
    assert!(
        plan.contains("idx_nodes_file_root"),
        "the per-file root lookup must be served by idx_nodes_file_root; \
         plan was: {plan}"
    );
}
