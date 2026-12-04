//! The presenter reads a navigation table's rows as prepared at rebuild
//! when the bundle holds them and paints them live otherwise, with the same
//! markup either way; the Configurator (dsp-incubator) preview always paints live.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build::prefix::TABLE_CLASS;
use datei_web::viewer::entity_links::EntityLinks;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const UNITS: usize = 3;
const LINK: &str = r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"node"}]}]"#;

fn letter(n: usize) -> String {
    format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><head>Head {n}</head><p>letter {n}</p></body></text></TEI>"#
    )
}

fn row(name: &str, element: &str, level: Option<i64>) -> DtRowDef {
    DtRowDef {
        name: name.into(),
        picker_element: element.into(),
        filter_json: None,
        condition: "true".into(),
        style_json: None,
        level,
        cells: vec![DtCellDef {
            condition: "true".into(),
            value_json: Some(LINK.into()),
            style_json: None,
        }],
    }
}

fn table(name: &str, restricted: bool, rows: Vec<DtRowDef>) -> DtTableDef {
    DtTableDef {
        name: name.into(),
        containment_path: None,
        file_ids_json: DtFileSelection::All.to_json(),
        restrict_to_current_chunk: restricted,
        condition: "true".into(),
        style_json: None,
        rows,
    }
}

/// The edition `0003` with three letters, one per unit, and the view
/// `Tafel`: a flat table and a table restricted to its unit in grid slots,
/// an outline table in the panel. The live project and the same project
/// with its navigation prepared are published as two bundles.
struct Bundles {
    _work: TempDir,
    unprepared: TempDir,
    prepared: TempDir,
}

fn bundles() -> Bundles {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let view = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "Tafel", "Tafel"))
        .expect("view");
    for i in 0..UNITS {
        let path = format!("letters/{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &letter(i), &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
    }
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| {
        support::seed_default_with_main_text_slot(tx.conn(), view)?;
        let defs = [
            ("register", table("register", false, vec![row("p", "p", None)])),
            ("local", table("local", true, vec![row("p", "p", None)])),
            (
                "outline",
                table("outline", false, vec![row("head", "head", Some(1)), row("p", "p", Some(2))]),
            ),
        ];
        for (name, def) in &defs {
            let id = dt_tables::create_table(tx.conn(), view, name)?;
            dt_tables::save_definition(tx.conn(), id, def)?;
            if *name == "outline" {
                continue;
            }
            let slot = page_setup::create_slot(
                tx.conn(),
                view,
                name,
                SlotKind::Table,
                page_setup::SlotFlags::default(),
                "",
                None,
            )?;
            page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(id))?;
            let item = page_setup::insert_item_in_row(tx.conn(), view, 0, page_setup::InsertPosition::Right)?;
            page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        }
        view_config::set::<String>(tx, view, &ViewConfigKey::PanelTable, &"outline".into())?;
        Ok(())
    })
    .expect("config");
    db.close().expect("close");
    let shortcode = support::shortcode("0003");
    let unprepared = support::publish(work.path(), &shortcode, &["Tafel"]);

    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("reopen");
    support::mark_published(&mut db, &shortcode, &["Tafel"]);
    let report = datei_store_build::viewer::nav_prepare::prepare(&mut db).expect("prepare");
    assert!(report.tables >= 3, "{report:?}");
    db.close().expect("close");
    let prepared = support::publish(work.path(), &shortcode, &["Tafel"]);
    Bundles { _work: work, unprepared, prepared }
}

async fn state(assets: &TempDir) -> Arc<ServeState> {
    let config = HashMap::from([(support::shortcode("0003"), "Prepared".into())]);
    Arc::new(
        crate::support::state(assets.path(), config, Default::default())
            .await
            .expect("state"),
    )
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

/// A page's navigation: the panel and every table, in page order.
fn navigation(html: &str) -> String {
    let mut out = String::new();
    let from = html.find(r#"<details class="toc-panel">"#).expect("panel");
    let panel = &html[from..];
    let panel_end = panel.find("</details>").expect("panel end");
    out.push_str(&panel[..panel_end]);
    let open = format!(r#"<div class="{TABLE_CLASS} "#);
    let mut rest = &panel[panel_end..];
    while let Some(at) = rest.find(&open) {
        rest = &rest[at..];
        let mut depth = 0usize;
        let mut end = rest.len();
        let mut i = 0;
        while i < rest.len() {
            if rest[i..].starts_with("<div") {
                depth += 1;
            } else if rest[i..].starts_with("</div>") {
                depth -= 1;
                if depth == 0 {
                    end = i + "</div>".len();
                    break;
                }
            }
            i += 1;
        }
        out.push_str(&rest[..end]);
        rest = &rest[end..];
    }
    out
}

fn uris() -> Vec<String> {
    (0..UNITS)
        .flat_map(|i| {
            [
                format!("/0003/Tafel/chunk/{i}?panel=toc"),
                format!("/0003/Tafel/chunk/{i}?panel=toc&hide=nothing"),
            ]
        })
        .collect()
}

#[tokio::test]
async fn prepared_rows_paint_what_the_live_paint_paints() {
    let b = bundles();
    let live = state(&b.unprepared).await;
    let prepared = state(&b.prepared).await;
    for uri in uris() {
        let want = navigation(&page(&live, &uri).await);
        assert!(want.contains(&format!("{TABLE_CLASS}-outline")), "{want}");
        assert!(want.contains(&format!("{TABLE_CLASS}-register")), "{want}");
        assert!(want.contains(&format!("{TABLE_CLASS}-local")), "{want}");
        assert_eq!(navigation(&page(&prepared, &uri).await), want, "{uri}");
    }
}

#[tokio::test]
async fn the_request_path_does_not_read_the_source() {
    let b = bundles();
    let live = state(&b.unprepared).await;
    let mut want = Vec::new();
    for uri in uris() {
        want.push(navigation(&page(&live, &uri).await));
    }
    let db = b.prepared.path().join("0003.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = OFF; DELETE FROM nodes;").unwrap();
    drop(conn);
    let prepared = state(&b.prepared).await;
    for (uri, want) in uris().iter().zip(&want) {
        assert_eq!(&navigation(&page(&prepared, uri).await), want, "{uri}");
    }
}

#[tokio::test]
async fn a_bundle_without_preparation_paints_the_navigation_live() {
    let b = bundles();
    let live = state(&b.unprepared).await;
    let db = b.unprepared.path().join("0003.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    let meta: i64 = conn
        .query_row("SELECT COUNT(*) FROM nav_prepared_meta", [], |r| r.get(0))
        .unwrap();
    assert_eq!(meta, 0);
    let html = page(&live, "/0003/Tafel/chunk/1?panel=toc").await;
    let nav = navigation(&html);
    // The outline's head and paragraph, the register's row, the local row.
    assert_eq!(nav.matches(r#"aria-current="page""#).count(), 4, "{nav}");
}

#[test]
fn only_the_presenter_reads_prepared_navigation() {
    assert!(EntityLinks::presenter("/0003", Default::default()).reads_prepared_navigation());
    assert!(!EntityLinks::preview("demo").reads_prepared_navigation());
    assert!(!EntityLinks::default().reads_prepared_navigation());
}
