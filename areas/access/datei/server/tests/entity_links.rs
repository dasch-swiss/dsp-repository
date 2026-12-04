//! Entity links: an element a view names in `links.entities` renders its
//! content as a link to the register entity its pointer resolves to.

#![allow(clippy::disallowed_methods)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::registers::{self, CopyKind, Register};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_web::viewer::entity_links::EntityLinks;
use datei_web::viewer::{render_html_for_chunk_with_links, HighlightSpec, RequestParams};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;
use crate::support::render::RenderExt;

/// A letter repeating FOLLEN in its `particDesc`, and mentions pointing:
/// m1 at the copy, m2 into the register, m3 at an ambiguous id, m4 at two
/// entities, m5 at nothing, m8 at an entity and at nothing, m6 holding m7,
/// n1 from an undeclared element, pl at a place whose register view has no
/// units.
const LETTER: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><profileDesc><particDesc><listPerson>
  <person xml:id="FOLLEN"><persName>Follen</persName></person>
</listPerson></particDesc></profileDesc></teiHeader><text><body><p>
  <persName xml:id="m1" ref="#FOLLEN">Follen</persName>
  <persName xml:id="m2" ref="#ONLYREG">Only</persName>
  <persName xml:id="m3" ref="#AMB">Amb</persName>
  <persName xml:id="m4" ref="#FOLLEN #ONLYREG">Both</persName>
  <persName xml:id="m5" ref="#NONE">None</persName>
  <persName xml:id="m8" ref="#FOLLEN #NONE">Half</persName>
  <persName xml:id="m6" ref="#FOLLEN">outer <persName xml:id="m7" ref="#ONLYREG">inner</persName></persName>
  <name xml:id="n1" ref="#FOLLEN">Follen</name>
  <placeName xml:id="pl" ref="#ROME">Rom</placeName>
</p></body></text></TEI>"##;

const PERSONS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPerson>
  <person xml:id="FOLLEN"><persName>Follen</persName></person>
  <person xml:id="ONLYREG"><persName>Only</persName>
    <note><persName xml:id="s1" ref="#FOLLEN">Follen</persName></note></person>
  <person xml:id="AMB"><persName>Amb</persName></person>
</listPerson></body></text></TEI>"##;

const PLACES: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPlace>
  <place xml:id="AMB"><placeName>Amb</placeName></place>
  <place xml:id="ROME"><placeName>Rom</placeName></place>
</listPlace></body></text></TEI>"##;

