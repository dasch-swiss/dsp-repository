//! Links into a `file_driven` view: an entity link to a register view and a
//! table's `unit_link` in such a view land with `?at=` on a node a window
//! holds, and on no other.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel};
use datei_store_build::ir::registers::{self, Register};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{driving_file, page_setup, search_index, IrDb, IrError, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_web::viewer::{render_preview_fragment, HighlightSpec, RequestParams};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const LETTER: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>
  <persName xml:id="m1" ref="#HELD">Held</persName>
  <persName xml:id="m2" ref="#LOOSE">Loose</persName>
</p></body></text></TEI>"##;

const PERSONS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPerson>
  <person xml:id="HELD"><persName>Held</persName></person>
  <person xml:id="LOOSE"><persName>Loose</persName></person>
</listPerson></body></text></TEI>"#;

/// One window, holding `HELD`.
const DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
  <titleStmt><title>D</title></titleStmt>
  <sourceDesc><listWit><witness xml:id="wA"/></listWit></sourceDesc>
</fileDesc></teiHeader><standOff>
  <linkGrp type="alignment" xml:id="w0" domains="#wA"><link xml:id="l0" target="persons.xml#HELD"/></linkGrp>
</standOff></TEI>"##;

/// A table listing every `<person>` as a unit link.
fn persons_table() -> DtTableDef {
    DtTableDef {
        name: "persons".into(),
        containment_path: None,
        file_ids_json: DtFileSelection::All.to_json(),
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows: vec![DtRowDef {
            name: "person".into(),
            picker_element: "person".into(),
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

struct Fixture {
    assets: TempDir,
    letters_slug: String,
    persons_slug: String,
    persons: ViewId,
    /// The durable ids of the persons a window holds and of the one no
    /// window holds, percent-encoded.
    held: String,
    loose: String,
}

fn load(db: &mut IrDb, path: &str, tei: &str) -> datei_store_build::ir::SourceFileId {
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(path).unwrap(),
            path,
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, tei, &ConflictMap::default()).expect("load");
    sf
}

/// The published edition `0001`: the file-based view `Briefe` over the
/// letter, linking its `persName`s, and the persons register's view
/// `Personen`, a `file_driven` view with [`DRIVING`] and a table slot.
async fn fixture() -> Fixture {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let letter = load(&mut db, "letter.xml", LETTER);
    let persons_file = load(&mut db, "persons.xml", PERSONS);

    let letters = db.ensure_view("Briefe").expect("view");
    db.bind_view_file(letters, letter, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), letters))
        .expect("page setup");
    db.rebuild_route_map(letters).expect("route map");
    db.materialise_layer_b_identity(letters).expect("layer b");
    // The index refuses a driven view without windows: it is built first.
    search_index::build(&mut db, |_| {}).expect("index");

    let persons = db.ensure_view("Personen").expect("view");
    db.bind_view_file(persons, persons_file, ViewFileKind::Tei, 0).expect("bind");
    let (letters_slug, persons_slug) = db
        .with_lifecycle_tx(|tx| {
            view_config::set::<String>(
                tx,
                persons,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            driving_file::load(tx.conn(), persons, "d.xml", DRIVING)?;
            page_setup::seed_default(tx.conn(), persons)?;
            let table = dt_tables::create_table(tx.conn(), persons, "persons")?;
            dt_tables::save_definition(tx.conn(), table, &persons_table())?;
            let slot = page_setup::create_slot(
                tx.conn(),
                persons,
                "liste",
                SlotKind::Table,
                page_setup::SlotFlags::default(),
                "",
                None,
            )?;
            page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
            let item = page_setup::list_grid_items(tx.conn(), persons)?[0].id;
            page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
            view_config::set::<String>(tx, letters, &ViewConfigKey::LinksEntities, &r#"["persName"]"#.into())?;
            Ok::<_, IrError>((support::slug(tx.conn(), letters), support::slug(tx.conn(), persons)))
        })
        .expect("config");
    let declared = [Register {
        file: "persons.xml".into(),
        view: persons_slug.clone(),
        copies: Vec::new(),
    }];
    db.with_lifecycle_tx(|tx| registers::write(tx.conn(), &declared))
        .expect("registers");
    db.rebuild_after_pointer_config_change().expect("resolve");
    let durable = |xml_id: &str| -> String {
        let id: String = rusqlite::Connection::open(work.path().join(".tei-ir.sqlite"))
            .expect("open")
            .query_row("SELECT durable_id FROM nodes WHERE xml_id = ?1", [xml_id], |r| r.get(0))
            .expect("durable id");
        urlencoding::encode(&id).into_owned()
    };
    let (held, loose) = (durable("HELD"), durable("LOOSE"));
    db.close().expect("close");
    let assets = support::publish_all(work.path(), &support::shortcode("0001"));
    Fixture { assets, letters_slug, persons_slug, persons, held, loose }
}

async fn page(f: &Fixture, uri: &str) -> String {
    let config = HashMap::from([(support::shortcode("0001"), "Edition".into())]);
    let state: Arc<ServeState> = Arc::new(
        support::state(f.assets.path(), config, Default::default())
            .await
            .expect("state"),
    );
    let resp = support::mount(state)
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    assert_eq!(resp.status(), StatusCode::OK, "{uri}");
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    String::from_utf8_lossy(&body).to_string()
}

#[tokio::test]
async fn an_entity_link_lands_in_a_driven_view_on_an_entity_a_window_holds() {
    let f = fixture().await;
    let html = page(&f, &format!("/0001/{}/chunk/0", f.letters_slug)).await;
    let href = format!("href=\"/0001/{}?at={id}#{id}\"", f.persons_slug, id = f.held);
    assert!(html.contains(&href), "{href}: {html}");
    assert_eq!(html.matches("class=\"datei-link-entity\"").count(), 1, "{html}");
}

/// The page and the preview fragment paint the same unit links.
fn assert_unit_links(f: &Fixture, html: &str) {
    // A `unit_link` carries no fragment, so only `?at=` is matched.
    let href = format!("href=\"?at={}", f.held);
    assert!(html.contains(&href), "{href}: {html}");
    assert!(!html.contains(&format!("?at={}", f.loose)), "{html}");
    assert!(html.contains("<datei-link>go</datei-link>"), "{html}");
}

#[tokio::test]
async fn a_table_unit_link_in_a_driven_view_lands_on_a_node_a_window_holds() {
    let f = fixture().await;
    let html = page(&f, &format!("/0001/{}?w=w0", f.persons_slug)).await;
    assert_unit_links(&f, &html);

    let persons = f.persons;
    let preview = ReadModel::open(&f.assets.path().join("0001.sqlite"), JournalMode::Rollback)
        .await
        .expect("open")
        .with_read_conn(move |c| {
            render_preview_fragment(
                &datei_web::ReadHandle::new(c),
                persons,
                0,
                &[],
                &HighlightSpec::default(),
                &RequestParams::default(),
                "0001",
            )
        })
        .await
        .expect("preview");
    assert_unit_links(&f, &preview);
}
