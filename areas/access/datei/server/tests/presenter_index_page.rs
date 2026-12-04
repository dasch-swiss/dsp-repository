//! The presenter's index pages: `/{project}/index/{slug}` lists a register's
//! entities A–Z with their first occurrences, narrowed by initial and by
//! name; `/{project}/index/{slug}/{id}` lists all of one entity's
//! occurrences; every page of the edition links each index by name.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::indexes::{self, Index, LabelPart, LabelSpec};
use datei_store_build::ir::registers::{self, Register};
use datei_store_build::ir::search_result_sets::EntityCondition;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const REGISTER: &str = "reg/persons.xml";

/// Persons in a scrambled document order; `MENTIONED` is pointed at seven
/// times, `HETTNER` once, `QUIET` never.
const PERSONS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPerson>
  <person xml:id="ZOLA"><persName><forename>Émile</forename><surname>Zola</surname></persName></person>
  <person xml:id="MENTIONED"><persName><forename>Karl</forename><surname>Mentioned</surname></persName></person>
  <person xml:id="AEBLI"><persName><surname>Äbli</surname></persName></person>
  <person xml:id="HETTNER"><persName><forename>Hermann</forename><surname>Hettner</surname></persName></person>
  <person xml:id="QUIET"><persName><surname>Quiet</surname></persName></person>
  <person xml:id="ADAM"><persName><surname>Adam</surname></persName></person>
  <person xml:id="NOLABEL"><note>x</note></person>
</listPerson></body></text></TEI>"##;

fn letter(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>{body}</p></body></text></TEI>"#)
}

fn index(page_size: u32) -> Index {
    Index {
        id: "personen".into(),
        name: "Personen".into(),
        slug: "personen".into(),
        register: REGISTER.into(),
        entity: EntityCondition {
            element: "person".into(),
            attr: None,
            ancestor: None,
            ancestor_attr: None,
            label: None,
        },
        label: LabelSpec {
            parts: vec![
                LabelPart::Child("persName/surname".into()),
                LabelPart::Child("persName/forename".into()),
            ],
            separator: ", ".into(),
        },
        collation: "de".into(),
        page_size,
        initials: true,
    }
}

