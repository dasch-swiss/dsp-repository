//! Behavioural tests of the presenter's boot and routes.
//!
//! The read-only router serves the chrome stylesheet (`/_static/style.css`), the per-project view
//! list (`/{project}`), and the per-view edition CSS (`/{project}/{view}/css`). Fixtures live in
//! `tempfile::TempDir`: we seed a project's model through the writable [`IrDb`] path as
//! `<SHORTCODE>.sqlite`, then call `build_readonly_state` against the directory and exercise the
//! router.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::output::{upsert_output_asset_in_conn, view_css_asset_name};
use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel, READ_CACHE_KIB, READ_MMAP_BYTES};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, search_index, IrDb, IrError};
use rusqlite::Connection;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;
use crate::support::render::RenderExt;

/// Build a fixture `assets/{project}/.tei-ir.sqlite` with one view and one
/// `processed` CSS row. Returns `(temp_dir, view_rowid)`.
fn seed_fixture(project_slug: &str, view_label: &str, css: &[u8]) -> (TempDir, i64) {
    let assets = TempDir::new().expect("tempdir");
    let view_rowid = seed_fixture_into(assets.path(), project_slug, view_label, css);
    (assets, view_rowid)
}

/// [`seed_fixture`] into the existing assets dir `assets`: the project is
/// published under `shortcode`.
fn seed_fixture_into(assets: &Path, shortcode: &str, view_label: &str, css: &[u8]) -> i64 {
    let (view_rowid, mut db) = seed_bundle(assets, shortcode, view_label, css);
    support::mark_all_published(&mut db, &support::shortcode(shortcode));
    db.close().expect("close writer");
    view_rowid
}

/// A bundle directory `dir` under `assets` holding a project with one view
/// and one `processed` CSS row, without a Shortcode or a published view.
/// Returns the view's rowid and the still-open writable DB.
fn seed_bundle(assets: &Path, dir: &str, view_label: &str, css: &[u8]) -> (i64, IrDb) {
    let project_dir = assets.join(dir);
    std::fs::create_dir_all(&project_dir).expect("mkdir project");
    let db_path = project_dir.with_extension("sqlite");

    let mut db = IrDb::open(&db_path).expect("open writable IR DB");
    let (view_rowid, internal_slug) = db
        .with_lifecycle_tx(|tx| {
            let v = ir_db::ensure_view_in_conn(tx.conn(), view_label)?;
            let name: String = tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?", [v.0], |r| r.get(0))?;
            Ok((v.0, name))
        })
        .expect("ensure view");

    db.with_lifecycle_tx(|tx| {
        upsert_output_asset_in_conn(
            tx.conn(),
            &view_css_asset_name(&internal_slug, "processed"),
            Some(view_rowid),
            css,
            "text/css",
        )
    })
    .expect("upsert processed css");
    (view_rowid, db)
}

/// Names for the given project ids: the id lowercased.
fn labels_for(ids: &[&str]) -> HashMap<datei_ports::Shortcode, String> {
    ids.iter().map(|id| (support::shortcode(id), id.to_lowercase())).collect()
}

fn registered(state: &ServeState, id: &str) -> bool {
    state.ready(&support::shortcode(id)).is_some()
}

#[tokio::test]
async fn every_model_named_by_a_shortcode_is_served_under_it() {
    let assets = TempDir::new().unwrap();
    seed_fixture_into(assets.path(), "00AB", "v1", b"x");
    seed_fixture_into(assets.path(), "000F", "v1", b"x");
    seed_fixture_into(assets.path(), "0001", "v1", b"x");
    let state = crate::support::state(assets.path(), HashMap::new(), Default::default())
        .await
        .expect("state");
    for code in ["0001", "000F", "00AB"] {
        assert!(registered(&state, code), "{code}");
    }
    let app = crate::support::mount(Arc::new(state));
    for code in ["0001", "000F", "00AB"] {
        let (status, _) = get_body(app.clone(), &format!("/{code}")).await;
        assert_eq!(status, StatusCode::OK, "{code}");
    }
}

