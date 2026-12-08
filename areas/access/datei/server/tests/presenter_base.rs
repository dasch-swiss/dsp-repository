//! The presenter under a base: every URL a page, stylesheet or script of
//! the presenter reaches from a project's page stays under the base, answers
//! 200 and never redirects; a host nests the router at the base beside routes
//! of its own.

#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use datei_server::serve::{route_patterns, serve_router, Base};
use datei_store_build::ir::indexes::{self, Index, LabelPart, LabelSpec};
use datei_store_build::ir::output::{upsert_output_asset_in_conn, view_css_asset_name};
use datei_store_build::ir::page_setup::{self, InsertPosition};
use datei_store_build::ir::registers::{self, Register};
use datei_store_build::ir::search_result_sets::EntityCondition;
use datei_store_build::ir::toc::{self, TocRole};
use datei_store_build::ir::types::{SlotKind, SlotPickerAttribute, SlotPickerAttributeOp};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{fields_index, search_index, IrDb, IrError, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use regex::Regex;
use scraper::{Html, Selector};
use tempfile::TempDir;
use tower::ServiceExt;
use url::Url;

use crate::support;

const HOST: &str = "http://presenter.test";
const BASE: &str = "/edition/base";
/// The most URLs one crawl follows; a crawl that reaches it is incomplete.
const CAP: usize = 3000;
/// The most URLs of one path and set of query keys a crawl follows: the
/// finder's selections alone make a URL for every subset of its values.
const PER_SHAPE: usize = 4;
/// Words the fixtures hold, one per project's text.
const TERMS: [&str; 4] = ["chapter", "alpha", "Karl", "Anna"];

// ===== The escape classifier ============================================

/// Why a reference leaves the base.
#[derive(Debug, PartialEq, Eq)]
enum Reason {
    Unresolvable,
    NotHttp(String),
    OffHost(String),
    OutsideBase(String),
}

/// Whether `raw`, found on the page `page`, leaves `base`. An off-host
/// reference is allowed only with an explicit `http:` or `https:` scheme;
/// everything else is resolved against the page the way a browser does and
/// must keep the page's origin: scheme, host and port.
fn escapes(base: &str, page: &Url, raw: &str) -> Option<Reason> {
    let raw = raw.trim();
    let lower = raw.to_ascii_lowercase();
    let explicit = lower.starts_with("http:") || lower.starts_with("https:");
    let Ok(resolved) = page.join(raw) else {
        return Some(Reason::Unresolvable);
    };
    if !matches!(resolved.scheme(), "http" | "https") {
        return Some(Reason::NotHttp(resolved.scheme().to_owned()));
    }
    if resolved.origin() != page.origin() {
        return if explicit {
            None
        } else {
            Some(Reason::OffHost(resolved.to_string()))
        };
    }
    let inside = resolved.path() == format!("{base}/") || resolved.path().starts_with(&format!("{base}/"));
    (!inside).then(|| Reason::OutsideBase(resolved.path().to_owned()))
}

fn page_url(path: &str) -> Url {
    Url::parse(&format!("{HOST}{path}")).unwrap()
}

#[test]
fn a_reference_that_leaves_the_base_escapes() {
    let page = page_url("/edition/base/086A");
    let escaped = |raw| escapes(BASE, &page, raw);
    assert_eq!(escaped("/style.css"), Some(Reason::OutsideBase("/style.css".into())));
    assert_eq!(
        escaped("/edition/basement"),
        Some(Reason::OutsideBase("/edition/basement".into()))
    );
    assert_eq!(escaped("../../x"), Some(Reason::OutsideBase("/x".into())));
    assert_eq!(
        escaped("//evil.example/x"),
        Some(Reason::OffHost("http://evil.example/x".into()))
    );
    assert_eq!(escaped("\\\\evil"), Some(Reason::OffHost("http://evil/".into())));
    assert_eq!(escaped("/\\evil"), Some(Reason::OffHost("http://evil/".into())));
    assert_eq!(escaped("\\evil"), Some(Reason::OutsideBase("/evil".into())));
    assert_eq!(
        escaped("//presenter.test:9999/edition/base/x"),
        Some(Reason::OffHost("http://presenter.test:9999/edition/base/x".into()))
    );
    assert_eq!(escaped("javascript:x"), Some(Reason::NotHttp("javascript".into())));
}

#[test]
fn a_reference_that_stays_in_the_base_or_names_a_host_does_not_escape() {
    let page = page_url("/edition/base/086A");
    for raw in [
        "?at=x",
        "#f",
        "https://fonts.googleapis.com/css",
        "/edition/base/086A",
        "/edition/base/",
    ] {
        assert_eq!(escapes(BASE, &page, raw), None, "{raw}");
    }
}

// ===== The fixtures =====================================================

const BIBLE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<div type="chapter" xml:id="GEN.1"><p xml:id="one">first chapter text</p></div>
<div type="chapter" xml:id="GEN.2"><p xml:id="two">second chapter text</p></div>
<div type="chapter" xml:id="GEN.3"><p xml:id="three">third chapter text</p></div>
</body></text></TEI>"##;

const WITNESS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="a1">alpha one</ab><ab xml:id="a2">alpha two</ab><ab xml:id="a3">alpha three</ab>
</body></text></TEI>"#;

const DRIVING_FILE: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader><fileDesc>
    <titleStmt><title>Fixture</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <text><body><p>n/a</p></body></text>
  <standOff>
    <linkGrp type="alignment" xml:id="W1" n="Window W1" domains="#wA"><link xml:id="W1.1" target="a.xml#a1"/></linkGrp>
    <linkGrp type="alignment" xml:id="W2" n="Window W2" domains="#wA"><link xml:id="W2.1" target="a.xml#a2"/></linkGrp>
    <linkGrp type="alignment" xml:id="W3" n="Window W3" domains="#wA"><link xml:id="W3.1" target="a.xml#a3"/></linkGrp>
    <linkGrp type="alignment" xml:id="Ä4" n="Window Ä4" domains="#wA"><link xml:id="Ä4.1" target="a.xml#a1"/></linkGrp>
  </standOff>
</TEI>"##;

const PANEL_TOC: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc"><item><list><head>Book</head><item corresp="driven#W1"/><item corresp="driven#W2"/><item corresp="chapters"/></list></item></list></standOff></TEI>"#;

const LANDING_TOC: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc"><item><list><head>Werke</head><item corresp="chapters"/><item corresp="driven#W2">Zweites Fenster</item><item corresp="driven#Ä4">Viertes Fenster</item></list></item></list></standOff></TEI>"#;

/// A processed stylesheet for every view of `db`, importing a web font
/// from another host.
fn seed_view_css(db: &mut IrDb) {
    db.with_lifecycle_tx(|tx| {
        for (id, slug, _) in datei_store_build::ir::db::list_views_with_slug_and_label_in_conn(tx.conn())? {
            upsert_output_asset_in_conn(
                tx.conn(),
                &view_css_asset_name(&slug, "processed"),
                Some(id.0),
                b"@import url(https://fonts.googleapis.com/css?family=Gentium);\ntei-p { margin: 0 }",
                "text/css",
            )?;
        }
        Ok(())
    })
    .expect("view css");
}

/// A chrome theme with a bundled font, a logo and CSS.
fn seed_theme(db: &mut IrDb) {
    let theme: toml::Table = toml::from_str(
        r#"
fonts = ["Junicode"]
logo_svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4"/></svg>'
css = '[data-datei-part~="menu"] { font-style: italic }'
"#,
    )
    .expect("theme");
    db.with_lifecycle_tx(|tx| IrDb::set_theme_toml_in_conn(tx.conn(), &theme))
        .expect("theme");
}

fn project_db(assets: &Path, shortcode: &str) -> IrDb {
    let dir = assets.join(shortcode);
    std::fs::create_dir_all(&dir).expect("mkdir");
    IrDb::open(&dir.with_extension("sqlite")).expect("open")
}

/// `0001`: a chunked view with toggle slots and a scoped search, a driven
/// view with a window id that needs percent-encoding, a panel TOC and a
/// landing TOC, all searchable.
fn seed_toggles(assets: &Path) {
    let mut db = project_db(assets, "0001");
    let (chapters, driven) = db
        .with_lifecycle_tx(|tx| {
            Ok::<_, IrError>((
                datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "chapters", "Chapters")?,
                datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "driven", "Driven")?,
            ))
        })
        .expect("views");
    let conflicts = ConflictMap::default();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("b.xml").unwrap(),
            "b.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, BIBLE, &conflicts).expect("load");
    db.bind_view_file(chapters, sf, ViewFileKind::Tei, 0).expect("bind");
    let wf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(wf, WITNESS, &conflicts).expect("load");
    db.bind_view_file(driven, wf, ViewFileKind::Tei, 0).expect("bind");
    let chapter = vec![SlotPickerAttribute {
        attr: "type".into(),
        op: SlotPickerAttributeOp::Eq,
        value: Some("chapter".into()),
    }];
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, chapters, &ViewConfigKey::ViewChunking, &"container".into())?;
        view_config::set::<String>(tx, chapters, &ViewConfigKey::ContainerElement, &"div".into())?;
        view_config::set::<String>(
            tx,
            chapters,
            &ViewConfigKey::ContainerFilterJson,
            &serde_json::to_string(&chapter).unwrap(),
        )?;
        view_config::set::<String>(tx, chapters, &ViewConfigKey::SearchScopedLabel, &"Kapitel suchen".into())?;
        view_config::set::<String>(tx, chapters, &ViewConfigKey::ViewUnitSelectLabel, &"Kapitel".into())?;
        view_config::set::<String>(tx, driven, &ViewConfigKey::ViewUnitSelectLabel, &"Fenster".into())?;
        view_config::set::<String>(tx, driven, &ViewConfigKey::PanelFilterLabel, &"Filtern".into())?;
        let conn = tx.conn();
        page_setup::seed_default(conn, chapters)?;
        page_setup::add_row_below(conn, chapters, 0)?;
        page_setup::insert_item_in_row(conn, chapters, 0, InsertPosition::Right)?;
        page_setup::insert_item_in_row(conn, chapters, 1, InsertPosition::Right)?;
        let items = page_setup::list_grid_items(conn, chapters)?;
        for (item, name, hideable, label) in [
            (items[0].id, "main", false, ""),
            (items[1].id, "links", true, "Links"),
            (items[2].id, "side", true, "Side"),
        ] {
            let slot = page_setup::create_slot(
                conn,
                chapters,
                name,
                SlotKind::Text,
                page_setup::SlotFlags::default(),
                "p",
                None,
            )?;
            page_setup::bind_item_to_slot(conn, item, Some(slot))?;
            if hideable {
                page_setup::set_item_hideable(conn, chapters, item, true, label)?;
            }
        }
        view_config::set(
            tx,
            driven,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )?;
        datei_store_build::ir::driving_file::load(tx.conn(), driven, "fixture.xml", DRIVING_FILE)?;
        page_setup::seed_default(tx.conn(), driven)?;
        let item = page_setup::list_grid_items(tx.conn(), driven)?[0].id;
        let slot = page_setup::create_slot(
            tx.conn(),
            driven,
            "syn",
            SlotKind::FileDriven,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        page_setup::set_item_hideable(tx.conn(), driven, item, true, "Witness")?;
        Ok::<_, IrError>(())
    })
    .expect("configure");
    db.rebuild_route_map(chapters).expect("route map");
    db.materialise_layer_b_identity(chapters).expect("identity");
    db.with_lifecycle_tx(|tx| {
        toc::load(tx.conn(), "books", TocRole::Panel, "books.xml", PANEL_TOC)?;
        toc::load(tx.conn(), "inhalt", TocRole::Landing, "inhalt.xml", LANDING_TOC)
    })
    .expect("tocs");
    // A second filter group beside the View filter, so the search page has
    // several groups.
    let chapter: Vec<datei_store_build::ir::search_dimensions::Dimension> = serde_json::from_str(
        r#"[{"id":"chapter","name":"Chapter","element":"div",
            "attr":{"name":"type","equals":"chapter"},
            "label":{"attribute":"xml:id"},"filter":true}]"#,
    )
    .expect("dimensions");
    db.with_lifecycle_tx(|tx| IrDb::set_search_dimensions_in_conn(tx.conn(), &chapter))
        .expect("set dimensions");
    search_index::build(&mut db, |_| {}).expect("search index");
    seed_theme(&mut db);
    seed_view_css(&mut db);
    db.set_adopted_fonts(&["Junicode".to_owned()]).expect("adopt fonts");
    support::mark_all_published(&mut db, &support::shortcode("0001"));
    db.close().expect("close");
}