struct Fixture {
    _dir: TempDir,
    db: IrDb,
    letters: ViewId,
    persons: ViewId,
    persons_slug: String,
    /// The slugs of every view.
    views: HashSet<String>,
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

/// A file-based view over one file, with its text slot.
fn view(db: &mut IrDb, label: &str, sf: datei_store_build::ir::SourceFileId) -> ViewId {
    let view = db.ensure_view(label).expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .expect("page setup");
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    view
}

fn fixture_at(dir: TempDir, db_path: std::path::PathBuf) -> Fixture {
    let mut db = IrDb::open(&db_path).expect("open");
    let letter = load(&mut db, "letter.xml", LETTER);
    let persons_file = load(&mut db, "reg/persons.xml", PERSONS);
    load(&mut db, "reg/places.xml", PLACES);
    let letters = view(&mut db, "Briefe", letter);
    let persons = view(&mut db, "Personen", persons_file);
    let places = db.ensure_view("Orte").expect("view");
    let (persons_slug, places_slug) = db
        .with_lifecycle_tx(|tx| {
            view_config::set(
                tx,
                places,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            for (view, elements) in [(letters, r#"["persName","placeName"]"#), (persons, r#"["persName"]"#)] {
                view_config::set::<String>(tx, view, &ViewConfigKey::LinksEntities, &elements.into())?;
            }
            Ok((support::slug(tx.conn(), persons), support::slug(tx.conn(), places)))
        })
        .expect("config");
    let declared = vec![
        Register {
            file: "reg/persons.xml".into(),
            view: persons_slug.clone(),
            copies: vec![CopyKind { element: "person".into(), within: Some("particDesc".into()) }],
        },
        Register {
            file: "reg/places.xml".into(),
            view: places_slug.clone(),
            copies: Vec::new(),
        },
    ];
    db.with_lifecycle_tx(|tx| registers::write(tx.conn(), &declared))
        .expect("registers");
    db.rebuild_after_pointer_config_change().expect("resolve");
    let views = HashSet::from([
        support::slug(&rusqlite::Connection::open(&db_path).expect("open"), letters),
        persons_slug.clone(),
        places_slug,
    ]);
    Fixture { _dir: dir, db, letters, persons, persons_slug, views }
}

fn fixture() -> Fixture {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(".tei-ir.sqlite");
    fixture_at(dir, path)
}

fn render(db: &mut IrDb, view: ViewId, links: &EntityLinks) -> String {
    db.with_lifecycle_tx(|tx| {
        render_html_for_chunk_with_links(
            &datei_web::ReadHandle::new(tx.conn()),
            view,
            0,
            &[],
            &HighlightSpec::default(),
            &RequestParams::default(),
            None,
            links,
        )
    })
    .expect("render")
}

fn durable(f: &mut Fixture, file: &str, xml_id: &str) -> String {
    f.db.with_lifecycle_tx(|tx| {
        Ok(tx.conn().query_row(
            "SELECT n.durable_id FROM nodes n JOIN source_files s ON s.id = n.source_file_id \
             WHERE s.original_path = ?1 AND n.xml_id = ?2",
            [file, xml_id],
            |r| r.get(0),
        )?)
    })
    .expect("durable id")
}

/// The opening of the element with `xml_id`, up to and including what
/// directly follows its start tag.
fn opening(html: &str, xml_id: &str) -> String {
    let at = html
        .find(&format!("data-xml-id=\"{xml_id}\""))
        .unwrap_or_else(|| panic!("{xml_id} not rendered: {html}"));
    let end = html[at..].find('>').expect("tag end") + at + 1;
    html[end..].chars().take(160).collect()
}

fn presenter(views: &HashSet<String>) -> EntityLinks {
    EntityLinks::presenter("/0002", views.clone())
}

#[test]
fn a_pointer_to_a_local_copy_links_to_the_register_entity() {
    let mut f = fixture();
    let html = render(&mut f.db, f.letters, &presenter(&f.views));
    let id = urlencoding::encode(&durable(&mut f, "reg/persons.xml", "FOLLEN")).into_owned();
    let expected = format!(
        r#"<a class="datei-link-entity" href="/0002/{}?at={id}#{id}">Follen</a>"#,
        f.persons_slug
    );
    assert!(opening(&html, "m1").starts_with(&expected), "{}", opening(&html, "m1"));
}

#[test]
fn a_pointer_into_a_register_links_to_its_entity() {
    let mut f = fixture();
    let html = render(&mut f.db, f.letters, &presenter(&f.views));
    let id = urlencoding::encode(&durable(&mut f, "reg/persons.xml", "ONLYREG")).into_owned();
    assert!(opening(&html, "m2").contains(&format!("?at={id}#{id}")));
}

#[test]
fn an_element_renders_no_link_when_its_pointer_names_no_one_entity() {
    let mut f = fixture();
    let html = render(&mut f.db, f.letters, &presenter(&f.views));
    // Ambiguous, two entities, unresolved, one entity and one unresolved
    // token, undeclared element, and a register view without units.
    for id in ["m3", "m4", "m5", "m8", "n1", "pl"] {
        assert!(!opening(&html, id).starts_with("<a"), "{id}: {}", opening(&html, id));
    }
}

#[test]
fn no_link_is_rendered_inside_a_link() {
    let mut f = fixture();
    let html = render(&mut f.db, f.letters, &presenter(&f.views));
    assert!(opening(&html, "m6").starts_with("<a class=\"datei-link-entity\""));
    assert!(!opening(&html, "m7").starts_with("<a"), "{}", opening(&html, "m7"));
}

#[test]
fn the_presenter_links_only_into_published_views() {
    let mut f = fixture();
    let html = render(
        &mut f.db,
        f.letters,
        &EntityLinks::presenter("/0002", HashSet::from(["briefe".to_string()])),
    );
    assert!(!html.contains("datei-link-entity"), "{html}");
}

#[test]
fn a_link_into_the_painted_view_carries_the_reading_state() {
    let mut f = fixture();
    let html = render(&mut f.db, f.persons, &presenter(&f.views));
    assert!(opening(&html, "s1").starts_with("<a class=\"datei-link-entity\" href=\""));
}

#[test]
fn a_same_view_entity_link_carries_a_toggle_state() {
    let mut f = fixture();
    f.db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            f.persons,
            &ViewConfigKey::ViewToggles,
            &r#"[{"name":"mode","label":"Mode","options":[{"name":"base","label":"base"},{"name":"alt","label":"alt"}],"default":"base"}]"#.into(),
        )
    })
    .expect("toggles");
    let params = RequestParams::from_query_map(&HashMap::from([("datei-mode".to_string(), "alt".to_string())]));
    let html =
        f.db.with_lifecycle_tx(|tx| {
            render_html_for_chunk_with_links(
                &datei_web::ReadHandle::new(tx.conn()),
                f.persons,
                0,
                &[],
                &HighlightSpec::default(),
                &params,
                None,
                &presenter(&f.views),
            )
        })
        .expect("render");
    assert!(opening(&html, "s1").contains("datei-mode=alt"), "{}", opening(&html, "s1"));
}

