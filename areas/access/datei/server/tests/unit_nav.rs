//! A view's `view.unit_nav` shows or hides the unit navigation's Prev, unit
//! and Next, arrows named by the project's labels.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::ui_labels::{self, UiLabels};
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

/// Three views of the same two letters: `Ohne` hides the unit navigation,
/// `Gezeigt` shows it explicitly and `Mit` leaves the key absent.
async fn fixture() -> (TempDir, Arc<ServeState>) {
    fixture_with(UiLabels::default()).await
}

/// [`fixture`], its project's controls named by `labels`.
async fn fixture_with(labels: UiLabels) -> (TempDir, Arc<ServeState>) {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let mut files = Vec::new();
    for path in ["letters/0.xml", "letters/1.xml"] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, LETTER, &ConflictMap::default()).expect("load");
        files.push(sf);
    }
    for (name, unit_nav) in [("Ohne", Some("hidden")), ("Gezeigt", Some("shown")), ("Mit", None)] {
        let view = db
            .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), name, name))
            .expect("view");
        for (ordinal, sf) in files.iter().enumerate() {
            db.bind_view_file(view, *sf, ViewFileKind::Tei, ordinal as i32).expect("bind");
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        db.with_lifecycle_tx(|tx| {
            support::seed_default_with_main_text_slot(tx.conn(), view)?;
            if let Some(unit_nav) = unit_nav {
                view_config::set::<String>(tx, view, &ViewConfigKey::ViewUnitNav, &unit_nav.into())?;
            }
            Ok(())
        })
        .expect("config");
    }
    db.with_lifecycle_tx(|tx| ui_labels::write(tx.conn(), &labels)).expect("labels");
    db.close().expect("close");
    let assets = support::publish(work.path(), &support::shortcode("0003"), &["Ohne", "Gezeigt", "Mit"]);
    let config = HashMap::from([(support::shortcode("0003"), "Mit".into())]);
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
async fn a_hidden_unit_nav_leaves_the_units_group_empty() {
    let (_assets, state) = fixture().await;
    let body = page(&state, "/0003/Ohne/chunk/0").await;
    assert!(body.contains(r#"<div class="nav-units"></div>"#), "{body}");
}

#[tokio::test]
async fn a_shown_or_absent_unit_nav_steps_through_the_units() {
    let (_assets, state) = fixture().await;
    for view in ["Gezeigt", "Mit"] {
        let body = crate::support::without_step_keys(&page(&state, &format!("/0003/{view}/chunk/0")).await);
        assert!(
            body.contains(r#"<div class="nav-units"><span class="navlink disabled" aria-hidden="true">←</span>"#),
            "{view}: {body}"
        );
        assert!(body.contains(r#"aria-label="Next">→</a>"#), "{view}: {body}");
    }
}

#[tokio::test]
async fn the_arrows_are_named_by_the_project_s_labels() {
    let labels = UiLabels {
        previous_unit: Some("Zurück".into()),
        next_unit: Some("Weiter".into()),
        ..UiLabels::default()
    };
    let (_assets, state) = fixture_with(labels).await;
    let body = crate::support::without_step_keys(&page(&state, "/0003/Mit/chunk/1").await);
    assert!(
        body.contains(r#"href="/0003/Mit/chunk/0" title="Zurück" aria-label="Zurück">←</a>"#),
        "{body}"
    );
    let body = crate::support::without_step_keys(&page(&state, "/0003/Mit/chunk/0").await);
    assert!(body.contains(r#"title="Weiter" aria-label="Weiter">→</a>"#), "{body}");
}

#[tokio::test]
async fn the_arrow_keys_follow_the_prev_and_next_links() {
    let (_assets, state) = fixture().await;
    let body = page(&state, "/0003/Mit/chunk/1").await;
    let prev = link_to(&body, "/0003/Mit/chunk/0");
    assert!(prev.contains("data-on:keydown__window="), "{prev}");
    assert!(prev.contains("ArrowLeft"), "{prev}");
    let body = page(&state, "/0003/Mit/chunk/0").await;
    let next = link_to(&body, "/0003/Mit/chunk/1");
    assert!(next.contains("data-on:keydown__window="), "{next}");
    assert!(next.contains("ArrowRight"), "{next}");
}

#[tokio::test]
async fn no_arrow_key_steps_past_the_first_or_last_unit() {
    let (_assets, state) = fixture().await;
    let body = page(&state, "/0003/Mit/chunk/0").await;
    assert!(!body.contains("ArrowLeft"), "{body}");
    let body = page(&state, "/0003/Mit/chunk/1").await;
    assert!(!body.contains("ArrowRight"), "{body}");
}

#[tokio::test]
async fn a_hidden_unit_nav_binds_no_arrow_key() {
    let (_assets, state) = fixture().await;
    let body = page(&state, "/0003/Ohne/chunk/0").await;
    assert!(!body.contains("keydown"), "{body}");
}

/// The opening tag of the `<a>` whose `href` is `href`.
fn link_to<'a>(body: &'a str, href: &str) -> &'a str {
    let at = body
        .find(&format!(r#"href="{href}""#))
        .unwrap_or_else(|| panic!("no link to {href}: {body}"));
    let start = body[..at].rfind("<a").expect("link start");
    let end = at + body[at..].find('>').expect("link end");
    &body[start..=end]
}
