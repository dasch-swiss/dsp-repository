//! The reader search over a `file_driven` view: a result links its window
//! by the window's declared id, and the link opens that window with the
//! hit marked.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, driving_file, page_setup, search_index, IrDb, IrError};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
  <titleStmt><title>D</title></titleStmt>
  <sourceDesc><listWit><witness xml:id="wA"/></listWit></sourceDesc>
</fileDesc></teiHeader><standOff>
  <linkGrp type="alignment" xml:id="GEN.1" n="Genesis 1" domains="#wA"><link xml:id="L1" target="a.xml#v1"/></linkGrp>
  <linkGrp type="alignment" xml:id="GEN.2" n="Genesis 2" domains="#wA"><link xml:id="L2" target="a.xml#v2"/></linkGrp>
</standOff></TEI>"##;

/// A published edition `bibles` with a `file_driven` view painting its
/// windows and a chunk view, indexed.
fn assets() -> TempDir {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("Driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .expect("kind");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(
        sf,
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><ab xml:id="v1">luz</ab><ab xml:id="v2">agua</ab></body></text></TEI>"#,
        &ConflictMap::default(),
    )
    .expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("load driving file");
    db.with_lifecycle_tx(|tx| {
        page_setup::seed_default(tx.conn(), view)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "syn",
            SlotKind::FileDriven,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .expect("page setup");
    // A chunk view beside it, one chunk per file.
    let plain = db.ensure_view("Plain").expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("c.xml").unwrap(),
            "c.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(
        sf,
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>agua</p></body></text></TEI>"#,
        &ConflictMap::default(),
    )
    .expect("load");
    db.bind_view_file(plain, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(plain).expect("route map");
    db.materialise_layer_b_identity(plain).expect("layer b");
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), plain))
        .expect("page setup");
    search_index::build(&mut db, |_| {}).expect("build");
    db.close().expect("close");
    support::publish_all(work.path(), &support::shortcode("0001"))
}

async fn state(assets: &TempDir) -> Arc<ServeState> {
    let config = HashMap::from([(support::shortcode("0001"), "Bibles".into())]);
    Arc::new(
        crate::support::state(assets.path(), config, Default::default())
            .await
            .expect("state"),
    )
}

/// The page at `uri`, which answers 200.
async fn page(state: &Arc<ServeState>, uri: &str) -> String {
    let resp = crate::support::mount(state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    let body = String::from_utf8_lossy(&body).to_string();
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// The slug of the view labelled `label`.
async fn slug_of(assets: &TempDir, label: &str) -> String {
    let db = ReadModel::open(&assets.path().join("0001.sqlite"), JournalMode::Rollback)
        .await
        .expect("open");
    let label = label.to_owned();
    db.with_read_conn(move |c| {
        Ok(ir_db::list_views_with_slug_and_label_in_conn(c)?
            .into_iter()
            .find(|(_, _, l)| *l == label)
            .map(|(_, slug, _)| slug)
            .expect("a view"))
    })
    .await
    .expect("slug")
}

async fn slug(assets: &TempDir) -> String {
    slug_of(assets, "Driven").await
}

#[tokio::test]
async fn a_result_links_its_window_by_id_and_opens_it_with_the_hit_marked() {
    let assets = assets();
    let state = state(&assets).await;
    let slug = slug(&assets).await;
    let html = page(&state, "/0001/search?q=agua").await;
    let prefix = format!("href=\"/0001/{slug}?w=GEN.2&amp;build=");
    let at = html.find(&prefix).unwrap_or_else(|| panic!("{prefix} in {html}"));
    let rest = &html[at + "href=\"".len()..];
    let href = rest[..rest.find('"').expect("href end")].replace("&amp;", "&");
    assert!(href.contains("#hit-"), "{href}");
    assert!(html[at..].contains("Genesis 2"), "{html}");

    let (unit, fragment) = href.split_once('#').expect("a fragment");
    let opened = page(&state, unit).await;
    let mark = format!(r#"<mark class="datei-search-hit" id="{fragment}" tabindex="-1" autofocus>agua</mark>"#);
    assert!(opened.contains(&mark), "{mark} in {opened}");
}

#[tokio::test]
async fn a_chunk_view_beside_it_links_its_chunks() {
    let assets = assets();
    let state = state(&assets).await;
    let html = page(&state, "/0001/search?q=agua").await;
    let window = format!("href=\"/0001/{}?w=GEN.2&amp;build=", slug(&assets).await);
    let chunk = format!("href=\"/0001/{}/chunk/0?build=", slug_of(&assets, "Plain").await);
    assert!(html.contains(&window), "{window} in {html}");
    assert!(html.contains(&chunk), "{chunk} in {html}");
}
