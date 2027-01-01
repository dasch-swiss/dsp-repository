//! A view's start-edge panel filled from one of its tables
//! (`panel.table`, `panel.label`, `panel.filter_label`).

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::config::realisation::Realisation;
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

fn letter(n: usize) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>letter {n}</p></body></text></TEI>"#)
}

/// A table listing every `<p>` of the view as a unit link.
fn register() -> DtTableDef {
    DtTableDef {
        name: "register".into(),
        containment_path: None,
        file_ids_json: DtFileSelection::All.to_json(),
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows: vec![DtRowDef {
            name: "p".into(),
            picker_element: "p".into(),
            filter_json: None,
            condition: "true".into(),
            style_json: None,
            level: None,
            cells: vec![DtCellDef {
                condition: "true".into(),
                value_json: Some(
                    r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"text","value":"go"}]}]"#.into(),
                ),
                style_json: None,
            }],
        }],
    }
}

/// A table listing every `<p>` of the view as a unit link texted by the
/// paragraph.
fn named() -> DtTableDef {
    let mut def = register();
    def.name = "named".into();
    def.rows[0].cells[0].value_json =
        Some(r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"node"}]}]"#.into());
    def
}

fn empty_table(name: &str) -> DtTableDef {
    DtTableDef { rows: Vec::new(), name: name.into(), ..register() }
}

/// The edition `0003` with three letters, one per unit, and these views:
/// `Tafel` (a finder and `panel.table`, labelled "Verzeichnis", the table
/// also in a grid slot), `Nur` (`panel.table`, no label, no finder),
/// `Fehlt` (`panel.table` naming no table), `leer` (a table with no rows),
/// `Namen` (`panel.table` texted by the paragraphs, with a fast filter).
async fn fixture() -> (TempDir, Arc<ServeState>) {
    fixture_with(&[]).await
}

/// [`fixture`], with the project declaring `realisations`.
async fn fixture_with(realisations: &[Realisation]) -> (TempDir, Arc<ServeState>) {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let mut files = Vec::new();
    for i in 0..3 {
        let path = format!("letters/{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &letter(i), &ConflictMap::default()).expect("load");
        files.push(sf);
    }
    for (name, finder, table, label) in [
        ("Tafel", true, Some("register"), Some("Verzeichnis")),
        ("Nur", false, Some("register"), None),
        ("Fehlt", false, Some("nirgends"), None),
        ("leer", false, Some("leer"), None),
        ("Namen", false, Some("named"), None),
    ] {
        let view = db
            .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), name, name))
            .expect("view");
        for (i, file) in files.iter().enumerate() {
            db.bind_view_file(view, *file, ViewFileKind::Tei, i as i32).expect("bind");
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        db.with_lifecycle_tx(|tx| {
            support::seed_default_with_main_text_slot(tx.conn(), view)?;
            for def in [register(), named(), empty_table("leer")] {
                let id = dt_tables::create_table(tx.conn(), view, &def.name)?;
                dt_tables::save_definition(tx.conn(), id, &def)?;
            }
            if name == "Tafel" {
                // The same table also fills a grid slot.
                let id = dt_tables::resolve_table_by_name(tx.conn(), view, Some("register"))?;
                let slot = page_setup::create_slot(
                    tx.conn(),
                    view,
                    "grid-table",
                    SlotKind::Table,
                    page_setup::SlotFlags::default(),
                    "",
                    None,
                )?;
                page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, id)?;
                let item = page_setup::insert_item_in_row(tx.conn(), view, 0, page_setup::InsertPosition::Right)?;
                page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
            }
            if finder {
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderLabel, &"Finden".into())?;
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderPageSize, &"5".into())?;
            }
            if let Some(table) = table {
                view_config::set::<String>(tx, view, &ViewConfigKey::PanelTable, &table.into())?;
            }
            if let Some(label) = label {
                view_config::set::<String>(tx, view, &ViewConfigKey::PanelLabel, &label.into())?;
            }
            if !realisations.is_empty() {
                IrDb::set_realisations_in_conn(tx.conn(), realisations)?;
            }
            if name == "Namen" {
                view_config::set::<String>(tx, view, &ViewConfigKey::PanelFilterLabel, &"Namen filtern".into())?;
            }
            Ok(())
        })
        .expect("config");
    }
    db.close().expect("close");
    let assets = support::publish(
        work.path(),
        &support::shortcode("0003"),
        &["Tafel", "Nur", "Fehlt", "leer", "Namen"],
    );
    let config = HashMap::from([(support::shortcode("0003"), "Panel".into())]);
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

