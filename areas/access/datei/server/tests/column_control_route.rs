//! The reader's column control on the public presenter: it sits in the
//! chunk navigation beside Prev/Next, on every window page.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{toc, IrDb};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

/// Witness `wA` is encoded with plain `<ab>`; `wB` and `wC` hold a
/// `<foreign>` child, so a highlight on it can only match inside their
/// columns.
const FILES: &[(&str, &str)] = &[
    (
        "a.xml",
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="a1">alpha one</ab><ab xml:id="a2">alpha two</ab><ab xml:id="a3">alpha three</ab>
</body></text></TEI>"#,
    ),
    (
        "b.xml",
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="b1">beta <foreign>one</foreign></ab><ab xml:id="b2">beta <foreign>two</foreign></ab><ab xml:id="b3">beta <foreign>three</foreign></ab>
</body></text></TEI>"#,
    ),
    (
        "c.xml",
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="c1">gamma one</ab><ab xml:id="c2">gamma two</ab><ab xml:id="c3">gamma three</ab>
</body></text></TEI>"#,
    ),
];

/// A driving file whose windows each declare the given witnesses. Window
/// `i` (1-based) links the `i`th paragraph of each witness's file.
fn driving_file(windows: &[(&str, &[&str])]) -> String {
    let groups: String = windows
        .iter()
        .enumerate()
        .map(|(i, (id, wits))| {
            let domains: Vec<String> = wits.iter().map(|w| format!("#{w}")).collect();
            let targets: Vec<String> = wits
                .iter()
                .map(|w| {
                    let file = w.trim_start_matches('w').to_lowercase();
                    format!("{file}.xml#{file}{}", i + 1)
                })
                .collect();
            format!(
                r##"<linkGrp type="alignment" xml:id="{id}" n="Window {id}" domains="{}">
      <link xml:id="{id}.1" target="{}"/>
    </linkGrp>
"##,
                domains.join(" "),
                targets.join(" ")
            )
        })
        .collect();
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader><fileDesc>
    <titleStmt><title>Fixture</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
      <witness xml:id="wC"><abbr>C</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <text><body><p>n/a</p></body></text>
  <standOff>
    {groups}  </standOff>
</TEI>"##
    )
}

