//! A view's `view.page_width` sets its edition on a page-like measure.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const LETTER: &str =
    r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>letter</p></body></text></TEI>"#;

async fn fixture() -> (TempDir, Arc<ServeState>) {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let path = "letters/0.xml";
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(path).unwrap(),
            path,
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, LETTER, &ConflictMap::default()).expect("load");
    for (name, width) in [("Seite", Some("page")), ("Voll", None), ("Falsch", Some("a4"))] {
        let view = db
            .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), name, name))
            .expect("view");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        db.with_lifecycle_tx(|tx| {
            support::seed_default_with_main_text_slot(tx.conn(), view)?;
            if let Some(width) = width {
                view_config::set::<String>(tx, view, &ViewConfigKey::ViewPageWidth, &width.into())?;
            }
            Ok(())
        })
        .expect("config");
    }
    db.close().expect("close");
    let assets = support::publish(work.path(), &support::shortcode("0003"), &["Seite", "Voll", "Falsch"]);
    let config = HashMap::from([(support::shortcode("0003"), "Seite".into())]);
    let state = Arc::new(
        crate::support::state(assets.path(), config, Default::default())
            .await
            .expect("state"),
    );
    (assets, state)
}

async fn page(state: &Arc<ServeState>, uri: &str) -> String {
    let resp = crate::support::mount(state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    assert_eq!(resp.status(), StatusCode::OK, "{uri}");
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    String::from_utf8_lossy(&body).to_string()
}

#[tokio::test]
async fn a_page_width_view_marks_its_edition_and_any_other_keeps_the_plain_markup() {
    let (_assets, state) = fixture().await;
    let marked = page(&state, "/0003/Seite/chunk/0").await;
    assert!(
        marked.contains(r#"<div class="edition" data-ignore data-page-width="page""#),
        "{marked}"
    );
    for view in ["Voll", "Falsch"] {
        let plain = page(&state, &format!("/0003/{view}/chunk/0")).await;
        assert!(plain.contains(r#"<div class="edition" data-ignore>"#), "{view}: {plain}");
    }
}
