//! The landing TOC on the project page, and panel TOCs linking to views
//! and nodes.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::toc::{self, TocRole};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

/// The views of the fixture, each over one file of its own: `werk`,
/// `materialien` and `entwurf`, the last left unpublished.
const VIEWS: [(&str, &str); 3] = [
    ("Werk", r#"<p xml:id="w1">Arm in Arm</p>"#),
    ("Materialien", "<p>Notizen</p>"),
    ("Entwurf", "<p>Skizze</p>"),
];

pub(crate) struct Fixture {
    assets: TempDir,
    /// The view slugs, in [`VIEWS`] order.
    pub(crate) slugs: Vec<String>,
    /// The durable id of `werk`'s `<p xml:id="w1">`.
    node: String,
}

/// A published project `keller` with the views of [`VIEWS`] and the
/// given TOCs, each `(name, role, xml)`; `VIEW0`, `VIEW1`, `VIEW2` and
/// `NODE` in the XML name the views and the node.
pub(crate) fn seed(tocs: &[(&str, TocRole, &str)]) -> Fixture {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("0002");
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");
    let mut slugs = Vec::new();
    for (i, (label, body)) in VIEWS.iter().enumerate() {
        let view = db.ensure_view(label).expect("view");
        let path = format!("{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        let tei =
            format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#);
        db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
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
    let node: String = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .query_row("SELECT durable_id FROM nodes WHERE xml_id = 'w1'", [], |r| r.get(0))?)
        })
        .expect("node");
    for (name, role, xml) in tocs {
        let xml = xml
            .replace("VIEW0", &slugs[0])
            .replace("VIEW1", &slugs[1])
            .replace("VIEW2", &slugs[2])
            .replace("NODE", &node);
        db.with_lifecycle_tx(|tx| toc::load(tx.conn(), name, *role, "t.xml", &xml))
            .expect("load toc");
    }
    let published: Vec<&str> = slugs[..2].iter().map(String::as_str).collect();
    support::mark_published(&mut db, &support::shortcode("0002"), &published);
    db.close().expect("close");
    Fixture { assets, slugs, node }
}

