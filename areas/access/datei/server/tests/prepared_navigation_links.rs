//! A navigation table whose cells paint nodes on a page with entity and
//! reference links is read from the rows prepared at rebuild, with the
//! markup the live paint gives.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::registers::{self, Register};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build::prefix::TABLE_CLASS;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const UNITS: usize = 2;
const NODE: &str = r#"[{"type":"node"}]"#;
const LINK_NODE: &str = r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"node"}]}]"#;
const REFERENCE_ROWS: &str = r##"[{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"content"}}]"##;

fn letter(n: usize) -> String {
    format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p xml:id="p{n}">Hello <persName xml:id="m{n}" ref="#FOLLEN">Follen</persName></p><note xml:id="n{n}">see <ptr xml:id="r{n}" target="#p{n}"/></note></body></text></TEI>"##
    )
}

const PERSONS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPerson>
  <person xml:id="FOLLEN"><persName>Follen</persName></person>
</listPerson></body></text></TEI>"##;

fn table(name: &str, element: &str, cells: &[&str]) -> DtTableDef {
    DtTableDef {
        name: name.into(),
        containment_path: None,
        file_ids_json: DtFileSelection::All.to_json(),
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows: vec![DtRowDef {
            name: element.into(),
            picker_element: element.into(),
            filter_json: None,
            condition: "true".into(),
            style_json: None,
            level: None,
            cells: cells
                .iter()
                .map(|value| DtCellDef {
                    condition: "true".into(),
                    value_json: Some((*value).into()),
                    style_json: None,
                })
                .collect(),
        }],
    }
}

struct Bundles {
    _work: TempDir,
    unprepared: TempDir,
    prepared: TempDir,
}

/// The letters view `Briefe` links its `persName` elements; its table
/// `paragraphs` paints a link-wrapped node and a node per paragraph. With
/// `with_reference_table` the view also links its `ptr` elements and has a
/// table `notes` painting a node per note, whose reference decides on the
/// page.
fn bundles(with_reference_table: bool) -> Bundles {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let (letters, persons) = db
        .with_lifecycle_tx(|tx| {
            Ok((
                datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "Briefe", "Briefe")?,
                datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "Personen", "Personen")?,
            ))
        })
        .expect("views");
    let register = |db: &mut IrDb, path: &str, tei: &str| {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, tei, &ConflictMap::default()).expect("load");
        sf
    };
    for i in 0..UNITS {
        let sf = register(&mut db, &format!("letters/{i}.xml"), &letter(i));
        db.bind_view_file(letters, sf, ViewFileKind::Tei, i as i32).expect("bind");
    }
    let sf = register(&mut db, "reg/persons.xml", PERSONS);
    db.bind_view_file(persons, sf, ViewFileKind::Tei, 0).expect("bind");
    for view in [letters, persons] {
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
    }
    db.with_lifecycle_tx(|tx| {
        support::seed_default_with_main_text_slot(tx.conn(), persons)?;
        support::seed_default_with_main_text_slot(tx.conn(), letters)?;
        view_config::set::<String>(tx, letters, &ViewConfigKey::LinksEntities, &r#"["persName"]"#.into())?;
        if with_reference_table {
            view_config::set::<String>(tx, letters, &ViewConfigKey::LinksReferences, &REFERENCE_ROWS.into())?;
        }
        registers::write(
            tx.conn(),
            &[Register {
                file: "reg/persons.xml".into(),
                view: "Personen".into(),
                copies: Vec::new(),
            }],
        )?;
        let mut defs = vec![("paragraphs", table("paragraphs", "p", &[LINK_NODE, NODE]))];
        if with_reference_table {
            defs.push(("notes", table("notes", "note", &[NODE])));
        }
        for (name, def) in &defs {
            let id = dt_tables::create_table(tx.conn(), letters, name)?;
            dt_tables::save_definition(tx.conn(), id, def)?;
            let slot = page_setup::create_slot(
                tx.conn(),
                letters,
                name,
                SlotKind::Table,
                page_setup::SlotFlags::default(),
                "",
                None,
            )?;
            page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(id))?;
            let item = page_setup::insert_item_in_row(tx.conn(), letters, 0, page_setup::InsertPosition::Right)?;
            page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
            if *name == "paragraphs" {
                view_config::set::<String>(tx, letters, &ViewConfigKey::PanelTable, &"paragraphs".into())?;
            }
        }
        Ok(())
    })
    .expect("config");
    db.rebuild_after_pointer_config_change().expect("resolve");
    db.close().expect("close");
    let shortcode = support::shortcode("0002");
    let views = ["Briefe", "Personen"];
    let unprepared = support::publish(work.path(), &shortcode, &views);

    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("reopen");
    support::mark_published(&mut db, &shortcode, &views);
    datei_store_build::viewer::nav_prepare::prepare(&mut db).expect("prepare");
    db.close().expect("close");
    let prepared = support::publish(work.path(), &shortcode, &views);
    Bundles { _work: work, unprepared, prepared }
}

