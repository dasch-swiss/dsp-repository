//! A manuscript witness shown as a `file_based` view split per `<pb>`,
//! with a table of its folios: one link per chunk, placed in columns 1-3
//! beside the text and spanning its rows, hideable as "Seiten".
//!
//! The view is configured through the functions a writable handle
//! calls, then read through the viewer and through the public presenter.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::page_setup::{self, BorderDirection, InsertPosition};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use datei_web::viewer::{render_html_for_chunk_with_variants, HighlightSpec, RequestParams};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const WITNESS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb xml:id="p1r" n="1r"/><l>Gahmuret der helt</l><l>sin leben was geltet</l>
<pb xml:id="p1v" n="1v"/><l>Herzeloyde sprach</l><l>do was der tac</l>
<pb xml:id="p2r" n="2r"/><l>Parzival der knabe</l><l>wuchs in der wilde</l>
<pb xml:id="p2v" n="2v"/><l>Gurnemanz der alte</l><l>lerte in ritters site</l>
</body></text></TEI>"#;

const FOLIOS: [&str; 4] = ["1r", "1v", "2r", "2v"];
const FOLIO_IDS: [&str; 4] = ["p1r", "p1v", "p2r", "p2v"];

const TOC_CELL: &str =
    r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"attribute_ref","attribute":"n"}]}]"#;

const TOC_PLACED: &str =
    r#"<div class="datei-grid-cell datei-grid-cell-r1-c1" style="grid-row: 1 / span 2; grid-column: 1 / span 3">"#;
const TEXT_PLACED: &str =
    r#"<div class="datei-grid-cell datei-grid-cell-r1-c4" style="grid-row: 1 / span 2; grid-column: 4 / span 9">"#;

struct Fixture {
    assets: TempDir,
    db: IrDb,
    view: ViewId,
    /// The durable ids of the four `<pb>`, URL-encoded.
    pb_ids: Vec<String>,
}