const REGISTER: &str = "reg/persons.xml";

const PERSONS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPerson>
  <person xml:id="ZOLA"><persName><forename>Émile</forename><surname>Zola</surname></persName></person>
  <person xml:id="MENTIONED"><persName><forename>Karl</forename><surname>Mentioned</surname></persName></person>
  <person xml:id="ADAM"><persName><surname>Adam</surname></persName></person>
  <person xml:id="Ünal"><persName><forename>Ali</forename><surname>Ünal</surname></persName></person>
</listPerson></body></text></TEI>"##;

fn letter(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>{body}</p></body></text></TEI>"#)
}

/// `0002`: a persons register with an index (one id needs percent-encoding),
/// letters whose person names link to it, a view per person, a scoped
/// search.
fn seed_index(assets: &Path) {
    let mut db = project_db(assets, "0002");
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
    // Six units mention one person: more than an index page shows.
    let letters: Vec<_> = (1..=6)
        .map(|n| {
            load(
                &format!("letters/{n}.xml"),
                &letter(r##"<persName ref="#MENTIONED">Karl</persName> schreibt an <persName ref="#ZOLA">Zola</persName> und <persName ref="#Ünal">Ünal</persName>"##),
            )
        })
        .collect();
    let mut views: Vec<(ViewId, String)> = Vec::new();
    for (label, files) in [("Personen", vec![persons]), ("Briefe", letters.clone())] {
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
        views.push((view, slug));
    }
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
    let briefe = views[1].0;
    let index = Index {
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
        page_size: 2,
        initials: true,
    };
    let register = Register {
        file: REGISTER.into(),
        view: views[0].1.clone(),
        copies: Vec::new(),
    };
    db.with_lifecycle_tx(|tx| {
        registers::write(tx.conn(), &[register])?;
        indexes::write(tx.conn(), &[index])?;
        view_config::set::<String>(tx, einzeln, &ViewConfigKey::OccurrencesIndex, &"personen".into())?;
        view_config::set::<String>(tx, briefe, &ViewConfigKey::LinksEntities, &r#"["persName"]"#.into())?;
        view_config::set::<String>(tx, briefe, &ViewConfigKey::SearchScopedLabel, &"Briefe suchen".into())
    })
    .expect("declare");
    db.rebuild_after_pointer_config_change().expect("resolve");
    search_index::build(&mut db, |_| {}).expect("search index");
    seed_view_css(&mut db);
    support::mark_all_published(&mut db, &support::shortcode("0002"));
    db.close().expect("close");
}

const FIELDS: &str = r#"[
  {"id":"person","name":"Person","type":"text","element":"persName","value":"text",
   "collation":"de","filterable":true,"sortable":true,"shown":true},
  {"id":"ort","name":"Ort","type":"text","element":"placeName","value":"text",
   "collation":"de","filterable":true,"sortable":false,"shown":true},
  {"id":"datum","name":"Datum","type":"date","element":"date","value":{"attribute":"when"},
   "filterable":true,"sortable":true,"shown":false},
  {"id":"zahl","name":"Zahl","type":"number","element":"num","value":{"attribute":"value"},
   "filterable":true,"sortable":true,"shown":false}
]"#;

const LETTERS: [(&str, &str, &str, u32); 5] = [
    ("Anna", "Basel", "1849-03-14", 5),
    ("Berta", "Bern", "1850", 3),
    ("Clara", "Basel", "1855-06", 10),
    ("Dora", "Zürich", "1856", 7),
    ("Emil", "Bern", "1849-12-31", 1),
];

/// `0003`: a view of five letters with a finder over four fields, three
/// units a page.
fn seed_finder(assets: &Path) {
    let mut db = project_db(assets, "0003");
    let view = db.ensure_view("Briefe").expect("view");
    for (i, (person, place, date, num)) in LETTERS.iter().enumerate() {
        let path = format!("letters/{}.xml", i + 1);
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(
            sf,
            &format!(
                r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p><persName>{person}</persName> <placeName>{place}</placeName><date when="{date}"/><num value="{num}"/></p></body></text></TEI>"#
            ),
            &ConflictMap::default(),
        )
        .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
    }
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| {
        support::seed_default_with_main_text_slot(tx.conn(), view)?;
        view_config::set::<String>(tx, view, &ViewConfigKey::FinderLabel, &"Briefe finden".into())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::FinderPageSize, &"3".into())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewUnitSelectLabel, &"Brief".into())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::FinderFields, &FIELDS.into())
    })
    .expect("config");
    fields_index::build(&mut db, |_| {}).expect("fields");
    search_index::build(&mut db, |_| {}).expect("search index");
    seed_view_css(&mut db);
    support::mark_all_published(&mut db, &support::shortcode("0003"));
    db.close().expect("close");
}

