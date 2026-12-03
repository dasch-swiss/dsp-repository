//! `_in_conn` helpers for the route layer must work under an outer
//! transaction without opening their own.
//!
//! The lifecycle hooks (view-create, etc.) run inside a `LifecycleTx`'s
//! `BEGIN IMMEDIATE`. Calling `rebuild_route_map_in_conn` from inside
//! such a transaction must:
//!   1. not attempt to open an inner transaction (SQLite would fail),
//!   2. produce the same on-disk state as the wrapped `IrDb` methods after the outer tx commits.
//!
//! This test wires up the in-conn path explicitly to guard the
//! "no inner transaction" contract.
//!
//! Uses raw `rusqlite::Connection::open` to obtain a `Connection` that
//! supports `.transaction()`.

use datei_store_build::ir::route::rebuild_route_map_in_conn;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::NamedTempFile;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p>one</p>
<pb n="1"/>
<p>two</p>
</body></text>
</TEI>"##;

#[test]
fn in_conn_helpers_under_outer_transaction_land_after_commit() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();

    // Bootstrap: load one source file via the wrapped API so the
    // `nodes` table has rows. Routing reads from `nodes`. Also bind
    // the source file to the view so `view_files` has the route
    // builder's input.
    let mut db = IrDb::open(&path).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    drop(db);

    // Open a raw connection and exercise the in-conn helper under an
    // outer transaction. The wrapped `rebuild_route_map` would fail
    // here because it opens its own transaction; the `_in_conn`
    // variant must not.
    {
        let mut conn = Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        // Rebuild the route map under the outer tx.
        rebuild_route_map_in_conn(&tx, view).unwrap();
        tx.commit().unwrap();
    }

    // After commit the rows must be visible to a fresh reader.
    let db = IrDb::open(&path).unwrap();
    let chunks = db.list_route_map(view).unwrap();
    assert_eq!(chunks.len(), 1, "PerFile against a single source file yields one chunk");
}