async fn state(assets: &TempDir) -> Arc<ServeState> {
    let config = HashMap::from([(support::shortcode("0002"), "Linked".into())]);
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
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    let body = String::from_utf8_lossy(&body).to_string();
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// Every table of the page, in page order.
fn tables(html: &str) -> String {
    let open = format!(r#"<div class="{TABLE_CLASS} "#);
    let mut out = String::new();
    let mut rest = html;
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

/// The navigation panel of the page, whose table paints into an id set of
/// its own: a table of the grid shares its ids with the text, which this
/// test deletes.
fn panel(html: &str) -> String {
    let from = html.find(r#"<details class="toc-panel">"#).expect("panel");
    let panel = &html[from..];
    panel[..panel.find("</details>").expect("panel end")].to_string()
}

fn uris() -> Vec<String> {
    (0..UNITS)
        .flat_map(|i| {
            [
                format!("/0002/Briefe/chunk/{i}"),
                format!("/0002/Briefe/chunk/{i}?hide=nothing&panel=toc"),
            ]
        })
        .collect()
}

fn prepared_flags(assets: &TempDir) -> Vec<(String, bool)> {
    let db = assets.path().join("0002.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    let mut stmt = conn
        .prepare("SELECT name, reference_bound FROM nav_prepared_tables ORDER BY name")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[tokio::test]
async fn prepared_rows_with_nodes_paint_what_the_live_paint_paints() {
    let b = bundles(true);
    let live = state(&b.unprepared).await;
    let prepared = state(&b.prepared).await;
    // A node whose reference the page decides stays live.
    assert_eq!(
        prepared_flags(&b.prepared),
        vec![("notes".to_string(), true), ("paragraphs".to_string(), false)]
    );
    for uri in uris() {
        let want = tables(&page(&live, &uri).await);
        assert!(
            want.contains(r#"<a class="datei-link-entity" href="/0002/Personen?at="#),
            "{want}"
        );
        assert!(want.contains(&format!("{TABLE_CLASS}-notes")), "{want}");
        assert_eq!(tables(&page(&prepared, &uri).await), want, "{uri}");
    }
}

#[tokio::test]
async fn the_request_path_does_not_read_the_source_for_linked_nodes() {
    let b = bundles(false);
    let live = state(&b.unprepared).await;
    let mut want = Vec::new();
    for uri in uris() {
        want.push(panel(&page(&live, &uri).await));
    }
    let db = b.prepared.path().join("0002.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = OFF; DELETE FROM nodes;").unwrap();
    drop(conn);
    let prepared = state(&b.prepared).await;
    for (uri, want) in uris().iter().zip(&want) {
        let got = panel(&page(&prepared, uri).await);
        assert!(got.contains("datei-link-entity"), "{uri}: {got}");
        assert_eq!(&got, want, "{uri}");
    }
}