#[test]
fn a_reference_link_replaces_the_entity_link_of_an_element() {
    let mut f = fixture();
    let letters = f.letters;
    f.db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            letters,
            &ViewConfigKey::LinksReferences,
            &r##"[{"selector":"tei-persName","entry":{"type":"pointer"},"link":{"type":"content"}}]"##.into(),
        )
    })
    .expect("references");
    let html = render(&mut f.db, f.letters, &presenter(&f.views));
    let id = urlencoding::encode(&durable(&mut f, "reg/persons.xml", "ONLYREG")).into_owned();
    let expected = format!(
        r#"<a class="datei-link-content" href="/0002/{}?at={id}#{id}">Only</a>"#,
        f.persons_slug
    );
    assert!(opening(&html, "m2").starts_with(&expected), "{}", opening(&html, "m2"));
}

#[test]
fn the_preview_links_through_its_own_route() {
    let mut f = fixture();
    let html = render(&mut f.db, f.letters, &EntityLinks::preview("0002"));
    let id = urlencoding::encode(&durable(&mut f, "reg/persons.xml", "FOLLEN")).into_owned();
    assert!(opening(&html, "m1").contains(&format!("href=\"/0002/view/{}/preview?at={id}#{id}\"", f.persons.0)));
}

#[test]
fn without_links_the_page_renders_as_before() {
    let mut f = fixture();
    let linked_off = render(&mut f.db, f.letters, &EntityLinks::default());
    let plain = f.db.render_html_for_chunk(f.letters, 0).expect("render");
    assert_eq!(linked_off, plain);
    assert!(!plain.contains("datei-link-entity"));
}

#[test]
fn a_table_node_part_links_and_a_link_part_does_not() {
    let mut f = fixture();
    let letters = f.letters;
    f.db.with_lifecycle_tx(|tx| {
        let table = dt_tables::create_table(tx.conn(), letters, "liste")?;
        let row = |name: &str, value: &str| DtRowDef {
            name: name.into(),
            picker_element: "persName".into(),
            filter_json: None,
            condition: "true".into(),
            style_json: None,
            level: None,
            cells: vec![DtCellDef {
                condition: "true".into(),
                value_json: Some(value.into()),
                style_json: None,
            }],
        };
        dt_tables::save_definition(
            tx.conn(),
            table,
            &DtTableDef {
                name: "liste".into(),
                containment_path: None,
                file_ids_json: DtFileSelection::All.to_json(),
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: None,
                rows: vec![
                    row("node", r#"[{"type":"node"}]"#),
                    row(
                        "linked",
                        r#"[{"type":"link","href":[{"type":"text","value":"/x"}],"text":[{"type":"node"}]}]"#,
                    ),
                ],
            },
        )?;
        let slot = page_setup::create_slot(
            tx.conn(),
            letters,
            "liste",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "",
            None,
        )?;
        page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
        let item = page_setup::list_grid_items(tx.conn(), letters)?[0].id;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .expect("table");
    let html = render(&mut f.db, letters, &presenter(&f.views));
    let node_rows = html.matches("datei-table-row-node").count();
    assert!(node_rows > 0, "{html}");
    // The node part links m1; the link part's copy of it does not nest a
    // second link.
    assert!(html.contains("<a class=\"datei-link-entity\""), "{html}");
    assert!(!html.contains("<a href=\"/x\"><tei-persname data-xml-id=\"m1\"><a "), "{html}");
}

#[test]
fn links_entities_refuses_an_empty_and_a_repeated_name() {
    let mut f = fixture();
    let letters = f.letters;
    for value in [r#"[" "]"#, r#"["persName","persName"]"#] {
        let refused = f.db.with_lifecycle_tx(|tx| {
            view_config::set::<String>(tx, letters, &ViewConfigKey::LinksEntities, &value.into())
        });
        assert!(refused.is_err(), "{value}");
    }
}

#[tokio::test]
async fn following_a_link_on_the_presenter_lands_on_the_entity() {
    let dir = TempDir::new().expect("tempdir");
    let project = dir.path().join("0002");
    std::fs::create_dir_all(&project).expect("mkdir");
    let mut f = fixture_at(dir, project.with_extension("sqlite"));
    let id = durable(&mut f, "reg/persons.xml", "FOLLEN");
    let assets = f._dir.path().to_path_buf();
    let slug = f.persons_slug.clone();
    support::mark_all_published(&mut f.db, &support::shortcode("0002"));
    f.db.close().expect("close");
    let labels = HashMap::from([(support::shortcode("0002"), "Keller".into())]);
    let state = crate::support::state(&assets, labels, Default::default()).await.expect("state");
    let uri = format!("/0002/{slug}?at={}", urlencoding::encode(&id));
    let resp = crate::support::mount(Arc::new(state))
        .oneshot(Request::get(&uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains(&format!("id=\"{id}\"")), "{html}");
    assert!(!html.contains("datei-search-hit"));
}