pub(crate) async fn get(fixture: &Fixture, uri: &str) -> (StatusCode, String) {
    let labels = HashMap::from([(support::shortcode("0002"), "Keller".into())]);
    let state = crate::support::state(fixture.assets.path(), labels, Default::default())
        .await
        .expect("state");
    let resp = crate::support::mount(Arc::new(state))
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

pub(crate) fn wrapped(items: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">{items}</list></standOff></TEI>"#)
}

#[tokio::test]
async fn the_landing_page_shows_the_landing_toc() {
    let landing = wrapped(
        r#"<item><list><head>A Gesammelte Werke</head>
             <item corresp="VIEW0"/>
             <item>-- <ref target="VIEW1">[Materialien]</ref> <ref target="VIEW2">[Entwurf]</ref></item>
             <item corresp="VIEW2">Entwurf</item>
             <item corresp="rezensionen">Rezensionen</item>
           </list></item>"#,
    );
    let f = seed(&[("Inhalt", TocRole::Landing, &landing)]);
    let (status, html) = get(&f, "/0002").await;
    assert_eq!(status, StatusCode::OK);

    assert!(html.contains("A Gesammelte Werke"), "{html}");
    assert!(
        html.contains(&format!(r#"href="/0002/{}">Werk</a>"#, f.slugs[0])),
        "a leaf without text shows the view's label: {html}"
    );
    assert!(
        html.contains(&format!(r#"href="/0002/{}">[Materialien]</a>"#, f.slugs[1])),
        "{html}"
    );
    assert!(html.contains(r#"<span class="toc-text">--</span>"#), "{html}");
    assert!(
        !html.contains(&format!("/0002/{}", f.slugs[2])),
        "a link to an unpublished view is left out: {html}"
    );
    assert!(
        html.contains("Rezensionen") && html.contains("no such view"),
        "a view the project lacks shows its reason: {html}"
    );
    assert!(!html.contains(r#"class="viewlist""#), "{html}");
}

#[tokio::test]
async fn without_a_landing_toc_the_page_lists_the_views() {
    let panel = wrapped(r#"<item corresp="VIEW1"/>"#);
    let f = seed(&[("Panel", TocRole::Panel, &panel)]);
    let (_, html) = get(&f, "/0002").await;
    assert!(html.contains(r#"class="viewlist""#), "{html}");
}

#[tokio::test]
async fn a_node_link_routes_to_the_unit_holding_it() {
    let landing = wrapped(r#"<item corresp="VIEW0#NODE">Arm in Arm</item><item corresp="VIEW0#nope">Fehlt</item>"#);
    let f = seed(&[("Inhalt", TocRole::Landing, &landing)]);
    let (_, html) = get(&f, "/0002").await;
    let href = format!("/0002/{}?at={}", f.slugs[0], urlencoding::encode(&f.node));
    assert!(html.contains(&href), "{html}");
    assert!(html.contains("no such node"), "{html}");

    let (status, _) = get(&f, &href).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_panel_shows_beside_the_view_it_names_and_marks_it_current() {
    let panel = wrapped(r#"<item><list><head>Werke</head><item corresp="VIEW1"/></list></item>"#);
    let landing = wrapped(r#"<item corresp="VIEW0"/>"#);
    let f = seed(&[
        ("Inhalt", TocRole::Landing, &landing),
        ("Panel", TocRole::Panel, &panel),
    ]);

    let (_, html) = get(&f, &format!("/0002/{}", f.slugs[1])).await;
    assert!(html.contains(r#"<nav class="toc" data-datei-part="panel-toc">"#), "{html}");
    assert!(
        html.contains(r#"aria-current="page""#)
            && html.contains(
                r#"<span class="toc-heading" data-datei-part="toc-heading" data-depth="0">Werke</span></div><div class="toc-children" data-datei-part="toc-children">"#
            ),
        "the view's own link is current and its branch open: {html}"
    );

    let (_, html) = get(&f, &format!("/0002/{}", f.slugs[0])).await;
    assert!(
        !html.contains(r#"<nav class="toc" data-datei-part="panel-toc">"#),
        "the landing TOC is no panel, and no panel names this view: {html}"
    );
}

#[tokio::test]
async fn a_line_in_a_panel_renders_its_parts() {
    let panel = wrapped(r#"<item><ref target="VIEW0">Werk</ref> -- <ref target="VIEW1">[Materialien]</ref></item>"#);
    let f = seed(&[("Panel", TocRole::Panel, &panel)]);
    let (_, html) = get(&f, &format!("/0002/{}", f.slugs[1])).await;
    assert!(
        html.contains(r#"<div class="toc-line" data-datei-part="toc-line" data-depth="0">"#),
        "{html}"
    );
    assert!(html.contains(&format!(r#"href="/0002/{}">Werk</a>"#, f.slugs[0])), "{html}");
}

fn indent_of(html: &str, text: &str) -> usize {
    let at = html.find(text).unwrap_or_else(|| panic!("{text}: {html}"));
    let open = html[..at].rfind("<div").expect("entry");
    let tag = &html[open..at];
    tag.split_once("--toc-indent: ")
        .map(|(_, rest)| rest.split('"').next().unwrap().parse().unwrap())
        .unwrap_or(0)
}

#[tokio::test]
async fn children_of_a_hidden_linked_entry_sit_at_its_level() {
    let landing = wrapped(
        r#"<item><list><head>Werke</head>
             <item corresp="VIEW2">Entwurf<list><item corresp="VIEW1">Notizen</item></list></item>
           </list></item>"#,
    );
    let f = seed(&[("Inhalt", TocRole::Landing, &landing)]);
    let (_, html) = get(&f, "/0002").await;
    assert!(!html.contains(">Entwurf<"), "{html}");
    assert_eq!(indent_of(&html, ">Notizen<"), 0, "{html}");
}

#[tokio::test]
async fn each_shown_linked_ancestor_indents_one_level() {
    let landing = wrapped(
        r#"<item><list><head>Werke</head>
             <item corresp="VIEW0">Werk<list>
               <item corresp="VIEW1">Notizen<list><item corresp="VIEW1">Tiefer</item></list></item>
               <item><list><head>Gruppe</head><item corresp="VIEW1">Darunter</item></list></item>
             </list></item>
           </list></item>"#,
    );
    let f = seed(&[("Inhalt", TocRole::Landing, &landing)]);
    let (_, html) = get(&f, "/0002").await;
    assert_eq!(indent_of(&html, ">Werk<"), 0, "{html}");
    assert_eq!(indent_of(&html, ">Notizen<"), 1, "{html}");
    assert_eq!(indent_of(&html, ">Tiefer<"), 2, "{html}");
    assert_eq!(indent_of(&html, ">Gruppe<"), 1, "{html}");
    assert_eq!(indent_of(&html, ">Darunter<"), 1, "{html}");
}
