//! Viewer-extraction REQ-3.2 / REQ-3.3 — cross-handle render equivalence.
//!
//! The whole point of the viewer extraction: the configurator (which
//! holds a writable [`IrDb`]) and the read-only `tei-serve` presenter
//! (which holds a [`ReadModel`]) must render **byte-identical chunk-body
//! HTML** from the same persisted rows, because they call the one
//! shared render function over a borrowed `&rusqlite::Connection`.
//!
//! REQ-3.3a — WAL fixture ordering. A `ReadModel` pool connection
//! opened *before* the writer commits would not observe the writes
//! (SQLite WAL visibility). So the fixture is strict:
//!
//!   1. seed + load + route-build through `IrDb`,
//!   2. render the chunk via the `IrDb` path,
//!   3. **`db.close()`** — commit + WAL checkpoint, drop the writer,
//!   4. THEN open `ReadModel` and render the same chunk via `with_read_conn(|c|
//!      viewer::render_html_for_chunk(c, …))`,
//!   5. assert byte-identical.
//!
//! Because both paths ultimately call the identical
//! `datei_web::viewer::render_html_for_chunk` free function over a
//! `&Connection`, this is equivalence by construction — the test is a
//! tripwire that keeps it that way.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_web::viewer::render_html_for_chunk;
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<head rend="italic">A Title</head>
<p xml:id="p1">first <hi rend="bold">bold</hi> paragraph</p>
<p xml:id="p2">second paragraph</p>
</body></text></TEI>"#;

/// Seed a project IR DB at `assets/{slug}/.tei-ir.sqlite`, load the
/// fixture, build the route map, and return `(temp_dir, db_path,
/// view_id)`. The writer is left OPEN so the caller can render through
/// it before closing (step 2 → step 3 of the REQ-3.3a ordering).
fn seed() -> (TempDir, std::path::PathBuf, IrDb, datei_store_build::ir::types::ViewId) {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("proj");
    std::fs::create_dir_all(&project_dir).expect("mkdir project");
    let db_path = project_dir.join(".tei-ir.sqlite");

    let mut db = IrDb::open(&db_path).expect("open writable IR DB");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )
        .expect("register source file");
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("v").expect("ensure view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind view file");
    db.rebuild_route_map(view).expect("rebuild route map");
    db.materialise_layer_b_identity(view).expect("materialise layer B");
    // Every view carries a page setup; the render path requires it. Bind
    // a `main` text slot to the seeded item so the cell paints the body.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();
    (assets, db_path, db, view)
}

#[tokio::test]
async fn irdb_and_readonlydb_render_byte_identical_chunk_body() {
    let (_assets, db_path, db, view) = seed();

    // (2) Render via the writable admin handle (the configurator path,
    // through the IrDb `&self` render wrapper).
    let admin_html = db.render_html_for_chunk(view, 0).expect("render chunk 0 via IrDb");

    // (3) Commit + WAL checkpoint + drop the writer BEFORE opening the
    // read-only pool (REQ-3.3a). Without this ordering a ReadModel
    // connection could miss the writes.
    db.close().expect("close writer");

    // (4) Open the read-only handle and render the same chunk through
    // the server-side seam: with_read_conn lends a pooled &Connection
    // to the identical viewer free function.
    let ro = ReadModel::open(&db_path, JournalMode::Wal).await.expect("open ReadModel");
    let serve_html = ro
        .with_read_conn(move |conn| render_html_for_chunk(&datei_web::ReadHandle::new(conn), view, 0))
        .await
        .expect("render chunk 0 via ReadModel");

    // (5) Byte-identical (REQ-3.2). Not just "structurally equal" —
    // the exact same String.
    assert_eq!(
        admin_html, serve_html,
        "chunk-body HTML must be byte-identical across IrDb and ReadModel handles"
    );
    // Sanity guards so a silently-empty render can't make the equality
    // trivially pass.
    assert!(
        !admin_html.is_empty(),
        "rendered HTML must be non-empty (guards against a stale/empty read handle)"
    );
    assert!(
        admin_html.contains("<tei-tei") && admin_html.contains("bold"),
        "expected real rendered content; got: {admin_html}"
    );
}