/// The `details.toc-panel` of a page, to its end.
fn toc_panel(html: &str) -> &str {
    let from = html.find(r#"<details class="toc-panel">"#).expect("panel");
    let panel = &html[from..];
    &panel[..panel.find("</details>").expect("end")]
}

/// The tabs of a page's drawer as (href, label, shown).
fn tabs(html: &str) -> Vec<(String, String, bool)> {
    let Some(start) = html.find(r#"<nav class="panel-tabs">"#) else {
        return Vec::new();
    };
    let nav = &html[start..];
    let nav = &nav[..nav.find("</nav>").expect("nav end")];
    nav.split("<a ")
        .skip(1)
        .map(|a| {
            let href = a.split(r#"href=""#).nth(1).unwrap().split('"').next().unwrap();
            let label = a[a.find('>').unwrap() + 1..a.find("</a>").unwrap()].to_string();
            (href.to_string(), label, a.contains(r#"aria-current="true""#))
        })
        .collect()
}

#[tokio::test]
async fn the_table_fills_the_panel_outside_the_edition_with_its_current_row_marked() {
    let (_assets, state) = fixture().await;
    let html = page(&state, "/0003/Nur/chunk/1").await;
    let panel = toc_panel(&html);
    assert!(panel.contains("<summary>register</summary>"), "{panel}");
    assert_eq!(panel.matches("<a href=").count(), 3, "{panel}");
    assert_eq!(panel.matches(r#"aria-current="page""#).count(), 1, "{panel}");
    assert!(html.find("toc-panel").unwrap() < html.find(r#"class="edition""#).unwrap());
    let edition = &html[html.find(r#"class="edition""#).unwrap()..];
    assert!(edition.contains("letter"), "{edition}");
}

#[tokio::test]
async fn the_label_names_the_panel_and_its_tabs() {
    let (_assets, state) = fixture().await;
    let html = page(&state, "/0003/Tafel/chunk/0?panel=toc").await;
    assert!(toc_panel(&html).contains("<summary>Verzeichnis</summary>"));
    assert_eq!(
        tabs(&html),
        [
            ("/0003/Tafel/chunk/0?panel=toc".into(), "Verzeichnis".into(), true),
            ("/0003/Tafel/chunk/0?panel=finder".into(), "Finden".into(), false),
        ]
    );
    assert!(html.contains(
        r#"<a class="panel-handle" href="/0003/Tafel/chunk/0?panel=none" title="Close side panel" aria-label="Close side panel">"#
    ));
}

#[tokio::test]
async fn the_table_is_the_default_and_the_finder_is_chosen_by_panel_finder() {
    let (_assets, state) = fixture().await;
    // The one panel beside the text: the reading body opens with it.
    let panel = |html: &str| {
        let body = &html[html.find(r#"<div class="reading-body">"#).expect("reading body")..];
        let from = body.find("<details").expect("panel");
        body[from..].split_once('>').expect("tag").0.to_string()
    };
    let default = page(&state, "/0003/Tafel/chunk/0").await;
    assert!(
        panel(&default).starts_with(r#"<details class="toc-panel""#),
        "{}",
        panel(&default)
    );
    let finder = page(&state, "/0003/Tafel/chunk/0?panel=finder").await;
    assert!(panel(&finder).starts_with(r#"<details class="finder-panel""#));
    let toc = page(&state, "/0003/Tafel/chunk/0?panel=toc").await;
    assert!(panel(&toc).starts_with(r#"<details class="toc-panel""#));
    assert!(toc.contains("<summary>Verzeichnis</summary>"));
}

#[tokio::test]
async fn the_table_links_keep_the_panel_the_reader_chose() {
    let (_assets, state) = fixture().await;
    let html = page(&state, "/0003/Tafel/chunk/0?panel=toc").await;
    let panel = toc_panel(&html);
    let hrefs: Vec<&str> = panel
        .split(r#"<a href=""#)
        .skip(1)
        .map(|a| &a[..a.find('"').unwrap()])
        .collect();
    assert!(!hrefs.is_empty(), "{panel}");
    assert!(hrefs.iter().all(|href| href.contains("panel=toc")), "{hrefs:?}");
}

#[tokio::test]
async fn a_table_in_a_grid_slot_is_painted_beside_the_panel() {
    let (_assets, state) = fixture().await;
    let html = page(&state, "/0003/Tafel/chunk/0?panel=toc").await;
    let edition = &html[html.find(r#"class="edition""#).unwrap()..];
    assert!(edition.contains("<a href="), "{edition}");
}

#[tokio::test]
async fn a_table_that_cannot_be_painted_leaves_the_view_without_a_panel() {
    let (_assets, state) = fixture().await;
    for view in ["Fehlt", "leer"] {
        let html = page(&state, &format!("/0003/{view}/chunk/0")).await;
        let body = &html[html.find(r#"class="reading-body""#).expect("reading body")..];
        let edition = body.find(r#"class="edition""#).expect("edition");
        assert!(
            body[..edition].starts_with(r#"class="reading-body"><section class="reading-text""#)
                && body[..edition].matches('<').count() == 2,
            "{view}: the reading body opens with the reading text"
        );
        assert!(body[edition..].contains("letter"), "{view}");
    }
}

/// The texts of the links of a page's panel table, in order.
fn table_links(html: &str) -> Vec<String> {
    let panel = toc_panel(html);
    let table = &panel[panel.find(r#"<div class="panel-table" data-ignore>"#).expect("table")..];
    table
        .split("<a ")
        .skip(1)
        .map(|a| {
            let text = &a[a.find('>').unwrap() + 1..a.find("</a>").unwrap()];
            // The painted node's own markup around its text.
            let mut plain = String::new();
            let mut in_tag = false;
            for c in text.chars() {
                match c {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    c if !in_tag => plain.push(c),
                    _ => {}
                }
            }
            plain
        })
        .collect()
}

#[tokio::test]
async fn a_table_panel_has_no_fast_filter_unless_the_view_gives_it_one() {
    let (_assets, state) = fixture().await;
    let html = page(&state, "/0003/Nur/chunk/1?toc-q=x").await;
    assert!(!toc_panel(&html).contains("toc-filter"));
    let html = page(&state, "/0003/Namen/chunk/1").await;
    assert!(toc_panel(&html).contains(
        r#"<summary>named</summary><form class="toc-filter" method="get" action="/0003/Namen/chunk/1" role="search"><div class="toc-filter-field"><input id="toc-filter-q" type="search" name="toc-q" value="" aria-label="Namen filtern" placeholder="Namen filtern" autocomplete="off" aria-describedby="toc-filter-notice" "#
    ));
    assert_eq!(table_links(&html), ["letter 0", "letter 1", "letter 2"]);
}

#[tokio::test]
async fn a_term_keeps_the_table_rows_whose_text_it_prefixes() {
    let (_assets, state) = fixture().await;
    let html = page(&state, "/0003/Namen/chunk/0?toc-q=LETT%202").await;
    assert_eq!(table_links(&html), ["letter 2"]);
    let panel = toc_panel(&html);
    let table = &panel[panel.find(r#"<div class="panel-table" data-ignore>"#).unwrap()..];
    let hrefs: Vec<&str> = table
        .split(r#"<a href=""#)
        .skip(1)
        .map(|a| &a[..a.find('"').unwrap()])
        .collect();
    assert_eq!(hrefs.len(), 1, "{table}");
    assert!(hrefs[0].contains("toc-q=LETT%202"), "the entry link keeps the term: {hrefs:?}");
}

#[tokio::test]
async fn a_term_matching_no_table_row_says_so() {
    let (_assets, state) = fixture().await;
    let html = page(&state, "/0003/Namen/chunk/0?toc-q=etter").await;
    assert_eq!(table_links(&html), Vec::<String>::new());
    let panel = toc_panel(&html);
    assert!(
        panel.contains(r#"<div id="toc-filter-results"><p class="notice" id="toc-filter-notice">no match</p><div class="panel-table" data-ignore>"#),
        "{panel}"
    );
    assert!(
        panel.contains(
            r#"<a class="toc-filter-clear" href="/0003/Namen/chunk/0?focus=toc-filter-q" aria-label="Clear filter" "#
        ),
        "{panel}"
    );
}

/// The response to a fragment request: status, Datastar target, body.
async fn fragment(state: &Arc<ServeState>, uri: &str) -> (StatusCode, Option<String>, String) {
    let resp = crate::support::mount(state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let target = resp.headers().get("datastar-selector").map(|v| v.to_str().unwrap().to_string());
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, target, String::from_utf8_lossy(&body).to_string())
}

#[tokio::test]
async fn the_fragment_holds_the_table_rows_the_page_shows_for_the_term() {
    let (_assets, state) = fixture().await;
    let (status, target, body) = fragment(&state, "/0003/Namen/toc?n=0&toc-q=LETT%202").await;
    assert_eq!((status, target.as_deref()), (StatusCode::OK, Some("#toc-filter-results")));
    let html = page(&state, "/0003/Namen/chunk/0?toc-q=LETT%202").await;
    let panel = toc_panel(&html);
    let open = r#"<div id="toc-filter-results">"#;
    let region = &panel[panel.find(open).expect("region") + open.len()..panel.len() - "</div>".len()];
    assert_eq!(body, region);
    let wrapped = format!(r#"<details class="toc-panel">{body}</details>"#);
    assert_eq!(table_links(&wrapped), ["letter 2"]);
    assert!(body.contains("toc-q=LETT%202"), "the links carry the term: {body}");
    let (_, _, none) = fragment(&state, "/0003/Namen/toc?n=0&toc-q=etter").await;
    assert!(
        none.starts_with(
            r#"<p class="notice" id="toc-filter-notice">no match</p><div class="panel-table" data-ignore>"#
        ),
        "{none}"
    );
}

#[tokio::test]
async fn a_table_panel_without_a_fast_filter_has_no_fragment() {
    let (_assets, state) = fixture().await;
    let (status, _, _) = fragment(&state, "/0003/Nur/toc?n=0&toc-q=letter").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_panel_table_carries_the_level_stamp_in_the_drawer_and_served_alone() {
    let stamped = r#"<div class="panel-table" data-ignore data-datei-level-spelling="norm">"#;
    let (_assets, state) = fixture_with(&support::realisations(&[support::SPELLING_REALISATION])).await;
    let html = page(&state, "/0003/Namen/chunk/0").await;
    assert!(toc_panel(&html).contains(stamped), "drawer");
    let (_, _, alone) = fragment(&state, "/0003/Namen/toc?n=0&toc-q=letter").await;
    assert!(alone.contains(stamped), "{alone}");
}
