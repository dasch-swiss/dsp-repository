//! Addressing a driven view's unit by its declared window id (`?w=`).
//!
//! A window id is the address a TOC entry links to: it survives a
//! regenerated driving file that inserts or reorders windows around it,
//! which a position does not. `?at=` keeps meaning a durable *node* id
//! and is untouched.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, IrDb};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

/// A driving file declaring the given windows, each with one row.
fn driving_file(windows: &[(&str, &str)]) -> String {
    let groups: String = windows
        .iter()
        .map(|(id, label)| {
            format!(
                r##"    <linkGrp type="alignment" xml:id="{id}" n="{label}" domains="#w1">
      <link xml:id="{id}.1" target="a.xml#{id}.1"/>
    </linkGrp>
"##
            )
        })
        .collect();
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader><fileDesc>
    <titleStmt><title>Fixture</title></titleStmt>
    <sourceDesc><listWit><witness xml:id="w1"><abbr>W1</abbr></witness></listWit></sourceDesc>
  </fileDesc></teiHeader>
  <text><body><p>n/a</p></body></text>
  <standOff>
    <seg><anchor xml:id="nil"/></seg>
{groups}  </standOff>
</TEI>"##
    )
}

/// A published project holding one `file_driven` view whose windows come
/// from a real driving-file load, so the render path sees what it sees
/// in production.
fn seed_driven(windows: &[(&str, &str)]) -> (TempDir, String) {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("0001");
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");

    let slug = db
        .with_lifecycle_tx(|tx| {
            let view = ir_db::ensure_view_in_conn(tx.conn(), "driven")?;
            view_config::set(
                tx,
                view,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            datei_store_build::ir::driving_file::load(tx.conn(), view, "fixture.xml", &driving_file(windows))?;
            datei_store_build::ir::page_setup::seed_default(tx.conn(), view)?;
            // The slug is synthesised from the rowid, not the label —
            // the URL uses it, so read it back rather than guess.
            let slug: String = tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?", [view.0], |r| r.get(0))?;
            Ok(slug)
        })
        .expect("seed view");
    support::mark_all_published(&mut db, &support::shortcode("0001"));
    db.close().expect("close");
    (assets, slug)
}

fn labels() -> HashMap<datei_ports::Shortcode, String> {
    HashMap::from([(support::shortcode("0001"), "Bibles".into())])
}

async fn get(assets: &TempDir, uri: &str) -> (StatusCode, String) {
    let state = crate::support::state(assets.path(), labels(), Default::default())
        .await
        .expect("state");
    let app = crate::support::mount(Arc::new(state));
    let resp = app
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

const WINDOWS: &[(&str, &str)] = &[("GEN.1", "Génesis 1"), ("GEN.2", "Génesis 2"), ("EXO.1", "Éxodo 1")];

#[tokio::test]
async fn a_window_id_renders_the_unit_that_position_renders() {
    let (assets, slug) = seed_driven(WINDOWS);
    let (by_id, id_body) = get(&assets, &format!("/0001/{slug}?w=EXO.1")).await;
    let (by_pos, pos_body) = get(&assets, &format!("/0001/{slug}/chunk/2")).await;

    assert_eq!(by_id, StatusCode::OK);
    assert_eq!(by_pos, StatusCode::OK);
    assert_eq!(id_body, pos_body, "the id and the position it resolves to render the same unit");
}

#[tokio::test]
async fn the_first_window_is_addressable_by_id() {
    let (assets, slug) = seed_driven(WINDOWS);
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Génesis 1"), "the unit's own label renders");
}

#[tokio::test]
async fn an_unknown_window_id_is_a_404() {
    let (assets, slug) = seed_driven(WINDOWS);
    let (status, _) = get(&assets, &format!("/0001/{slug}?w=NOPE.1")).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a window the view does not declare is an error, not a near miss"
    );
}

/// The property the whole address exists for: regenerate the driving
/// file so positions shift, and the id still names the same window.
#[tokio::test]
async fn an_id_survives_windows_being_inserted_before_it() {
    let (before, before_slug) = seed_driven(WINDOWS);
    let (_, body_before) = get(&before, &format!("/0001/{before_slug}?w=EXO.1")).await;

    // Same windows, with two inserted ahead of EXO.1 — its position
    // moves from 2 to 4.
    let (after, after_slug) = seed_driven(&[
        ("GEN.1", "Génesis 1"),
        ("GEN.1a", "Génesis 1a"),
        ("GEN.2", "Génesis 2"),
        ("GEN.2a", "Génesis 2a"),
        ("EXO.1", "Éxodo 1"),
    ]);
    let (status, body_after) = get(&after, &format!("/0001/{after_slug}?w=EXO.1")).await;

    assert_eq!(status, StatusCode::OK);
    // The same window either side of the shift. Compared by the unit's
    // own title rather than the whole page: the surrounding nav
    // legitimately differs once the view has five windows instead of
    // three (a different Prev target).
    assert!(body_before.contains("<title>Éxodo 1</title>"));
    assert!(
        body_after.contains("<title>Éxodo 1</title>"),
        "the id resolves to the same window either side of the shift"
    );
    let (_, moved) = get(&after, &format!("/0001/{after_slug}/chunk/2")).await;
    assert!(
        !moved.contains("<title>Éxodo 1</title>"),
        "while position 2 now holds a different window"
    );
}

#[tokio::test]
async fn an_empty_w_falls_through_to_the_position() {
    let (assets, slug) = seed_driven(WINDOWS);
    let (status, body) = get(&assets, &format!("/0001/{slug}/chunk/1?w=")).await;
    let (_, at_one) = get(&assets, &format!("/0001/{slug}/chunk/1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, at_one, "an empty parameter addresses nothing");
}

/// `?w=` names the unit, so it beats the position it arrives with.
#[tokio::test]
async fn a_window_id_beats_the_position_in_the_path() {
    let (assets, slug) = seed_driven(WINDOWS);
    let (status, body) = get(&assets, &format!("/0001/{slug}/chunk/0?w=EXO.1")).await;
    let (_, exo) = get(&assets, &format!("/0001/{slug}?w=EXO.1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, exo);
}

/// `?at=` keeps its own behaviour: an id this view cannot resolve
/// leaves the requested position alone rather than sending the reader
/// to the top. It is the half of the URL that still means something
/// after a re-chunk, so a miss is a near miss — unlike `?w=`, which
/// names the unit itself and 404s.
#[tokio::test]
async fn an_unresolvable_at_keeps_the_requested_position() {
    let (assets, slug) = seed_driven(WINDOWS);
    let (status, with_bad_at) = get(&assets, &format!("/0001/{slug}/chunk/1?at=no-such-id")).await;
    let (_, plain) = get(&assets, &format!("/0001/{slug}/chunk/1")).await;

    assert_eq!(status, StatusCode::OK, "an unresolvable id never 404s the page");
    assert_eq!(
        with_bad_at, plain,
        "the position the request arrived with survives the failed lookup"
    );
}

/// The arrows and the TOC agree on how a unit is addressed. A view
/// paged by declared ids is navigated by them throughout — otherwise
/// following Prev/Next silently drops the reader onto the positional
/// scheme the TOC exists to avoid.
#[tokio::test]
async fn prev_and_next_address_by_window_id() {
    let (assets, slug) = seed_driven(WINDOWS);
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.2")).await;

    let nav = &body[body.find(r#"<nav class="chunknav">"#).expect("nav")..];
    let nav = &nav[..nav.find("</nav>").expect("nav end")];
    assert!(
        nav.contains(&format!("/0001/{slug}?w=GEN.1")),
        "Prev names the window before it: {nav}"
    );
    assert!(
        nav.contains(&format!("/0001/{slug}?w=EXO.1")),
        "Next names the window after it: {nav}"
    );
    assert!(!nav.contains("/chunk/"), "and neither falls back to a position: {nav}");
}

/// Following the arrow lands on the unit the TOC links to under the
/// same id — the two navigations cannot disagree.
#[tokio::test]
async fn the_arrow_and_the_toc_entry_reach_the_same_unit() {
    let (assets, slug) = seed_driven(WINDOWS);
    let (_, from_arrow) = get(&assets, &format!("/0001/{slug}?w=GEN.2")).await;
    let nav = &from_arrow[from_arrow.find(r#"<nav class="chunknav">"#).expect("nav")..];
    assert!(nav.contains(&format!("/0001/{slug}?w=EXO.1")));

    let (status, landed) = get(&assets, &format!("/0001/{slug}?w=EXO.1")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(landed.contains("<title>Éxodo 1</title>"));
}