/// Row 0 holds the `seiten` table (columns 1-3, hideable, "Seiten") and
/// the `text` slot (columns 4-12); both cover rows 0 and 1.
fn fixture() -> Fixture {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("0001");
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");
    let view = db
        .with_lifecycle_tx(|tx| {
            datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "witness", "Witness")
        })
        .expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w.xml").unwrap(),
            "w.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, WITNESS, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"split".into())?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )?;
        let conn = tx.conn();
        page_setup::seed_default(conn, view)?;
        // Two rows, each split into the text (right) and a narrow left cell.
        page_setup::add_row_below(conn, view, 0)?;
        for row in [0, 1] {
            page_setup::insert_item_in_row(conn, view, row, InsertPosition::Left)?;
        }
        // Items in grid order: toc, text (row 0); two empty items (row 1).
        let items = page_setup::list_grid_items(conn, view)?;
        for row in [0, 1] {
            let text = items.iter().find(|i| i.row_index == row && i.col_start > 0);
            for _ in 0..3 {
                page_setup::shift_item_border(conn, text.expect("text").id, BorderDirection::Left)?;
            }
        }
        let items = page_setup::list_grid_items(conn, view)?;
        let (toc_item, text_item) = (items[0].id, items[1].id);

        let text = page_setup::create_slot(
            conn,
            view,
            "text",
            SlotKind::Text,
            page_setup::SlotFlags::default(),
            "body",
            None,
        )?;
        page_setup::bind_item_to_slot(conn, text_item, Some(text))?;

        let table = dt_tables::create_table(conn, view, "seiten")?;
        dt_tables::save_definition(
            conn,
            table,
            &DtTableDef {
                name: "seiten".into(),
                containment_path: None,
                file_ids_json: DtFileSelection::All.to_json(),
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: None,
                rows: vec![DtRowDef {
                    name: "folio".into(),
                    picker_element: "pb".into(),
                    filter_json: None,
                    condition: "true".into(),
                    style_json: None,
                    level: None,
                    cells: vec![DtCellDef {
                        condition: "true".into(),
                        value_json: Some(TOC_CELL.into()),
                        style_json: None,
                    }],
                }],
            },
        )?;
        let slot = page_setup::create_slot(
            conn,
            view,
            "seiten",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "",
            None,
        )?;
        page_setup::set_slot_kind(conn, slot, SlotKind::Table, Some(table))?;
        page_setup::bind_item_to_slot(conn, toc_item, Some(slot))?;
        page_setup::set_item_hideable(conn, view, toc_item, true, "Seiten")?;
        page_setup::set_row_span(conn, view, toc_item, 2)?;
        page_setup::set_row_span(conn, view, text_item, 2)?;
        Ok::<_, IrError>(())
    })
    .expect("configure");
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("identity");
    let pb_ids = db
        .with_lifecycle_tx(|tx| {
            FOLIO_IDS
                .iter()
                .map(|xml_id| {
                    let id: String =
                        tx.conn()
                            .query_row("SELECT durable_id FROM nodes WHERE xml_id = ?1", [xml_id], |r| r.get(0))?;
                    Ok::<_, IrError>(urlencoding::encode(&id).into_owned())
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .expect("durable ids");
    support::mark_all_published(&mut db, &support::shortcode("0001"));
    Fixture { assets, db, view, pb_ids }
}

fn render(f: &mut Fixture, chunk: usize, hide_slot: Option<&str>) -> String {
    let query: HashMap<String, String> = hide_slot
        .map(|v| ("hide-slot".to_string(), v.to_string()))
        .into_iter()
        .collect();
    let params = RequestParams::from_query_map(&query);
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        render_html_for_chunk_with_variants(
            &datei_web::ReadHandle::new(tx.conn()),
            view,
            chunk,
            &[],
            &HighlightSpec::default(),
            &params,
        )
    })
    .expect("render")
}

fn cells(html: &str) -> Vec<&str> {
    html.match_indices(r#"<div class="datei-grid-cell "#)
        .map(|(at, _)| {
            let end = html[at..].find('>').unwrap();
            &html[at..at + end + 1]
        })
        .collect()
}

/// Every `datei-link` element in the page, whole.
fn links(html: &str) -> Vec<&str> {
    html.match_indices("<datei-link")
        .map(|(at, _)| {
            let end = html[at..].find("</datei-link>").unwrap() + "</datei-link>".len();
            &html[at..at + end]
        })
        .collect()
}

/// The folio links the table paints on `chunk`; `suffix` is what a unit
/// link carries between the id and its fragment.
fn expected_links(pb_ids: &[String], chunk: usize, suffix: &str) -> Vec<String> {
    FOLIOS
        .iter()
        .zip(pb_ids)
        .enumerate()
        .map(|(k, (folio, id))| {
            let href = format!(r#"<a href="?at={id}{suffix}""#);
            if k == chunk {
                format!(r#"<datei-link class="datei-link-current">{href} aria-current="page">{folio}</a></datei-link>"#)
            } else {
                format!("<datei-link>{href}>{folio}</a></datei-link>")
            }
        })
        .collect()
}

#[test]
fn the_table_lists_every_chunk_by_folio_and_marks_the_current_one() {
    let mut f = fixture();
    for chunk in 0..FOLIOS.len() {
        let html = render(&mut f, chunk, None);
        assert_eq!(links(&html), expected_links(&f.pb_ids, chunk, ""), "chunk {chunk}");
    }
}

#[test]
fn the_table_cell_spans_columns_one_to_three_and_the_text_the_rest_over_both_rows() {
    let mut f = fixture();
    let html = render(&mut f, 1, None);
    assert_eq!(cells(&html), [TOC_PLACED, TEXT_PLACED]);
    assert!(html.starts_with(r#"<div class="datei-grid">"#));
}

#[test]
fn hiding_seiten_leaves_the_text_cell_and_marks_the_grid() {
    let mut f = fixture();
    let html = render(&mut f, 1, Some("seiten"));
    assert_eq!(cells(&html), [TEXT_PLACED]);
    assert!(html.starts_with(r#"<div class="datei-grid" data-hidden-slots="seiten">"#));
}

async fn get(assets: &TempDir, uri: &str) -> (StatusCode, String) {
    let labels = HashMap::from([(support::shortcode("0001"), "Manuscripts".into())]);
    let state = crate::support::state(assets.path(), labels, Default::default())
        .await
        .expect("state");
    let app = crate::support::mount(Arc::new(state));
    let resp = app
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

fn nav(body: &str) -> &str {
    let nav = &body[body.find(r#"<nav class="chunknav">"#).expect("nav")..];
    &nav[..nav.find("</nav>").expect("nav end") + "</nav>".len()]
}

#[tokio::test]
async fn the_presenter_shows_the_table_and_a_pressed_seiten_button() {
    let f = fixture();
    let Fixture { assets, db, pb_ids, .. } = f;
    db.close().expect("close");
    let (status, body) = get(&assets, "/0001/witness/chunk/1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(links(&body), expected_links(&pb_ids, 1, ""));
    assert_eq!(cells(&body), [TOC_PLACED, TEXT_PLACED]);
    assert_eq!(
        nav(&body),
        concat!(
            r#"<nav class="chunknav"><div class="nav-show">"#,
            r#"<form class="slot-toggles" id="slot-toggles" method="get" action="/0001/witness/chunk/1">"#,
            r#"<button class="slot-toggle" type="submit" name="hide-slot" value="seiten" aria-pressed="true">Seiten</button>"#,
            r#"</form></div><div class="nav-units">"#,
            r#"<a class="navlink" href="/0001/witness/chunk/0" title="Previous" aria-keyshortcuts="ArrowLeft" aria-label="Previous">←</a>"#,
            r#"<span class="navpos">Chunk 2</span>"#,
            r#"<a class="navlink" href="/0001/witness/chunk/2" title="Next" aria-keyshortcuts="ArrowRight" aria-label="Next">→</a>"#,
            r#"</div><div class="nav-choices"></div><div class="nav-info"></div></nav>"#,
        )
    );
}

#[tokio::test]
async fn the_presenter_with_seiten_hidden_drops_the_table_and_its_button_shows_it_again() {
    let f = fixture();
    let Fixture { assets, db, .. } = f;
    db.close().expect("close");
    let (status, body) = get(&assets, "/0001/witness/chunk/1?hide-slot=seiten").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cells(&body), [TEXT_PLACED]);
    assert!(body.contains(r#"<div class="datei-grid" data-hidden-slots="seiten">"#));
    assert_eq!(
        nav(&body),
        concat!(
            r#"<nav class="chunknav"><div class="nav-show">"#,
            r#"<form class="slot-toggles" id="slot-toggles" method="get" action="/0001/witness/chunk/1">"#,
            r#"<button class="slot-toggle" type="submit" aria-pressed="false">Seiten</button>"#,
            r#"</form></div><div class="nav-units">"#,
            r#"<a class="navlink" href="/0001/witness/chunk/0?hide-slot=seiten" title="Previous" aria-keyshortcuts="ArrowLeft" aria-label="Previous">←</a>"#,
            r#"<span class="navpos">Chunk 2</span>"#,
            r#"<a class="navlink" href="/0001/witness/chunk/2?hide-slot=seiten" title="Next" aria-keyshortcuts="ArrowRight" aria-label="Next">→</a>"#,
            r#"</div><div class="nav-choices"></div><div class="nav-info"></div></nav>"#,
        )
    );
}