#[tokio::test]
async fn a_model_not_named_by_a_shortcode_is_not_served() {
    let assets = TempDir::new().unwrap();
    seed_fixture_into(assets.path(), "0001", "v1", b"x");
    for dir in ["beta", "00ab", "86A", "0801A"] {
        let (_, db) = seed_bundle(assets.path(), dir, "v1", b"x");
        db.close().expect("close writer");
    }
    let state = crate::support::state(assets.path(), HashMap::new(), Default::default())
        .await
        .expect("state");
    assert_eq!(state.ready_projects().len(), 1);
    let app = crate::support::mount(Arc::new(state));
    for dir in ["beta", "00ab", "86A", "0801A"] {
        let (status, _) = get_body(app.clone(), &format!("/{dir}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{dir}");
    }
}

#[tokio::test]
async fn a_name_from_the_port_names_the_header_and_a_project_without_one_shows_its_shortcode() {
    let assets = TempDir::new().unwrap();
    seed_fixture_into(assets.path(), "0001", "v1", b"x");
    seed_fixture_into(assets.path(), "0002", "v1", b"x");
    let names = HashMap::from([(support::shortcode("0001"), "Alpha".into())]);
    let state = Arc::new(
        crate::support::state(assets.path(), names, Default::default())
            .await
            .expect("state"),
    );
    let app = crate::support::mount(state);

    let (_, named) = get_body(app.clone(), "/0001").await;
    assert!(named.contains(">Alpha</a>"), "{named}");
    let (_, bare) = get_body(app, "/0002").await;
    assert!(
        bare.contains(r#"class="site-title" data-datei-part="header-title" href="/0002">0002</a>"#),
        "{bare}"
    );
}

#[tokio::test]
async fn stylesheet_served_as_css_and_has_no_edition_selectors() {
    let (assets, _) = seed_fixture("0001", "v1", b"x");
    let state = crate::support::state(assets.path(), HashMap::new(), Default::default())
        .await
        .expect("state");
    let app = crate::support::mount(Arc::new(state));

    let resp = app
        .oneshot(Request::get("/_static/style.css").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get("content-type").unwrap(), "text/css; charset=utf-8");
    let body = axum::body::to_bytes(resp.into_body(), 256 * 1024).await.unwrap();
    let css = String::from_utf8(body.to_vec()).unwrap();
    // Chrome CSS must never target edition content. `datei-` names are
    // DaTEI's own markers (the search hit), not TEI elements.
    assert!(
        !css.replace("datei-", "").contains("tei-"),
        "chrome stylesheet must not style tei-* content"
    );
}

#[tokio::test]
async fn the_edition_body_sits_where_datastar_reads_no_attribute() {
    let (assets, slug, _) = seed_loaded_project("0001");
    let app = app_for(assets.path(), labels_for(&["0001"])).await;
    let (status, html) = get_body(app, &format!("/0001/{slug}/chunk/0")).await;
    assert_eq!(status, StatusCode::OK);
    let edition = html
        .split_once(r#"<div class="edition" data-ignore>"#)
        .map(|(_, rest)| rest)
        .expect("the edition body is inside a data-ignore wrapper");
    assert!(edition.contains("<tei-"), "{edition}");
}

async fn empty_db_read_only() -> (TempDir, ReadModel) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join(".tei-ir.sqlite");
    IrDb::open(&db_path).expect("open writer").close().expect("close writer");
    let ro = ReadModel::open(&db_path, JournalMode::Wal).await.expect("open read-only");
    (dir, ro)
}

#[tokio::test]
async fn a_pooled_connection_has_the_read_page_cache_and_memory_map() {
    let (_dir, ro) = empty_db_read_only().await;
    let (cache, mmap) = ro
        .with_read_conn(|c| {
            let cache = c.query_row("PRAGMA cache_size", [], |r| r.get::<_, i64>(0))?;
            let mmap = c.query_row("PRAGMA mmap_size", [], |r| r.get::<_, i64>(0))?;
            Ok((cache, mmap))
        })
        .await
        .expect("read cache_size and mmap_size");
    assert_eq!(cache, -READ_CACHE_KIB);
    assert_eq!(mmap, READ_MMAP_BYTES);
}

#[tokio::test]
async fn a_panic_in_a_read_is_read_panicked_and_the_next_read_succeeds() {
    let (_dir, ro) = empty_db_read_only().await;
    let err = ro
        .with_read_conn(|_| -> Result<(), IrError> { panic!("boom") })
        .await
        .unwrap_err();
    assert!(matches!(err, IrError::ReadPanicked(_)), "got {err:?}");
    let n = ro
        .with_read_conn(|c| c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).map_err(Into::into))
        .await
        .expect("a read after the panic");
    assert_eq!(n, 1);
}

#[tokio::test]
async fn read_only_pool_rejects_writes() {
    // Seed a writable DB, then open it read-only and confirm SQLite refuses
    // an INSERT through the pool.
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join(".tei-ir.sqlite");
    {
        let db = IrDb::open(&db_path).expect("open writer");
        db.close().expect("close writer");
    }

    let ro = ReadModel::open(&db_path, JournalMode::Wal).await.expect("open read-only pool");
    let err = ro
        .with_conn_for_test(|c: &Connection| {
            c.execute("INSERT INTO views(name) VALUES ('x')", [])
                .map(|_| ())
                .map_err(Into::into)
        })
        .await;
    let msg = format!("{:?}", err.unwrap_err());
    assert!(
        msg.to_ascii_lowercase().contains("readonly")
            || msg.to_ascii_lowercase().contains("read-only")
            || msg.to_ascii_lowercase().contains("read only"),
        "expected SQLite readonly-database error, got: {msg}"
    );
}

#[tokio::test]
async fn build_readonly_state_skips_projects_without_db() {
    // A project directory that exists but has no `.tei-ir.sqlite` is skipped;
    // serve must still come up.
    let assets = TempDir::new().unwrap();
    std::fs::create_dir_all(assets.path().join("0002")).unwrap();
    let (seeded, _) = seed_fixture("0001", "v1", b"x");
    let _ = std::fs::create_dir_all(assets.path().join("0001"));
    std::fs::copy(seeded.path().join("0001.sqlite"), assets.path().join("0001.sqlite")).unwrap();

    let state = crate::support::state(assets.path(), HashMap::new(), Default::default())
        .await
        .expect("state");
    assert!(registered(&state, "0001"));
    assert!(!registered(&state, "0002"));
}

#[tokio::test]
async fn build_readonly_state_skips_unreadable_db_without_failing_boot() {
    // A corrupt `.tei-ir.sqlite` must be skipped, not crash boot.
    let assets = TempDir::new().unwrap();
    let bad_dir = assets.path().join("0002");
    std::fs::create_dir_all(&bad_dir).unwrap();
    std::fs::write(bad_dir.with_extension("sqlite"), b"this is not a sqlite database").unwrap();
    // Plus one good project so we can confirm boot proceeds.
    let (seeded, _) = seed_fixture("0001", "v1", b"x");
    let _ = std::fs::create_dir_all(assets.path().join("0001"));
    std::fs::copy(seeded.path().join("0001.sqlite"), assets.path().join("0001.sqlite")).unwrap();

    let state = crate::support::state(assets.path(), HashMap::new(), Default::default())
        .await
        .expect("boot must not fail on a corrupt project DB");
    assert!(registered(&state, "0001"), "good project still registered");
    assert!(!registered(&state, "0002"), "corrupt project skipped");
}

#[tokio::test]
async fn build_readonly_state_skips_a_db_of_another_schema_version() {
    let assets = TempDir::new().unwrap();
    for slug in ["0001", "0002"] {
        let (seeded, _) = seed_fixture(slug, "v1", b"x");
        let dir = assets.path().join(slug);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(seeded.path().join(slug).with_extension("sqlite"), dir.with_extension("sqlite")).unwrap();
    }
    let conn = Connection::open(assets.path().join("0002.sqlite")).unwrap();
    conn.pragma_update(None, "user_version", 62).unwrap();
    conn.close().map_err(|(_, e)| e).unwrap();

    let state = crate::support::state(assets.path(), HashMap::new(), Default::default())
        .await
        .expect("boot must not fail on a project of another schema version");
    assert!(registered(&state, "0001"));
    assert!(!registered(&state, "0002"));
}

// ===== Project page + slug CSS route ===========================

/// Seed `assets/{project}/.tei-ir.sqlite` with the given views. Each entry is
/// `(slug, label, chunked)`: a chunked view gets a `route_map` row (via a
/// minimal source_file + node), so it is listed; a chunkless view has no
/// `route_map` and must be omitted from the project page. Every chunked view
/// also gets a `processed` CSS asset. Returns the temp assets dir.
fn seed_project_with_views(project_slug: &str, views: &[(&str, &str, bool)]) -> TempDir {
    use datei_store_build::ir::ViewFileKind;

    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join(project_slug);
    std::fs::create_dir_all(&project_dir).expect("mkdir project");
    let db_path = project_dir.with_extension("sqlite");

    let mut db = IrDb::open(&db_path).expect("open writable IR DB");
    db.with_lifecycle_tx(|tx| {
        let c = tx.conn();
        let sf = ir_db::register_source_file_in_conn(
            c,
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )?;
        for (slug, label, chunked) in views {
            let view = ir_db::ensure_view_with_name_in_conn(c, slug, label)?;
            if *chunked {
                // One minimal node + one route_map chunk so the view lists.
                c.execute(
                    "INSERT INTO nodes(source_file_id, ordinal, doc_order, subtree_end, kind, element_name, depth) \
                     VALUES(?1, 0, 0, 0, 'element', 'body', 0)",
                    rusqlite::params![sf.0],
                )?;
                let node_id = c.last_insert_rowid();
                c.execute(
                    "INSERT INTO route_map(view_id, chunk_idx, root_node_id, doc_order_end) \
                     VALUES(?1, 0, ?2, 0)",
                    rusqlite::params![view.0, node_id],
                )?;
                upsert_output_asset_in_conn(
                    c,
                    &view_css_asset_name(slug, "processed"),
                    Some(view.0),
                    format!("/* {slug} */").as_bytes(),
                    "text/css",
                )?;
            }
        }
        Ok::<(), datei_store_build::ir::IrError>(())
    })
    .expect("seed views");
    support::mark_all_published(&mut db, &support::shortcode(project_slug));
    db.close().expect("close writer");
    assets
}

async fn get_body(app: axum::Router, uri: &str) -> (StatusCode, String) {
    let resp = app
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn app_for(assets: &std::path::Path, labels: HashMap<datei_ports::Shortcode, String>) -> axum::Router {
    let state = crate::support::state(assets, labels, Default::default()).await.expect("state");
    crate::support::mount(Arc::new(state))
}

#[tokio::test]
async fn project_page_lists_only_chunked_views_by_label() {
    // `reading` + `diplomatic` are chunked; `empty` has no route_map.
    let assets = seed_project_with_views(
        "0001",
        &[
            ("reading", "Reading text", true),
            ("diplomatic", "Diplomatic", true),
            ("empty", "Not loaded", false),
        ],
    );
    let app = app_for(assets.path(), labels_for(&["0001"])).await;

    let (status, html) = get_body(app, "/0001").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Reading text"), "chunked view listed by label");
    assert!(html.contains("Diplomatic"), "chunked view listed by label");
    assert!(!html.contains("Not loaded"), "chunkless view must be omitted");
    // Listing order is `views.id` ascending; `reading` was seeded before
    // `diplomatic`.
    let reading_at = html.find("Reading text").unwrap();
    let diplomatic_at = html.find("Diplomatic").unwrap();
    assert!(reading_at < diplomatic_at, "order follows views.id");
    // Links target the first chunk.
    assert!(html.contains("href=\"/0001/reading/chunk/0\""), "links to first chunk");
}

#[tokio::test]
async fn project_page_lists_published_views_in_document_order() {
    let assets = seed_project_with_views(
        "0001",
        &[
            ("reading", "Reading text", true),
            ("diplomatic", "Diplomatic", true),
            ("notes", "Notes", true),
        ],
    );
    // Publication order in the call is irrelevant; the project's views are
    // in the order they were created in.
    support::set_published_views(&assets.path().join("0001.sqlite"), &["diplomatic", "reading", "ghost"]);
    let app = app_for(assets.path(), labels_for(&["0001"])).await;

    let (status, html) = get_body(app, "/0001").await;
    assert_eq!(status, StatusCode::OK);
    let read_at = html.find("Reading text").expect("reading listed");
    let dip_at = html.find("Diplomatic").expect("diplomatic listed");
    assert!(read_at < dip_at, "document order (reading before diplomatic)");
    assert_eq!(html.matches("class=\"viewlink\"").count(), 2, "{html}");
}

#[tokio::test]
async fn every_view_scoped_route_404s_for_an_unpublished_view() {
    let assets = seed_project_with_views("0001", &[("reading", "Reading", true), ("notes", "Notes", true)]);
    let db_path = assets.path().join("0001.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    search_index::build(&mut db, |_| {}).expect("build search index");
    db.close().expect("close");
    support::set_published_views(&db_path, &["reading"]);

    let app = app_for(assets.path(), labels_for(&["0001"])).await;
    for published in ["/0001/reading/css", "/0001/search?q=x&scope=reading"] {
        let (status, _) = get_body(app.clone(), published).await;
        assert_eq!(status, StatusCode::OK, "{published}");
    }
    let (status, _) = get_body(app.clone(), "/0001/search/popover?q=x&scope=reading").await;
    assert_eq!(status, StatusCode::OK, "published scope popover");
    for tail in [
        "/0001/notes",
        "/0001/notes/css",
        "/0001/notes/chunk/0",
        "/0001/search?q=x&scope=notes",
        "/0001/search/popover?q=x&scope=notes",
    ] {
        let (status, _) = get_body(app.clone(), tail).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{tail}");
    }
}

#[tokio::test]
async fn project_page_404_for_an_unregistered_project() {
    let assets = seed_project_with_views("0001", &[("reading", "Reading", true)]);
    let app = app_for(assets.path(), labels_for(&["0001"])).await;
    let (status, _) = get_body(app, "/0002").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn slug_css_route_serves_processed_asset_and_404s_when_absent() {
    let assets = seed_project_with_views("0001", &[("reading", "Reading", true), ("empty", "Empty", false)]);
    let config = labels_for(&["0001"]);

    // A chunked view has a processed asset → bytes served.
    let app = app_for(assets.path(), labels_for(&["0001"])).await;
    let (status, css) = get_body(app, "/0001/reading/css").await;
    assert_eq!(status, StatusCode::OK);
    assert!(css.contains("/* reading */"), "serves the processed CSS bytes");

    // A view with no processed asset → 404 (page still renders unstyled).
    let app2 = app_for(assets.path(), config).await;
    let (status2, _) = get_body(app2, "/0001/empty/css").await;
    assert_eq!(status2, StatusCode::NOT_FOUND);
}

// ===== View reading (chunk render + nav) =======================

const TEI_FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<head rend="italic">A Title</head>
<p xml:id="p1">first <hi rend="bold">bold</hi> paragraph</p>
<p xml:id="p2">second paragraph</p>
</body></text></TEI>"#;

/// Seed a project with one file and a view with no chunking, its cell
/// holding a Table slot. Returns `(assets, view_slug)`.
fn seed_unit_project(project_slug: &str) -> (TempDir, String) {
    seed_table_project(project_slug, None)
}

/// As [`seed_unit_project`], but with `Some(container)` the view is
/// chunked by that container over a file with two divisions — several
/// units, which is what the unit navigation needs.
fn seed_table_project(project_slug: &str, container: Option<&str>) -> (TempDir, String) {
    use datei_store_build::ir::types::SlotKind;
    use datei_store_build::ir::view_config::{self, ViewConfigKey};
    use datei_store_build::ir::{dt_tables, page_setup, ViewFileKind};

    const W1: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="A">alpha one</ab>
<ab xml:id="B">beta one</ab>
</body></text></TEI>"#;

    // Two divisions, so a container view has more than one unit.
    const M1: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<div><ab xml:id="A">alpha one</ab></div>
<div><ab xml:id="B">alpha two</ab></div>
</body></text></TEI>"#;
    let w1 = if container.is_some() { M1 } else { W1 };

    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join(project_slug);
    std::fs::create_dir_all(&project_dir).expect("mkdir project");
    let db_path = project_dir.with_extension("sqlite");

    let mut db = IrDb::open(&db_path).expect("open writable IR DB");
    let sf1 = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w1.xml").unwrap(),
            "w1.xml",
            ViewFileKind::Tei,
        )
        .expect("register w1");
    db.load_source_file(sf1, w1, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load w1");
    let view = db.ensure_view("Vergl").expect("view");
    db.bind_view_file(view, sf1, ViewFileKind::Tei, 0).expect("bind w1");
    // The chunking is set at view creation in a real project, so set it
    // before anything derives from it: `rebuild_route_map` reads it, and
    // a fixture that set it afterwards would keep stale rows.
    db.with_lifecycle_tx(|tx| match container {
        None => view_config::set(tx, view, &ViewConfigKey::ViewChunking, &"none".to_string()),
        Some(element) => {
            view_config::set(tx, view, &ViewConfigKey::ViewChunking, &"container".to_string())?;
            view_config::set(tx, view, &ViewConfigKey::ContainerElement, &element.to_string())
        }
    })
    .expect("set chunking");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    let view_slug: String = db
        .with_lifecycle_tx(|tx| {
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
            Ok(tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?1", [view.0], |r| r.get::<_, String>(0))?)
        })
        .expect("configure the table + read slug");

    support::mark_all_published(&mut db, &support::shortcode(project_slug));
    db.close().expect("close writer");
    (assets, view_slug)
}

#[tokio::test]
async fn the_project_page_lists_a_view_whose_units_are_not_chunks() {
    // The list keeps views that have something to read. A view with no
    // chunking has no `route_map` rows by design, so testing that table
    // would publish the view and then leave it off the page that links
    // to it, reachable only by typing the URL.
    let (assets, slug) = seed_unit_project("0001");
    let app = app_for(assets.path(), labels_for(&["0001"])).await;

    let (status, html) = get_body(app, "/0001").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        html.contains(&format!("/0001/{slug}")),
        "the project page must link the view: {html}"
    );
}

#[tokio::test]
async fn the_chunk_route_renders_a_units_table() {
    // One reader route serves every unit model. A view with no chunking
    // serves its one unit at `/chunk/0`, and the cell holding its Table
    // slot paints the files' content — no route of its own.
    let (assets, slug) = seed_unit_project("0001");
    let app = app_for(assets.path(), labels_for(&["0001"])).await;

    let (status, html) = get_body(app, &format!("/0001/{slug}/chunk/0")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("alpha one"), "witness content painted");
    assert!(
        html.contains("datei-grid-cell"),
        "and it is painted inside a page-setup cell, not a surface of \
         its own: {html}"
    );
}

#[tokio::test]
async fn a_reader_walks_units_with_the_ordinary_chunk_controls() {
    // The presenter's own prev/next, over a container view's chunks: the
    // same controls that page a split view, because there is one reader
    // route and one paginator.
    let (assets, slug) = seed_table_project("0001", Some("div"));

    let (status, first) = get_body(
        app_for(assets.path(), labels_for(&["0001"])).await,
        &format!("/0001/{slug}/chunk/0"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        first.contains(&format!("href=\"/0001/{slug}/chunk/1\"")),
        "the first unit offers Next: {first}"
    );
    assert!(
        first.contains(r#"<span class="navlink disabled" aria-hidden="true">←"#),
        "and has no Prev to follow: {first}"
    );

    // Follow Next: the second unit is reachable and offers Prev back.
    let (status, second) = get_body(
        app_for(assets.path(), labels_for(&["0001"])).await,
        &format!("/0001/{slug}/chunk/1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        second.contains(&format!("href=\"/0001/{slug}/chunk/0\"")),
        "the last unit offers Prev: {second}"
    );
    assert!(
        second.contains(r#"<span class="navlink disabled" aria-hidden="true">→"#),
        "and no Next beyond it: {second}"
    );
}

#[tokio::test]
async fn a_unit_past_the_last_is_404_on_the_chunk_route() {
    let (assets, slug) = seed_unit_project("0001");
    let app = app_for(assets.path(), labels_for(&["0001"])).await;

    let (status, _) = get_body(app, &format!("/0001/{slug}/chunk/99")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Seed `assets/{project}/.tei-ir.sqlite` with a real loaded view, its
/// route map + Layer B built. Returns `(temp_dir, view_slug, writable_chunk0_html)`
/// — the view's slug (`views.name`) for URL building, and the
/// writable-handle render of chunk 0 captured through the writable `IrDb` BEFORE
/// close, for the byte-identity assertion.
fn seed_loaded_project(project_slug: &str) -> (TempDir, String, String) {
    use datei_store_build::ir::ViewFileKind;

    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join(project_slug);
    std::fs::create_dir_all(&project_dir).expect("mkdir project");
    let db_path = project_dir.with_extension("sqlite");

    let mut db = IrDb::open(&db_path).expect("open writable IR DB");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )
        .expect("register source file");
    db.load_source_file(sf, TEI_FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("Reading").expect("ensure view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind view file");
    db.rebuild_route_map(view).expect("rebuild route map");
    db.materialise_layer_b_identity(view).expect("materialise layer B");
    // Every view carries a page setup; the render path requires it.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();

    // The view's opaque slug (`views.name`) — the presenter URL segment.
    let view_slug: String = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?1", [view.0], |r| r.get::<_, String>(0))?)
        })
        .expect("read view slug");

    // Writable-handle render of chunk 0, captured before the writer commits+closes.
    // The fixture configures no edited styles, so `materialize_value_variants`
    // is empty for both sides; `render_html_for_chunk` (which delegates with an
    // empty variant slice) is therefore byte-identical to what the presenter
    // renders.
    let writable_html = db.render_html_for_chunk(view, 0).expect("writable-handle render chunk 0");

    support::mark_all_published(&mut db, &support::shortcode(project_slug));
    db.close().expect("close writer");
    (assets, view_slug, writable_html)
}

#[tokio::test]
async fn view_reading_chunk_html_is_byte_identical_to_writable_handle_render() {
    let (assets, slug, writable_html) = seed_loaded_project("0001");
    let app = app_for(assets.path(), labels_for(&["0001"])).await;

    let (status, html) = get_body(app, &format!("/0001/{slug}/chunk/0")).await;
    assert_eq!(status, StatusCode::OK);
    // The rendered edition body must appear byte-for-byte inside the framed
    // reading page (the presenter passes the same variants → same HTML).
    assert!(!writable_html.is_empty(), "writable-handle render non-empty (guard)");
    assert!(
        html.contains(&writable_html),
        "presenter edition body must equal the writable-handle render\n--- writable handle ---\n{writable_html}"
    );
    assert!(
        writable_html.contains("<tei-tei"),
        "expected real rendered content, got: {writable_html}"
    );
}

#[tokio::test]
async fn view_root_serves_first_chunk() {
    let (assets, slug, _) = seed_loaded_project("0001");
    let app = app_for(assets.path(), labels_for(&["0001"])).await;
    // Bare /{project}/{view} serves chunk 0 (200), not a redirect.
    let (status, html) = get_body(app, &format!("/0001/{slug}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<tei-tei"), "first chunk rendered");
    // The reading page carries a chrome <h1> (the view heading), so the primary
    // content page always has a top-level heading.
    assert!(html.contains("<h1"), "reading page has a chrome h1");
    // Reading page imports the edition CSS + is a full HTML doc.
    assert!(
        html.contains(&format!("@import url(\"/0001/{slug}/css\") layer(datei-edition);")),
        "reading page imports the per-view edition CSS"
    );
}

#[tokio::test]
async fn view_reading_404s() {
    let (assets, slug, _) = seed_loaded_project("0001");

    // Out-of-range chunk (the fixture yields a small, bounded chunk count).
    let (s1, _) = get_body(
        app_for(assets.path(), labels_for(&["0001"])).await,
        &format!("/0001/{slug}/chunk/9999"),
    )
    .await;
    assert_eq!(s1, StatusCode::NOT_FOUND, "out-of-range chunk → 404");

    // Unknown view slug.
    let (s2, _) = get_body(app_for(assets.path(), labels_for(&["0001"])).await, "/0001/nope/chunk/0").await;
    assert_eq!(s2, StatusCode::NOT_FOUND, "unknown view slug → 404");

    // A project with no bundle.
    let (s3, _) = get_body(
        app_for(assets.path(), labels_for(&["0001"])).await,
        &format!("/0002/{slug}/chunk/0"),
    )
    .await;
    assert_eq!(s3, StatusCode::NOT_FOUND, "unregistered project → 404");
}

#[tokio::test]
async fn empty_view_reading_404s() {
    // A view with no route_map (chunkless) has no readable chunk.
    let assets = seed_project_with_views("0001", &[("empty", "Empty", false)]);
    let app = app_for(assets.path(), labels_for(&["0001"])).await;
    let (status, _) = get_body(app, "/0001/empty/chunk/0").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "empty view → 404");
}

#[tokio::test]
async fn chunk_nav_shows_position_and_end_caps() {
    let (assets, slug, _) = seed_loaded_project("0001");
    let app = app_for(assets.path(), labels_for(&["0001"])).await;
    let (status, html) = get_body(app, &format!("/0001/{slug}/chunk/0")).await;
    assert_eq!(status, StatusCode::OK);
    // The nav shows the unit's label; without a unit filter label it has no
    // <select>.
    assert!(html.contains(r#"<span class="navpos">"#), "label present");
    assert!(!html.contains("<select"), "no select without its label");
}

/// The highlight params are public surface on the presenter: a reader
/// opens a pasted URL, so a malformed value must never cost them the
/// page. A typed `Query<Option<bool>>` would 400 on every row below.
#[tokio::test]
async fn presenter_never_rejects_a_malformed_highlight_param() {
    let (assets, slug, _) = seed_loaded_project("0001");

    for query in [
        "hi=true",
        "hi=false",
        "hi=1",
        "hi=0",
        "hi=TRUE",
        "hi",
        "elem=persname&hi=1",
        "elem=&hi=true",
        "attr=ref&attr-value=%23KELLER.G&hi=true",
        "elem=persname&unknown=x&hi=true",
    ] {
        let app = app_for(assets.path(), labels_for(&["0001"])).await;
        let (status, html) = get_body(app, &format!("/0001/{slug}?{query}")).await;
        assert_eq!(status, StatusCode::OK, "`?{query}` must still serve the edition, not 400");
        assert!(html.contains("<tei-tei"), "`?{query}` must still render the chunk");
    }
}

/// Both reading routes take the params — the bare view route opens at
/// chunk 0 and is the one a shared link most often uses.
#[tokio::test]
async fn presenter_highlights_on_both_reading_routes() {
    let (assets, slug, _) = seed_loaded_project("0001");

    for path in [format!("/0001/{slug}"), format!("/0001/{slug}/chunk/0")] {
        let app = app_for(assets.path(), labels_for(&["0001"])).await;
        let (status, plain) = get_body(app, &path).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            !plain.contains(datei_web::viewer::HIGHLIGHT_CLASS),
            "no marker without params on {path}"
        );

        let app = app_for(assets.path(), labels_for(&["0001"])).await;
        let (status, highlighted) = get_body(app, &format!("{path}?elem=p&hi=true")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            highlighted.contains(datei_web::viewer::HIGHLIGHT_CLASS),
            "`?elem=p&hi=true` must stamp the marker on {path}: {highlighted}"
        );
    }
}

/// Absent params must leave the presenter's output untouched, so the
/// byte-identity contract with the writable-handle render still holds.
#[tokio::test]
async fn presenter_output_is_unchanged_when_params_are_absent() {
    let (assets, slug, _) = seed_loaded_project("0001");

    let (_, bare) = get_body(
        app_for(assets.path(), labels_for(&["0001"])).await,
        &format!("/0001/{slug}/chunk/0"),
    )
    .await;
    let (_, hi_false) = get_body(
        app_for(assets.path(), labels_for(&["0001"])).await,
        &format!("/0001/{slug}/chunk/0?elem=p&hi=false"),
    )
    .await;
    assert_eq!(
        bare, hi_false,
        "a selection with `hi=false` must render exactly as no params at all"
    );
}

/// The gap the first cut of this feature fell through: both entry routes
/// were tested, but never a *step* between chunks. The prev/next links are
/// the navigation between units — a link that drops the params makes a
/// shared highlight URL work for exactly one page view.
///
/// Needs a two-chunk view: `chunk_nav` renders no links at all when
/// `total == 1`, so the single-file fixture cannot see this.
fn seed_two_chunk_project(project_slug: &str) -> (TempDir, String) {
    use datei_store_build::ir::ViewFileKind;

    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join(project_slug);
    std::fs::create_dir_all(&project_dir).expect("mkdir project");
    let db_path = project_dir.with_extension("sqlite");

    let mut db = IrDb::open(&db_path).expect("open writable IR DB");
    let view = db.ensure_view("Reading").expect("ensure view");
    // Default granularity is per-file, so two bound files = two chunks.
    for (i, name) in ["a.xml", "b.xml"].iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(name).unwrap(),
                name,
                ViewFileKind::Tei,
            )
            .expect("register source file");
        db.load_source_file(sf, TEI_FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32)
            .expect("bind view file");
    }
    db.rebuild_route_map(view).expect("rebuild route map");
    db.materialise_layer_b_identity(view).expect("materialise layer B");
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();

    let view_slug: String = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?1", [view.0], |r| r.get::<_, String>(0))?)
        })
        .expect("read view slug");
    support::mark_all_published(&mut db, &support::shortcode(project_slug));
    db.close().expect("close writer before read-only open");
    (assets, view_slug)
}

#[tokio::test]
async fn presenter_nav_links_preserve_the_highlight() {
    let (assets, slug) = seed_two_chunk_project("0001");

    let (status, html) = get_body(
        app_for(assets.path(), labels_for(&["0001"])).await,
        &format!("/0001/{slug}/chunk/0?elem=p&hi=true"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        html.contains(datei_web::viewer::HIGHLIGHT_CLASS),
        "guard: chunk 0 must actually be highlighted first: {html}"
    );

    // Pull the "Next" href out of the rendered page and follow it, rather
    // than constructing the URL — the whole bug was that the emitted href
    // differed from what we assumed.
    let next = html
        .split("href=\"")
        .find(|s| s.starts_with(&format!("/0001/{slug}/chunk/1")))
        .map(|s| s.split('"').next().unwrap().replace("&amp;", "&"))
        .unwrap_or_else(|| panic!("a Next link to chunk 1 must exist: {html}"));

    let (status, next_html) = get_body(app_for(assets.path(), labels_for(&["0001"])).await, &next).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        next_html.contains(datei_web::viewer::HIGHLIGHT_CLASS),
        "following the rendered Next link must keep the highlight; href was {next}"
    );
}

/// The mirror case: with no highlight params the nav links stay exactly as
/// they were, so a plain reader's URLs are unchanged.
#[tokio::test]
async fn presenter_nav_links_are_bare_without_a_highlight() {
    let (assets, slug) = seed_two_chunk_project("0001");
    let (_, html) = get_body(
        app_for(assets.path(), labels_for(&["0001"])).await,
        &format!("/0001/{slug}/chunk/0"),
    )
    .await;
    assert!(
        html.contains(&format!("href=\"/0001/{slug}/chunk/1\"")),
        "a bare request must emit a bare href: {html}"
    );
}