/// A published project holding one `file_driven` view over the witness
/// files and a TOC entry per window. Returns the view's URL slug.
fn seed(windows: &[(&str, &[&str])], per_window_axis: bool, label: Option<&str>) -> (TempDir, String) {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("0001");
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");

    let view = db.ensure_view("driven").expect("view");
    for (path, xml) in FILES {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    }
    let xml = driving_file(windows);
    let slug = db
        .with_lifecycle_tx(|tx| {
            view_config::set(
                tx,
                view,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            if per_window_axis {
                view_config::set(tx, view, &ViewConfigKey::ViewColumnAxis, &"per_window".to_string())?;
            }
            if let Some(label) = label {
                view_config::set(tx, view, &ViewConfigKey::ViewColumnControlLabel, &label.to_string())?;
            }
            datei_store_build::ir::driving_file::load(tx.conn(), view, "fixture.xml", &xml)?;
            datei_store_build::ir::page_setup::seed_default(tx.conn(), view)?;
            let item = datei_store_build::ir::page_setup::list_grid_items(tx.conn(), view)?[0].id;
            let slot = datei_store_build::ir::page_setup::create_slot(
                tx.conn(),
                view,
                "syn",
                SlotKind::FileDriven,
                datei_store_build::ir::page_setup::SlotFlags::default(),
                "text",
                None,
            )?;
            datei_store_build::ir::page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
            let slug: String = tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?", [view.0], |r| r.get(0))?;
            Ok(slug)
        })
        .expect("seed view");
    let items: String = windows
        .iter()
        .map(|(id, _)| format!(r#"<item corresp="{slug}#{id}"/>"#))
        .collect();
    let toc_xml = format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc"><item><list><head>Book</head>{items}</list></item></list></standOff></TEI>"#
    );
    db.with_lifecycle_tx(|tx| {
        toc::load(
            tx.conn(),
            "books",
            datei_store_build::ir::toc::TocRole::Panel,
            "books.xml",
            &toc_xml,
        )
    })
    .expect("load toc");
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
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

const ALL: &[&str] = &["wA", "wB", "wC"];

/// The unit navigation, without its arrow-key bindings.
fn nav(body: &str) -> String {
    let nav = &body[body.find(r#"<nav class="chunknav">"#).expect("nav")..];
    crate::support::without_step_keys(&nav[..nav.find("</nav>").expect("nav end")])
}

#[tokio::test]
async fn the_control_sits_in_the_nav_beside_prev_and_next() {
    let (assets, slug) = seed(&[("W1", ALL), ("W2", ALL), ("W3", ALL)], false, Some("Columns"));
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=W2")).await;
    assert_eq!(status, StatusCode::OK);
    let nav = nav(&body);
    assert!(nav.contains(r#"class="datei-driven-columns""#), "{nav}");
    assert_eq!(
        nav.matches(r#"class="datei-driven-columns-option""#).count(),
        3,
        "one toggle per witness: {nav}"
    );
    assert!(
        nav.contains(r#"aria-label="Previous">←"#) && nav.contains(r#"aria-label="Next">→"#),
        "{nav}"
    );
}

#[tokio::test]
async fn a_one_window_view_shows_the_control_too() {
    let (assets, slug) = seed(&[("W1", ALL)], false, Some("Columns"));
    let (status, body) = get(&assets, &format!("/0001/{slug}")).await;
    assert_eq!(status, StatusCode::OK);
    let nav = nav(&body);
    assert!(nav.contains(r#"class="datei-driven-columns""#), "{nav}");
    assert!(!nav.contains("→"), "{nav}");
}

#[tokio::test]
async fn hiding_every_witness_keeps_the_control_and_the_arrows() {
    let (assets, slug) = seed(&[("W1", ALL), ("W2", ALL)], false, Some("Columns"));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=W1&hide=wA,wB,wC")).await;
    let nav = nav(&body);
    assert!(nav.contains(r#"class="datei-driven-columns""#), "{nav}");
    assert!(nav.contains(r#"aria-label="Next">→"#), "{nav}");
    let list = &nav[nav.find("<details").expect("details")..];
    assert_eq!(list.matches(r#"aria-pressed="false""#).count(), 3, "{list}");
}

#[tokio::test]
async fn no_label_means_no_control() {
    let (assets, slug) = seed(&[("W1", ALL), ("W2", ALL)], false, None);
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=W1")).await;
    assert!(!body.contains(r#"class="datei-driven-columns""#), "no control markup");
}

#[tokio::test]
async fn no_id_occurs_twice_with_the_control_present() {
    let (assets, slug) = seed(&[("W1", ALL), ("W2", ALL)], false, Some("Columns"));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=W1")).await;
    let mut seen = std::collections::HashSet::new();
    for id in body.split(" id=\"").skip(1).filter_map(|r| r.split('"').next()) {
        assert!(seen.insert(id.to_string()), "duplicate id {id}");
    }
    assert!(seen.contains("datei-driven-columns-opt-wA"));
}

const OPTION_B: &str = "button#datei-driven-columns-opt-wB";
const FORM_B: &str = ".datei-driven-columns-list form:nth-of-type(2)";

#[tokio::test]
async fn submitting_a_witness_toggle_hides_it_and_keeps_the_rest_of_the_reading_state() {
    let (assets, slug) = seed(&[("W1", ALL), ("W2", ALL)], false, Some("Columns"));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=W2&elem=ab&hi=true&hide=wC")).await;
    let url = support::follow::form_target(&body, FORM_B, Some(OPTION_B));
    let (status, after) = get(&assets, &url).await;
    assert_eq!(status, StatusCode::OK);
    let query: Vec<(String, String)> = url::form_urlencoded::parse(url.split_once('?').expect("query").1.as_bytes())
        .into_owned()
        .collect();
    let value = |key: &str| query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    assert_eq!(value("hide"), Some("wB,wC"), "{url}");
    assert_eq!(value("w"), Some("W2"), "{url}");
    assert_eq!(value("elem"), Some("ab"), "{url}");
    assert_eq!(value("hi"), Some("true"), "{url}");
    let nav = nav(&after);
    assert!(nav.contains(r#"<details class="datei-driven-columns" open>"#), "{nav}");
    assert!(
        nav.contains(r#"id="datei-driven-columns-opt-wB""#)
            && nav.contains(r#"value="wC" aria-pressed="false" autofocus>B</button>"#),
        "{nav}"
    );
    assert_eq!(nav.matches("autofocus").count(), 1, "{nav}");
}
