//! `reindex_to_schema` — reconcile an existing database's indexes with
//! the current schema.
//!
//! `init_schema` only issues `CREATE … IF NOT EXISTS`, so it can add an
//! index to an older file but never remove one the schema has stopped
//! declaring. These tests pin the reconciliation in both directions.

use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::NamedTempFile;

const XML: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>T</title></titleStmt></fileDesc></teiHeader>
<text><body><p>one<pb n="1"/>two</p></body></text>
</TEI>"#;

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

/// Index names a freshly initialised database carries — SQLite's own
/// reading of `SCHEMA_DDL`, which is what `reindex_to_schema` compares
/// an existing file against.
fn fresh_index_names() -> Vec<String> {
    let tmp = NamedTempFile::new().unwrap();
    IrDb::open(tmp.path()).unwrap().close().unwrap();
    index_names(tmp.path())
}

fn index_names(path: &std::path::Path) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master \
              WHERE type = 'index' AND sql IS NOT NULL ORDER BY name",
        )
        .unwrap();
    stmt.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// An index the schema no longer declares is dropped; every declared
/// index survives.
#[test]
fn drops_an_index_the_schema_no_longer_declares() {
    let tmp = NamedTempFile::new().unwrap();
    seed(tmp.path(), 4);

    // Stand in for an index an older binary left behind.
    {
        let conn = Connection::open(tmp.path()).unwrap();
        conn.execute_batch("CREATE INDEX legacy_nodes_kind ON nodes(kind);").unwrap();
    }
    assert!(index_names(tmp.path()).contains(&"legacy_nodes_kind".to_string()));

    let dropped = datei_store_build::ir::db::reindex_to_schema(tmp.path()).unwrap();

    assert_eq!(
        dropped,
        vec!["legacy_nodes_kind".to_string()],
        "the surplus index and only it must be dropped"
    );
    // Repeatable: a second run finds nothing surplus and changes nothing.
    let again = datei_store_build::ir::db::reindex_to_schema(tmp.path()).unwrap();
    assert!(again.is_empty(), "second run must find nothing; got {again:?}");
    let after = index_names(tmp.path());
    assert!(!after.contains(&"legacy_nodes_kind".to_string()));
    for declared in fresh_index_names() {
        assert!(after.contains(&declared), "{declared} must survive reindexing");
    }
}

/// A file already stamped at the current `SCHEMA_VERSION` that is
/// missing a declared index must get it back. `IrDb::open` alone will
/// not do this — `bootstrap` skips `init_schema` when the version stamp
/// already matches — so reconciliation has to run it itself. Getting
/// this wrong is not merely incomplete: `optimize` runs immediately
/// after, and its statistics mis-plan the per-file root lookup when
/// `idx_nodes_file_root` is absent.
#[test]
fn restores_a_declared_index_missing_from_a_current_database() {
    let tmp = NamedTempFile::new().unwrap();
    seed(tmp.path(), 4);

    // The version stamp already matches, so `open` will short-circuit.
    {
        let conn = Connection::open(tmp.path()).unwrap();
        let stamped: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(
            stamped as u32,
            IrDb::SCHEMA_VERSION,
            "fixture must already be at the current version"
        );
        conn.execute_batch("DROP INDEX idx_nodes_file_root;").unwrap();
    }
    assert!(!index_names(tmp.path()).contains(&"idx_nodes_file_root".to_string()));

    let dropped = datei_store_build::ir::db::reindex_to_schema(tmp.path()).unwrap();

    assert!(dropped.is_empty(), "nothing was surplus; got {dropped:?}");
    assert!(
        index_names(tmp.path()).contains(&"idx_nodes_file_root".to_string()),
        "a declared index missing from a current database must be restored"
    );
}

/// Reindexing must not disturb loaded rows — it only touches indexes,
/// then VACUUMs and re-analyses.
#[test]
fn preserves_loaded_data() {
    let tmp = NamedTempFile::new().unwrap();
    seed(tmp.path(), 5);

    let count = |p: &std::path::Path, sql: &str| -> i64 {
        Connection::open(p).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let nodes = count(tmp.path(), "SELECT COUNT(*) FROM nodes");
    let attrs = count(tmp.path(), "SELECT COUNT(*) FROM attributes");
    let files = count(tmp.path(), "SELECT COUNT(*) FROM source_files");
    assert!(nodes > 0 && files == 5);

    datei_store_build::ir::db::reindex_to_schema(tmp.path()).unwrap();

    assert_eq!(nodes, count(tmp.path(), "SELECT COUNT(*) FROM nodes"));
    assert_eq!(attrs, count(tmp.path(), "SELECT COUNT(*) FROM attributes"));
    assert_eq!(files, count(tmp.path(), "SELECT COUNT(*) FROM source_files"));

    // Statistics are refreshed as part of the operation.
    let stats = count(tmp.path(), "SELECT COUNT(*) FROM sqlite_master WHERE name = 'sqlite_stat1'");
    assert_eq!(stats, 1, "reindexing must leave planner statistics behind");
}