/// The edition `keller`: the persons register in view `Personen`, three
/// letters in view `Briefe`, an index of `page_size` persons per page.
async fn assets(page_size: u32, register_published: bool) -> (TempDir, Arc<ServeState>) {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let mut load = |path: &str, tei: &str| {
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
    let persons = load(REGISTER, PERSONS);
    let mentions: String = (0..6).map(|_| r##"<persName ref="#MENTIONED">M.</persName> "##).collect();
    let letters = [
        load("letters/1.xml", &letter(&mentions)),
        load(
            "letters/2.xml",
            &letter(r##"<persName ref="#HETTNER">Hettner</persName> <persName ref="#MENTIONED">M.</persName>"##),
        ),
        load("letters/3.xml", &letter("nichts")),
    ];
    let mut slugs = Vec::new();
    for (label, files) in [("Personen", vec![persons]), ("Briefe", letters.to_vec())] {
        let view = db.ensure_view(label).expect("view");
        for (i, sf) in files.into_iter().enumerate() {
            db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        let slug = db
            .with_lifecycle_tx(|tx| {
                support::seed_default_with_main_text_slot(tx.conn(), view)?;
                Ok(support::slug(tx.conn(), view))
            })
            .expect("page setup");
        slugs.push(slug);
    }
    // One unit per person: the view whose units show their person's
    // occurrences.
    let einzeln = db.ensure_view("Einzeln").expect("view");
    db.bind_view_file(einzeln, persons, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, einzeln, &ViewConfigKey::ViewChunking, &"container".into())?;
        view_config::set::<String>(tx, einzeln, &ViewConfigKey::ContainerElement, &"person".into())?;
        view_config::set::<String>(tx, einzeln, &ViewConfigKey::ContainerFilterJson, &"[]".into())?;
        support::seed_default_with_main_text_slot(tx.conn(), einzeln)
    })
    .expect("container");
    db.rebuild_route_map(einzeln).expect("route map");
    db.materialise_layer_b_identity(einzeln).expect("layer b");
    let register = Register {
        file: REGISTER.into(),
        view: slugs[0].clone(),
        copies: Vec::new(),
    };
    db.with_lifecycle_tx(|tx| {
        registers::write(tx.conn(), &[register])?;
        indexes::write(tx.conn(), &[index(page_size)])?;
        view_config::set::<String>(tx, einzeln, &ViewConfigKey::OccurrencesIndex, &"personen".into())
    })
    .expect("declare");
    db.rebuild_after_pointer_config_change().expect("resolve");
    search_index::build(&mut db, |_| {}).expect("search index");
    db.close().expect("close");
    let shortcode = support::shortcode("0002");
    let assets = if register_published {
        support::publish_all(work.path(), &shortcode)
    } else {
        support::publish(work.path(), &shortcode, &[slugs[1].as_str()])
    };
    let config = HashMap::from([(support::shortcode("0002"), "Keller".into())]);
    let state = Arc::new(
        crate::support::state(assets.path(), config, Default::default())
            .await
            .expect("state"),
    );
    (assets, state)
}

async fn get(state: &Arc<ServeState>, uri: &str) -> (StatusCode, String) {
    let resp = crate::support::mount(state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

async fn page(state: &Arc<ServeState>, uri: &str) -> String {
    let (status, body) = get(state, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// The entity labels a page lists, in order.
fn listed(html: &str) -> Vec<String> {
    html.split(r#"<li class="entity">"#)
        .skip(1)
        .map(|li| {
            let from = li.find('>').unwrap() + 1;
            li[from..from + li[from..].find('<').unwrap()].to_string()
        })
        .collect()
}

/// The texts of the occurrence links in `html`.
fn occurrences(html: &str) -> Vec<String> {
    html.split(r#"<ul class="occurrences">"#)
        .skip(1)
        .flat_map(|ul| {
            ul[..ul.find("</ul>").unwrap()]
                .split("<li><a href=\"")
                .skip(1)
                .map(|a| a[a.find('>').unwrap() + 1..a.find("</a>").unwrap()].to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[tokio::test]
async fn an_index_lists_every_entity_a_to_z_in_pages_without_a_query() {
    let (_assets, state) = assets(3, true).await;
    let one = page(&state, "/0002/index/personen").await;
    assert!(one.contains("<title>Personen</title>"));
    assert!(one.contains(r#"<h1 class="site-heading" data-datei-part="header-heading">Personen</h1>"#));
    assert_eq!(listed(&one), ["Äbli", "Adam", "Hettner, Hermann"]);
    let two = page(&state, "/0002/index/personen?page=2").await;
    assert_eq!(listed(&two), ["Mentioned, Karl", "Quiet", "Zola, Émile"]);
    // The unlabelled entity comes last, shown by its id.
    let three = page(&state, "/0002/index/personen?page=3").await;
    assert_eq!(listed(&three), ["NOLABEL"]);
    // Past the last page, the last shows with its notice.
    let past = page(&state, "/0002/index/personen?page=9").await;
    assert_eq!(listed(&past), ["NOLABEL"]);
    assert!(past.contains("Page 9 does not exist; showing page 3."));
    assert!(one.contains(r#"href="/0002/index/personen?page=2""#));
}

#[tokio::test]
async fn the_initial_and_a_typed_name_narrow_the_list() {
    let (_assets, state) = assets(25, true).await;
    let a = page(&state, "/0002/index/personen?initial=A").await;
    assert_eq!(listed(&a), ["Äbli", "Adam"]);
    assert!(a.contains(r#"<a href="/0002/index/personen?initial=A" aria-current="page">A</a>"#));
    let name = page(&state, "/0002/index/personen?q=hett").await;
    assert_eq!(listed(&name), ["Hettner, Hermann"]);
    let both = page(&state, "/0002/index/personen?initial=A&q=ad").await;
    assert_eq!(listed(&both), ["Adam"]);
    // A repeated parameter keeps its first value.
    let twice = page(&state, "/0002/index/personen?q=hett&q=zola&page=1&page=2").await;
    assert_eq!(listed(&twice), ["Hettner, Hermann"]);
    let none = page(&state, "/0002/index/personen?q=nobody").await;
    assert_eq!(listed(&none), Vec::<String>::new());
}

#[tokio::test]
async fn an_entity_links_its_unit_and_shows_its_first_occurrences() {
    let (_assets, state) = assets(25, true).await;
    let html = page(&state, "/0002/index/personen?q=hettner").await;
    let entity = &html[html.find(r#"<li class="entity">"#).unwrap()..];
    // It lands on the person in the register's view.
    assert!(entity.contains(r#"<a class="entity-label" href="/0002/view-1?at="#), "{entity}");
    assert!(entity.contains(r#"~HETTNER#"#), "{entity}");
    assert_eq!(occurrences(&html).len(), 1);

    // Seven mentions: the first five, then the entity page.
    let html = page(&state, "/0002/index/personen?q=mentioned").await;
    assert_eq!(occurrences(&html).len(), 5);
    assert!(html.contains(r#"<a class="all-occurrences" href="/0002/index/personen/MENTIONED">All occurrences</a>"#));
    let all = page(&state, "/0002/index/personen/MENTIONED").await;
    assert!(all.contains("<title>Mentioned, Karl – Personen</title>"));
    assert_eq!(occurrences(&all).len(), 7);
    // A person mentioned nowhere lists nothing.
    let quiet = page(&state, "/0002/index/personen?q=quiet").await;
    assert_eq!(occurrences(&quiet).len(), 0);
}

#[tokio::test]
async fn an_entity_whose_register_view_is_unpublished_shows_its_label_unlinked() {
    let (_assets, state) = assets(25, false).await;
    let html = page(&state, "/0002/index/personen?q=hettner").await;
    assert!(html.contains(r#"<span class="entity-label">Hettner, Hermann</span>"#));
    assert_eq!(occurrences(&html).len(), 1);
}

#[tokio::test]
async fn unknown_indexes_and_entities_are_not_found() {
    let (_assets, state) = assets(25, true).await;
    for uri in ["/0002/index/orte", "/0002/index/personen/NOBODY", "/0002/index"] {
        assert_eq!(get(&state, uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn every_page_of_the_edition_links_each_index_by_name() {
    let (_assets, state) = assets(25, true).await;
    let link = r#"<a data-datei-part="header-nav-link" href="/0002/index/personen">Personen</a>"#;
    let current =
        r#"<a data-datei-part="header-nav-link" href="/0002/index/personen" aria-current="page">Personen</a>"#;
    assert!(page(&state, "/0002").await.contains(link));
    assert!(page(&state, "/0002/view-1").await.contains(link));
    assert!(page(&state, "/0002/index/personen").await.contains(current));
    assert!(page(&state, "/0002/index/personen/HETTNER").await.contains(current));
}

#[tokio::test]
async fn an_index_page_without_a_free_slot_is_busy() {
    let (_assets, state) = assets(25, true).await;
    let permits = state.search("0002").expect("search").service.permits().clone();
    let _held = permits
        .acquire_many_owned(u32::try_from(datei_server::search_service::MAX_CONCURRENT_SEARCHES).unwrap())
        .await
        .expect("permits");
    let resp = crate::support::mount(state.clone())
        .oneshot(Request::get("/0002/index/personen").body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(resp.headers()["retry-after"], "2");
    assert_eq!(resp.headers()["cache-control"], "no-store");
}

#[tokio::test]
async fn a_unit_whose_root_is_an_entity_shows_its_occurrences() {
    let (_assets, state) = assets(25, true).await;
    // Einzeln (view-3) has one unit per person in document order:
    // MENTIONED is the second, HETTNER the fourth.
    let mentioned = page(&state, "/0002/view-3/chunk/1").await;
    let section = &mentioned[mentioned
        .find(r#"<section class="unit-occurrences" aria-label="Personen">"#)
        .expect("section")..];
    assert_eq!(occurrences(section).len(), 5);
    assert!(section.contains(r#"<a class="all-occurrences" href="/0002/index/personen/MENTIONED">All occurrences</a>"#));
    let hettner = page(&state, "/0002/view-3/chunk/3").await;
    assert_eq!(occurrences(&hettner).len(), 1);
}

#[test]
fn occurrences_index_names_an_index_of_a_container_view() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(REGISTER).unwrap(),
            REGISTER,
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, PERSONS, &ConflictMap::default()).expect("load");
    let split = db.ensure_view("Personen").expect("view");
    let set = |db: &mut IrDb, view, value: &str| {
        db.with_lifecycle_tx(|tx| {
            view_config::set::<String>(tx, view, &ViewConfigKey::OccurrencesIndex, &value.to_string())
        })
    };
    db.with_lifecycle_tx(|tx| {
        registers::write(
            tx.conn(),
            &[Register {
                file: REGISTER.into(),
                view: support::slug(tx.conn(), split),
                copies: Vec::new(),
            }],
        )?;
        indexes::write(tx.conn(), &[index(25)])
    })
    .expect("declare");
    let message = |r: Result<(), datei_store_build::ir::IrError>| match r {
        Err(datei_store_build::ir::IrError::InvalidConfig(m)) => m,
        other => panic!("{other:?}"),
    };
    let m = message(set(&mut db, split, "personen"));
    assert!(m.contains("occurrences.index: the view does not chunk by container"), "{m}");
    let m = message(set(&mut db, split, "orte"));
    assert!(m.contains(r#"occurrences.index: "orte" is no index of the project"#), "{m}");
}

#[tokio::test]
async fn an_index_page_and_an_entity_page_have_one_h1_in_the_header() {
    let (_assets, state) = assets(25, true).await;
    for uri in ["/0002/index/personen", "/0002/index/personen/MENTIONED"] {
        let body = page(&state, uri).await;
        let start = body.find(r#"<header class="site-header" data-datei-part="header">"#).unwrap();
        let header = &body[start..start + body[start..].find("</header>").unwrap()];
        assert_eq!(body.matches("<h1").count(), 1, "{uri}");
        assert!(header.contains("<h1"), "{uri}: {header}");
    }
}