/// The same guarantee for a **DaTEI Table** slot, whose printer resolves
/// its own scope, evaluates conditions, and paints its own containers —
/// all through the one `&Connection` seam, so the two handles cannot
/// diverge here either.
///
/// The fixture's condition reads `param(…)`, and both surfaces pass the
/// request's query map in as plain data: rendering with the identical
/// map must therefore produce identical HTML. (A `param()` condition is
/// what would expose a surface that forgot to plumb the map — it would
/// evaluate `""` on one side and paint nothing.)
#[tokio::test]
async fn a_table_slot_renders_byte_identically_across_handles() {
    use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
    use datei_store_build::ir::types::SlotKind;
    use datei_web::viewer::{render_html_for_chunk_with_variants, HighlightSpec, RequestParams};

    let (_assets, db_path, mut db, view) = seed();

    db.with_lifecycle_tx(|tx| {
        let table = dt_tables::create_table(tx.conn(), view, "painted")?;
        dt_tables::save_definition(
            tx.conn(),
            table,
            &DtTableDef {
                name: "painted".into(),
                containment_path: None,
                // All bound TEI files (null now means "none").
                file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: None,
                rows: vec![DtRowDef {
                    name: "para".into(),
                    picker_element: "p".into(),
                    filter_json: None,
                    // Reads the request's query map.
                    condition: r#"param("show") == "yes""#.into(),
                    style_json: None,
                    level: None,
                    cells: vec![DtCellDef {
                        condition: "true".into(),
                        value_json: Some(r#"[{"type":"node"}]"#.into()),
                        style_json: None,
                    }],
                }],
            },
        )?;
        let slot = datei_store_build::ir::page_setup::list_slots(tx.conn(), view)?
            .into_iter()
            .find(|s| s.name == "main")
            .expect("main slot");
        datei_store_build::ir::page_setup::set_slot_kind(tx.conn(), slot.id, SlotKind::Table, Some(table))
    })
    .expect("configure table slot");

    let params =
        RequestParams::from_query_map(&std::collections::HashMap::from([("show".to_string(), "yes".to_string())]));

    let admin_html = db
        .render_html_for_chunk_with_variants(view, 0, &[], &HighlightSpec::default(), &params)
        .expect("render via IrDb");
    db.close().expect("close writer");

    let ro = ReadModel::open(&db_path, JournalMode::Wal).await.expect("open ReadModel");
    let serve_html = ro
        .with_read_conn(move |conn| {
            render_html_for_chunk_with_variants(
                &datei_web::ReadHandle::new(conn),
                view,
                0,
                &[],
                &HighlightSpec::default(),
                &params,
            )
        })
        .await
        .expect("render via ReadModel");

    assert_eq!(
        admin_html, serve_html,
        "Table-slot HTML must be byte-identical across IrDb and ReadModel handles"
    );
    assert!(
        admin_html.contains("datei-table-row-para") && admin_html.contains("paragraph"),
        "the param-guarded row must have painted; got: {admin_html}"
    );
}

/// The one unit of a view with no chunking renders byte-identically
/// across the two handles. The cell holding a Table slot reads every
/// bound file — all through the one `&Connection` seam, so the preview
/// (writable) and presenter (read-only) surfaces cannot diverge.
#[tokio::test]
async fn a_unit_cell_renders_byte_identically_across_handles() {
    use datei_store_build::ir::types::SlotKind;
    use datei_store_build::ir::{dt_tables, page_setup};

    const W1: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="A">alpha one</ab>
<ab xml:id="B">beta one</ab>
</body></text></TEI>"#;

    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("proj");
    std::fs::create_dir_all(&project_dir).expect("mkdir project");
    let db_path = project_dir.join(".tei-ir.sqlite");

    let mut db = IrDb::open(&db_path).expect("open writable IR DB");
    let sf1 = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w1.xml").unwrap(),
            "w1.xml",
            ViewFileKind::Tei,
        )
        .expect("register w1");
    db.load_source_file(sf1, W1, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load w1");
    let view = db.ensure_view("v").expect("view");
    db.bind_view_file(view, sf1, ViewFileKind::Tei, 0).expect("bind w1");
    db.with_lifecycle_tx(|tx| {
        datei_store_build::ir::view_config::set(
            tx,
            view,
            &datei_store_build::ir::view_config::ViewConfigKey::ViewChunking,
            &"none".to_string(),
        )
    })
    .expect("set chunking");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    // One Table slot painting `<ab>` occurrences.
    db.with_lifecycle_tx(|tx| {
        page_setup::seed_default(tx.conn(), view)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let table = dt_tables::create_table(tx.conn(), view, "painted")?;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "main",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
        dt_tables::save_definition(
            tx.conn(),
            table,
            &dt_tables::DtTableDef {
                name: "painted".into(),
                containment_path: None,
                file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: None,
                rows: vec![dt_tables::DtRowDef {
                    name: "row".into(),
                    picker_element: "ab".into(),
                    filter_json: None,
                    condition: "true".into(),
                    style_json: None,
                    level: None,
                    cells: vec![dt_tables::DtCellDef {
                        condition: "true".into(),
                        value_json: Some(r#"[{"type":"node"}]"#.into()),
                        style_json: None,
                    }],
                }],
            },
        )?;
        Ok(())
    })
    .expect("configure the table");

    // (2) Render via the writable handle.
    let admin_html = db.render_html_for_chunk(view, 0).expect("render unit 0 via IrDb");

    // (3) Commit + checkpoint + drop the writer before the read pool.
    db.close().expect("close writer");

    // (4) Render the same unit through the read-only seam.
    let ro = ReadModel::open(&db_path, JournalMode::Wal).await.expect("open ReadModel");
    let serve_html = ro
        .with_read_conn(move |conn| render_html_for_chunk(&datei_web::ReadHandle::new(conn), view, 0))
        .await
        .expect("render unit 0 via ReadModel");

    // (5) Byte-identical.
    assert!(
        admin_html.contains("alpha one"),
        "the compared HTML must actually contain the painted content, or \
         the byte-identity below proves nothing about it:\n{admin_html}"
    );
    assert_eq!(
        admin_html, serve_html,
        "unit-cell HTML must be byte-identical across IrDb and ReadModel handles"
    );
}