fn seed_all() -> TempDir {
    let assets = TempDir::new().expect("tempdir");
    seed_toggles(assets.path());
    seed_index(assets.path());
    seed_finder(assets.path());
    assets
}

async fn router(assets: &TempDir, base: &str) -> Router {
    let labels = HashMap::from([("0001", "Bibles"), ("0002", "Keller"), ("0003", "Briefe")])
        .into_iter()
        .map(|(code, name)| (support::shortcode(code), name.into()))
        .collect();
    let state = crate::support::state(assets.path(), labels, base.parse::<Base>().expect("base"))
        .await
        .expect("state");
    crate::support::mount(Arc::new(state))
}

// ===== The crawl ========================================================

struct Fetched {
    status: StatusCode,
    content_type: String,
    body: String,
}

async fn fetch(app: &Router, url: &Url) -> Fetched {
    let uri = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    let resp = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let body = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024).await.unwrap();
    Fetched {
        status,
        content_type,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

#[derive(Default)]
struct Report {
    visited: BTreeSet<String>,
    /// `(page, raw reference, resolved)`.
    failures: BTreeSet<(String, String, String)>,
}

fn stylesheet_references(css: &str) -> Vec<String> {
    let url = Regex::new(r#"url\(\s*(?:"([^"]*)"|'([^']*)'|([^)\s]*))\s*\)"#).unwrap();
    let import = Regex::new(r#"@import\s+(?:"([^"]*)"|'([^']*)')"#).unwrap();
    url.captures_iter(css)
        .chain(import.captures_iter(css))
        .filter_map(|c| (1..=3).find_map(|i| c.get(i)))
        .map(|m| m.as_str().to_owned())
        .collect()
}

/// Every reference of an HTML page, and the GET submissions its forms and
/// scoped-search popover make.
fn page_references(page: &Url, html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let mut raw = Vec::new();
    for (selector, attr) in [
        ("a[href]", "href"),
        ("link[href]", "href"),
        ("form[action]", "action"),
        ("script[src]", "src"),
        ("img[src]", "src"),
    ] {
        let selector = Selector::parse(selector).unwrap();
        raw.extend(doc.select(&selector).filter_map(|e| e.value().attr(attr).map(str::to_owned)));
    }
    let styled = Selector::parse("[style]").unwrap();
    for e in doc.select(&styled) {
        raw.extend(stylesheet_references(e.value().attr("style").unwrap_or("")));
    }
    let style = Selector::parse("style").unwrap();
    for e in doc.select(&style) {
        raw.extend(stylesheet_references(&e.text().collect::<String>()));
    }
    // A Datastar request an element makes as it is focused or typed in is a
    // reference of the page.
    let elements = Selector::parse("*").unwrap();
    // `shared_datastar` writes the URL as a single-quoted JavaScript string, `\` escaping.
    let request = Regex::new(r"@get\('((?:[^'\\]|\\.)*)'").unwrap();
    let escaped = Regex::new(r"\\(.)").unwrap();
    for e in doc.select(&elements) {
        for (name, action) in e.value().attrs() {
            if !(name.starts_with("data-on:focus") || name.starts_with("data-on:input")) {
                continue;
            }
            if let Some(c) = request.captures(action) {
                raw.push(escaped.replace_all(&c[1], "$1").into_owned());
            }
        }
    }
    let form = Selector::parse("form").unwrap();
    let input = Selector::parse("input[name]").unwrap();
    let button = Selector::parse("button[type=submit][name]").unwrap();
    for f in doc.select(&form) {
        if f.value().attr("method").is_some_and(|m| !m.eq_ignore_ascii_case("get")) {
            continue;
        }
        let action = f.value().attr("action").unwrap_or("");
        let Ok(mut target) = page.join(action) else {
            continue;
        };
        let mut fixed: Vec<(String, String)> = Vec::new();
        let mut has_term = false;
        for i in f.select(&input) {
            let name = i.value().attr("name").unwrap_or("");
            match (i.value().attr("type").unwrap_or("text"), name) {
                ("hidden", _) => fixed.push((name.to_owned(), i.value().attr("value").unwrap_or("").to_owned())),
                (_, "q") => has_term = true,
                _ => {}
            }
        }
        // A search term is typed once per word the fixtures hold, so each
        // project's search returns hits.
        let terms: &[&str] = if has_term { &TERMS } else { &[""] };
        for term in terms {
            let mut pairs = fixed.clone();
            if has_term {
                pairs.push(("q".to_owned(), (*term).to_owned()));
            }
            // Each named submit button is one way to submit the form.
            let mut submissions: Vec<Vec<(String, String)>> = vec![pairs.clone()];
            for b in f.select(&button) {
                let mut with = pairs.clone();
                with.push((
                    b.value().attr("name").unwrap_or("").to_owned(),
                    b.value().attr("value").unwrap_or("").to_owned(),
                ));
                submissions.push(with);
            }
            for submission in &submissions {
                let mut submitted = target.clone();
                submitted.set_query(None);
                submitted.query_pairs_mut().extend_pairs(submission);
                raw.push(submitted.to_string());
            }
        }
        target.set_query(None);
        target.query_pairs_mut().extend_pairs(&fixed);
        if f.value().attr("class").is_some_and(|c| c.contains("scoped-search")) {
            let mut popover = target.clone();
            popover.set_path(&format!("{}/popover", target.path()));
            raw.push(popover.to_string());
        }
    }
    raw
}

/// The crawl from every project's page: there is no page listing the projects.
async fn crawl(app: &Router, base: &str) -> Report {
    let starts: Vec<Url> = ["0001", "0002", "0003"]
        .iter()
        .map(|sc| page_url(&format!("{base}/{sc}")))
        .collect();
    let mut report = Report::default();
    let mut seen: HashSet<String> = starts.iter().map(Url::to_string).collect();
    let mut shapes: HashMap<(String, BTreeSet<String>), usize> = HashMap::new();
    let mut queue: VecDeque<(String, Url)> = starts.into_iter().map(|u| ("(start)".to_owned(), u)).collect();
    while let Some((from, url)) = queue.pop_front() {
        assert!(report.visited.len() < CAP, "crawl reached its cap of {CAP}");
        let got = fetch(app, &url).await;
        report.visited.insert(url.to_string());
        if got.status != StatusCode::OK {
            report
                .failures
                .insert((from.clone(), format!("answered {}", got.status), url.to_string()));
            continue;
        }
        let raw = if got.content_type.starts_with("text/html") {
            page_references(&url, &got.body)
        } else if got.content_type.starts_with("text/css") {
            stylesheet_references(&got.body)
        } else {
            continue;
        };
        for r in raw {
            if let Some(reason) = escapes(base, &url, &r) {
                report.failures.insert((url.to_string(), r.clone(), format!("{reason:?}")));
                continue;
            }
            let Ok(mut next) = url.join(r.trim()) else {
                continue;
            };
            if next.host_str() != url.host_str() {
                continue;
            }
            next.set_fragment(None);
            let keys: BTreeSet<String> = next.query_pairs().map(|(k, _)| k.into_owned()).collect();
            let shape = shapes.entry((next.path().to_owned(), keys)).or_insert(0usize);
            if *shape < PER_SHAPE && seen.insert(next.to_string()) {
                *shape += 1;
                queue.push_back((url.to_string(), next));
            }
        }
    }
    report
}

fn failure_list(report: &Report) -> String {
    report
        .failures
        .iter()
        .map(|(page, raw, resolved)| format!("{page} -> {raw} ({resolved})"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn visited(report: &Report, needle: &str) -> bool {
    report.visited.iter().any(|u| u.contains(needle))
}

/// The pattern's segments that are not `{x}`, when `path` matches it
/// segment by segment (`{x}` takes one non-empty segment).
fn literal_segments_matched(pattern: &str, path: &str) -> Option<usize> {
    let pattern: Vec<&str> = pattern.trim_start_matches('/').split('/').collect();
    let path: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    if pattern.len() != path.len() {
        return None;
    }
    let mut literals = 0;
    for (p, s) in pattern.iter().zip(&path) {
        if p.starts_with('{') {
            if s.is_empty() {
                return None;
            }
        } else if p == s {
            literals += 1;
        } else {
            return None;
        }
    }
    Some(literals)
}

/// Whether the crawl reached every route of the presenter, every query
/// surface and the ids that need percent-encoding. A visited URL counts for
/// the most specific route it matches, as the router resolves it.
fn assert_crawl_complete(report: &Report, base: &str) {
    let patterns = route_patterns();
    let mut reached: HashSet<&str> = HashSet::new();
    for url in &report.visited {
        let path = Url::parse(url).unwrap().path().to_owned();
        let Some(path) = path.strip_prefix(base) else {
            continue;
        };
        let best = patterns
            .iter()
            .filter_map(|p| literal_segments_matched(p, path).map(|n| (n, *p)))
            .max_by_key(|(n, _)| *n);
        if let Some((_, pattern)) = best {
            reached.insert(pattern);
        }
    }
    for pattern in &patterns {
        assert!(
            reached.contains(pattern),
            "route {pattern} not reached; seed a fixture that links to it"
        );
    }
    for surface in [
        "/search?",
        "/popover",
        "/units?",
        "/toc?",
        "scope=",
        "build=",
        "hit=",
        "?w=W2",
        "hide-slot=",
        "find.",
        "?at=",
        "/index/personen?initial=",
        "/index/personen/%C3%9Cnal",
        "?w=%C3%84",
    ] {
        assert!(visited(report, surface), "no page visited has {surface}");
    }
}

#[tokio::test]
async fn no_url_of_a_presenter_under_a_base_leaves_it() {
    let assets = seed_all();
    let app = router(&assets, BASE).await;
    let report = crawl(&app, BASE).await;
    eprintln!("crawl under {BASE}: {} urls", report.visited.len());
    assert!(report.failures.is_empty(), "\n{}", failure_list(&report));
    assert_crawl_complete(&report, BASE);
}

#[tokio::test]
async fn no_url_of_a_presenter_without_a_base_leaves_the_host_root() {
    let assets = seed_all();
    let app = router(&assets, "").await;
    let report = crawl(&app, "").await;
    assert!(report.failures.is_empty(), "\n{}", failure_list(&report));
    assert_crawl_complete(&report, "");
}

#[tokio::test]
async fn the_base_with_or_without_a_slash_is_not_found() {
    let assets = seed_all();
    let app = router(&assets, BASE).await;
    for path in [format!("{BASE}/"), BASE.to_owned()] {
        let got = fetch(&app, &page_url(&path)).await;
        assert_eq!(got.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_host_nests_the_router_at_the_base_beside_routes_and_a_fallback_of_its_own() {
    let assets = seed_all();
    let state = crate::support::state(assets.path(), HashMap::new(), BASE.parse::<Base>().unwrap())
        .await
        .expect("state");
    let app = Router::new()
        .route("/host", get(|| async { "from the host" }))
        .nest(BASE, serve_router(Arc::new(state)))
        .fallback(|| async { StatusCode::IM_A_TEAPOT });
    let project = fetch(&app, &page_url(&format!("{BASE}/0001"))).await;
    assert_eq!(project.status, StatusCode::OK);
    let own = fetch(&app, &page_url("/host")).await;
    assert_eq!((own.status, own.body.as_str()), (StatusCode::OK, "from the host"));
    for outside in ["/a/b/c/d/e", "/x", "/0001"] {
        let got = fetch(&app, &page_url(outside)).await;
        assert_eq!(got.status, StatusCode::IM_A_TEAPOT, "{outside}");
    }
    // Every path under the base is DaTEI's: what matches no route there gets its 404.
    for inside in [format!("{BASE}/x"), format!("{BASE}/0001/a/b/c/d/e")] {
        let got = fetch(&app, &page_url(&inside)).await;
        assert_eq!(got.status, StatusCode::NOT_FOUND, "{inside}");
    }
}

const IMMUTABLE: &str = "public, max-age=31536000, immutable";

async fn font_response(app: &Router, path: &str) -> (StatusCode, String, Option<String>, Vec<u8>) {
    let resp = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let header_of = |name| resp.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let content_type = header_of(header::CONTENT_TYPE).unwrap_or_default();
    let cache_control = header_of(header::CACHE_CONTROL);
    let body = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024).await.unwrap();
    (status, content_type, cache_control, body.to_vec())
}

#[tokio::test]
async fn a_reading_page_of_a_project_adopting_junicode_links_fonts_the_presenter_serves() {
    let assets = seed_all();
    for base in [BASE, ""] {
        let app = router(&assets, base).await;
        let page = fetch(&app, &page_url(&format!("{base}/0001/chapters"))).await;
        assert_eq!(page.status, StatusCode::OK, "{base}");
        let link = Regex::new(&format!(r#"href="({base}/_static/fonts/junicode\.[0-9a-f]{{8}}\.css)""#)).unwrap();
        let sheet_path = link
            .captures(&page.body)
            .unwrap_or_else(|| panic!("no font stylesheet link under {base:?}"))[1]
            .to_owned();

        let (status, content_type, cache, css) = font_response(&app, &sheet_path).await;
        assert_eq!(status, StatusCode::OK, "{sheet_path}");
        assert_eq!(content_type, "text/css; charset=utf-8");
        assert_eq!(cache.as_deref(), Some(IMMUTABLE));
        let css = String::from_utf8(css).unwrap();
        let faces = stylesheet_references(&css);
        assert!(!faces.is_empty(), "{css}");
        for face in faces {
            assert!(face.starts_with(&format!("{base}/_static/fonts/")), "{face}");
            let (status, content_type, cache, bytes) = font_response(&app, &face).await;
            assert_eq!(status, StatusCode::OK, "{face}");
            assert_eq!(content_type, "font/woff2");
            assert_eq!(cache.as_deref(), Some(IMMUTABLE));
            assert!(!bytes.is_empty(), "{face}");
        }

        for outdated in ["junicode.00000000.css", "eb-garamond.00000000.css"] {
            let (status, ..) = font_response(&app, &format!("{base}/_static/fonts/{outdated}")).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{base}/_static/fonts/{outdated}");
        }
    }
}
