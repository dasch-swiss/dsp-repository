//! The TOC panel the presenter renders beside the reading pane.
//!
//! Chrome: every entry is a real link and disclosure is `<details>`,
//! which carries keyboard and assistive-technology semantics without
//! script.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, toc, IrDb};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

fn driving_file(windows: &[(&str, &str)]) -> String {
    let groups: String = windows
        .iter()
        .map(|(id, label)| {
            format!(
                r##"    <linkGrp type="alignment" xml:id="{id}" n="{label}" domains="#w1">
      <link xml:id="{id}.1" target="a.xml#{id}.1"/>
    </linkGrp>
"##
            )
        })
        .collect();
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader><fileDesc>
    <titleStmt><title>Fixture</title></titleStmt>
    <sourceDesc><listWit><witness xml:id="w1"><abbr>W1</abbr></witness></listWit></sourceDesc>
  </fileDesc></teiHeader>
  <text><body><p>n/a</p></body></text>
  <standOff>
    <seg><anchor xml:id="nil"/></seg>
{groups}  </standOff>
</TEI>"##
    )
}

/// A published project with one driven view and, optionally, a TOC.
fn seed(windows: &[(&str, &str)], toc_xml: Option<&str>) -> (TempDir, String) {
    seed_with(windows, toc_xml, None)
}

/// [`seed`], the view's panel given a fast filter labelled `filter_label`.
fn seed_with(windows: &[(&str, &str)], toc_xml: Option<&str>, filter_label: Option<&str>) -> (TempDir, String) {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("0001");
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");

    let slug = db
        .with_lifecycle_tx(|tx| {
            let view = ir_db::ensure_view_in_conn(tx.conn(), "driven")?;
            view_config::set(
                tx,
                view,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            datei_store_build::ir::driving_file::load(tx.conn(), view, "f.xml", &driving_file(windows))?;
            datei_store_build::ir::page_setup::seed_default(tx.conn(), view)?;
            if let Some(label) = filter_label {
                view_config::set::<String>(tx, view, &ViewConfigKey::PanelFilterLabel, &label.into())?;
            }
            let slug: String = tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?", [view.0], |r| r.get(0))?;
            Ok(slug)
        })
        .expect("seed view");

    if let Some(xml) = toc_xml {
        let xml = xml.replace("VIEW", &slug);
        db.with_lifecycle_tx(|tx| {
            toc::load(
                tx.conn(),
                "books",
                datei_store_build::ir::toc::TocRole::Panel,
                "books.xml",
                &xml,
            )
        })
        .expect("load toc");
    }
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
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

const WINDOWS: &[(&str, &str)] = &[("GEN.1", "Génesis 1"), ("GEN.2", "Génesis 2"), ("EXO.1", "Éxodo 1")];

/// Three levels, so the render is exercised beyond the two the
/// reference has.
const TOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
  <list type="toc">
    <item><list><head>Antiguo Testamento</head>
      <item><list><head>Génesis</head>
        <item corresp="VIEW#GEN.1"/>
        <item corresp="VIEW#GEN.2"/>
      </list></item>
      <item><list><head>Éxodo</head>
        <item corresp="VIEW#EXO.1"/>
      </list></item>
    </list></item>
  </list>
</standOff></TEI>"##;

#[tokio::test]
async fn the_panel_renders_every_entry_as_a_link() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;

    assert_eq!(status, StatusCode::OK);
    // Éxodo does not hold the reader, so its group paints no entries.
    for window in ["GEN.1", "GEN.2"] {
        assert!(
            body.contains(&format!(r#"href="/0001/{slug}?w={window}""#)),
            "{window} is a real link"
        );
    }
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1&toc-open=4")).await;
    assert!(
        body.contains(&format!(r#"href="/0001/{slug}?w=EXO.1&amp;toc-open=4""#)),
        "EXO.1 is a real link in the group the reader opened"
    );
}

#[tokio::test]
async fn a_leaf_shows_the_window_s_own_heading() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    assert!(body.contains("Génesis 2"), "from driven_window, not the TOC");
}

#[tokio::test]
async fn nesting_beyond_two_levels_renders() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    assert!(body.contains("Antiguo Testamento"));
    assert!(body.contains("Génesis"));
    let from = body.find(r#"<nav class="toc" data-datei-part="panel-toc">"#).expect("toc");
    let body = &body[from..from + body[from..].find("</nav>").unwrap()];
    assert_eq!(
        body.matches(r#"aria-expanded="true""#).count(),
        2,
        "the two branches holding the reader are open toggles"
    );
    assert!(
        body.contains(r#"aria-expanded="false">Éxodo</a>"#),
        "the branch not holding the reader is a closed toggle"
    );
}

/// A TOC whose every leaf names the view being read is that view's own:
/// its drawer has a handle, reading the TOC's name, that collapses it and
/// carries the rest of the reading state.
#[tokio::test]
async fn a_view_s_own_toc_has_a_panel_handle() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.2&hide=w1")).await;

    assert!(
        body.contains(&format!(
            r#"<a class="panel-handle" href="/0001/{slug}?w=GEN.2&amp;hide=w1&amp;panel=none" title="Close side panel" aria-label="Close side panel">"#
        )),
        "{body}"
    );
}

/// With the panel off, a rail links back to the TOC, and prev/next keep it off.
#[tokio::test]
async fn a_hidden_toc_stays_hidden_from_unit_to_unit() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.2&panel=none")).await;

    assert!(body.contains(&format!(
        r#"<a class="panel-rail" href="/0001/{slug}?w=GEN.2&amp;panel=toc" title="Open side panel" aria-label="Open side panel">"#
    )));
    assert!(body.contains(&format!(r#"href="/0001/{slug}?w=GEN.1&amp;panel=none""#)));
    assert!(body.contains(&format!(r#"href="/0001/{slug}?w=EXO.1&amp;panel=none""#)));
}

/// The branch holding the displayed unit is open; the others are not.
#[tokio::test]
async fn the_branch_holding_the_reader_is_open() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=EXO.1")).await;

    let toc = &body[body.find(r#"<nav class="toc" data-datei-part="panel-toc">"#).expect("panel")..];
    // The enclosing branch and the one holding EXO.1 are open; the
    // sibling holding GEN.* is a closed toggle.
    assert!(toc.contains(r#"aria-expanded="true">Antiguo Testamento</a>"#));
    assert!(toc.contains(r#"aria-expanded="true">Éxodo</a>"#));
    assert!(
        toc.contains(r#"aria-expanded="false">Génesis</a>"#),
        "a branch not holding the reader stays closed"
    );
    assert!(toc.contains(&format!(r#"href="/0001/{slug}?w=EXO.1""#)));
}

fn toggle_href(body: &str, label: &str) -> String {
    let at = body.find(&format!(">{label}</a>")).expect("the toggle");
    let tag = &body[body[..at].rfind("<a ").unwrap()..at];
    let href = tag.split("href=\"").nth(1).unwrap().split('"').next().unwrap();
    href.replace("&amp;", "&")
}

/// The toggle link flips its group alone, lands on it, and the state then
/// rides every reading link.
#[tokio::test]
async fn a_toggle_link_flips_only_its_group() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    let open = toggle_href(&body, "Éxodo");
    assert_eq!(open, format!("/0001/{slug}?w=GEN.1&toc-open=4#toc-g4"));

    let (_, after) = get(&assets, &open).await;
    assert!(after.contains(r#"aria-expanded="true">Éxodo</a>"#));
    assert!(after.contains(&format!(r#"href="/0001/{slug}?w=EXO.1&amp;toc-open=4""#)));
    // Next and the entries of the other groups carry the state; closing
    // the group takes it back out of the open ones.
    assert!(after.contains(&format!(r#"href="/0001/{slug}?w=GEN.2&amp;toc-open=4""#)));
    assert_eq!(
        toggle_href(&after, "Éxodo"),
        format!("/0001/{slug}?w=GEN.1&toc-closed=4#toc-g4")
    );
}

/// The group holding the unit on screen has a toggle too: closing it keeps
/// it closed although it holds the unit, and opening it again lists it as
/// opened.
#[tokio::test]
async fn the_group_holding_the_reader_closes_by_its_toggle() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    let close = toggle_href(&body, "Génesis");
    assert_eq!(close, format!("/0001/{slug}?w=GEN.1&toc-closed=1#toc-g1"));

    let (_, after) = get(&assets, &close).await;
    assert!(after.contains(r#"aria-expanded="false">Génesis</a>"#));
    assert!(!after.contains(">Génesis 2</a>"), "its entries are not painted");
    assert_eq!(
        toggle_href(&after, "Génesis"),
        format!("/0001/{slug}?w=GEN.1&toc-open=1#toc-g1")
    );
}

/// A group stays closed from unit to unit unless it holds the unit on
/// screen, which is always open; an opened one stays open.
#[tokio::test]
async fn an_opened_group_stays_open_and_a_closed_one_closed() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    assert!(
        body.contains(&format!(r#"href="/0001/{slug}?w=GEN.2""#)),
        "Next carries no state when none is set"
    );
    assert!(!body.contains(&format!(r#"href="/0001/{slug}?w=EXO.1"#)));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=EXO.1")).await;
    assert_eq!(body.matches(r#"aria-expanded="false""#).count(), 1);

    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1&toc-open=4")).await;
    assert!(body.contains(&format!(r#"href="/0001/{slug}?w=EXO.1&amp;toc-open=4""#)));
    assert!(body.contains(&format!(r#"href="/0001/{slug}?w=GEN.2&amp;toc-open=4""#)));
}

#[tokio::test]
async fn an_unresolved_entry_emits_no_link() {
    let (assets, slug) = seed(&[("GEN.1", "Génesis 1")], Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;

    assert!(
        !body.contains(&format!(r#"href="/0001/{slug}?w=EXO.1""#)),
        "a window the view does not declare is not linked"
    );
    assert!(body.contains("toc-fault"), "it is shown as a fault rather than dropped");
    assert!(body.contains("no such window"), "with its reason");
}

#[tokio::test]
async fn a_project_with_no_toc_renders_no_panel() {
    let (assets, slug) = seed(WINDOWS, None);
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !body.contains(r#"<nav class="toc" data-datei-part="panel-toc">"#),
        "no TOC, no empty panel"
    );
}

/// The panel navigates by real links, with no inline event handler.
#[tokio::test]
async fn the_panel_carries_no_event_handler_attribute() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;

    for handler in ["onclick", "onload", "onchange", "onsubmit"] {
        assert!(!body.contains(handler), "no {handler} attribute");
    }
}

/// A window id is a free-form `@xml:id`, so it can hold characters
/// that are reserved in a URL. It is encoded as a URL component before
/// the HTML escape — `?` left raw would open a query string inside the
/// query string, and `+` would decode back as a space.
#[tokio::test]
async fn a_window_id_is_url_encoded_in_its_link() {
    let toc = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc"><item><list><head>B</head><item corresp="VIEW#GEN+1"/></list></item></list>
    </standOff></TEI>"##;
    let (assets, slug) = seed(&[("GEN+1", "Génesis 1")], Some(toc));

    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN%2B1")).await;
    assert!(body.contains("w=GEN%2B1"), "a reserved character is percent-encoded: {body}");
    assert!(
        !body.contains("?w=GEN+1"),
        "and never emitted raw, where it would decode back as a space"
    );
}

#[tokio::test]
async fn a_grid_branch_lays_its_entries_out_as_a_grid() {
    let toc = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc"><item><list rend="grid"><head>Génesis</head>
        <item corresp="VIEW#GEN.1">1</item>
        <item corresp="VIEW#GEN.2">2</item>
      </list></item></list>
    </standOff></TEI>"##;
    let (assets, slug) = seed(WINDOWS, Some(toc));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    assert!(
        body.contains(
            r#"aria-expanded="true">Génesis</a></div><div class="toc-children toc-grid" data-datei-part="toc-children toc-grid">"#
        ),
        "{body}"
    );
    assert!(body.contains(&format!(r#"href="/0001/{slug}?w=GEN.2">2</a>"#)), "{body}");
}

#[tokio::test]
async fn the_entry_on_screen_is_marked_current() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.2")).await;
    assert!(
        body.contains(&format!(
            r#"<a class="toc-entry toc-current" data-datei-part="toc-entry" data-depth="2" aria-current="page" href="/0001/{slug}?w=GEN.2">"#
        )),
        "{body}"
    );
}

const LINKED_TOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
  <list type="toc">
    <item corresp="VIEW#GEN.1">Génesis<list rend="grid">
      <item corresp="VIEW#GEN.2"/>
    </list></item>
    <item corresp="VIEW#EXO.1">Éxodo<list>
      <item corresp="VIEW#EXO.2"/>
    </list></item>
  </list>
</standOff></TEI>"##;

/// A linked entry with children is a group whose summary holds its link.
#[tokio::test]
async fn a_linked_entry_with_children_is_a_group_open_on_itself() {
    let (assets, slug) = seed(
        &[
            ("GEN.1", "Génesis 1"),
            ("GEN.2", "Génesis 2"),
            ("EXO.1", "Éxodo 1"),
            ("EXO.2", "Éxodo 2"),
        ],
        Some(LINKED_TOC),
    );
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1")).await;
    let toc = &body[body.find(r#"<nav class="toc" data-datei-part="panel-toc">"#).expect("panel")..];
    assert!(
        toc.contains(&format!(
            r#"<div class="toc-group" data-datei-part="toc-group" data-depth="0" id="toc-g0"><div class="toc-summary"><a class="toc-toggle" data-datei-part="toc-toggle" href="/0001/{slug}?w=GEN.1&amp;toc-closed=0#toc-g0" aria-expanded="true" aria-label="Entries of Génesis"></a><a class="toc-entry toc-current" data-datei-part="toc-entry" data-depth="0" aria-current="page" href="/0001/{slug}?w=GEN.1">Génesis</a></div><div class="toc-children toc-grid" data-datei-part="toc-children toc-grid">"#
        )),
        "the entry itself is current: group open, with its toggle and link: {toc}"
    );
    assert!(
        toc.contains(
            r#"aria-expanded="false" aria-label="Entries of Éxodo"></a><a class="toc-entry" data-datei-part="toc-entry""#
        ),
        "the other linked group is closed: {toc}"
    );
}

#[tokio::test]
async fn a_linked_group_is_open_on_a_current_child() {
    let (assets, slug) = seed(
        &[
            ("GEN.1", "Génesis 1"),
            ("GEN.2", "Génesis 2"),
            ("EXO.1", "Éxodo 1"),
            ("EXO.2", "Éxodo 2"),
        ],
        Some(LINKED_TOC),
    );
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=EXO.2")).await;
    let toc = &body[body.find(r#"<nav class="toc" data-datei-part="panel-toc">"#).expect("panel")..];
    assert!(
        toc.contains(&format!(
            r#"aria-expanded="true" aria-label="Entries of Éxodo"></a><a class="toc-entry" data-datei-part="toc-entry" data-depth="0" href="/0001/{slug}?w=EXO.1">Éxodo</a></div><div class="toc-children" data-datei-part="toc-children"><a class="toc-entry toc-current" data-datei-part="toc-entry" data-depth="1""#
        )),
        "the group of the current child is open: {toc}"
    );
}

/// The panel's handle keeps the groups the reader opened.
#[tokio::test]
async fn the_panel_handle_carries_the_opened_groups() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1&toc-open=4")).await;
    assert!(
        body.contains(&format!(
            r#"<a class="panel-handle" href="/0001/{slug}?w=GEN.1&amp;panel=none&amp;toc-open=4""#
        )),
        "{body}"
    );
}

/// The panel's `<nav class="toc">`, to its end.
fn toc_nav(body: &str) -> &str {
    let from = body.find(r#"<nav class="toc" data-datei-part="panel-toc">"#).expect("toc");
    &body[from..from + body[from..].find("</nav>").unwrap()]
}

/// The panel's fast-filter form, to its end.
fn filter_form(body: &str) -> &str {
    let from = body.find(r#"<form class="toc-filter""#).expect("filter form");
    &body[from..from + body[from..].find("</form>").unwrap()]
}

/// The labels of the entry links the panel shows, in order.
fn entries(body: &str) -> Vec<String> {
    toc_nav(body)
        .split(r#"<a class="toc-entry"#)
        .skip(1)
        .map(|a| a[a.find('>').unwrap() + 1..a.find("</a>").unwrap()].to_string())
        .collect()
}

#[tokio::test]
async fn without_a_filter_label_the_panel_has_no_filter_and_ignores_a_term() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1&toc-q=exo")).await;
    assert!(!body.contains("toc-filter"), "{body}");
    assert_eq!(entries(&body), ["Génesis 1", "Génesis 2"]);
    assert!(
        body.contains(&format!(r#"href="/0001/{slug}?w=GEN.2""#)),
        "the term is not carried"
    );
}

#[tokio::test]
async fn a_filter_label_puts_a_search_form_after_the_panel_s_summary() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1&hide=w1")).await;
    assert!(body.contains(&format!(
        r#"<summary>books</summary><form class="toc-filter" method="get" action="/0001/{slug}" role="search">"#
    )));
    let form = filter_form(&body);
    assert!(
        form.contains(r#"<input id="toc-filter-q" type="search" name="toc-q" value="" aria-label="Filtrar" placeholder="Filtrar" autocomplete="off" aria-describedby="toc-filter-notice" "#),
        "{form}"
    );
    assert!(form.contains(r#"<input type="hidden" name="w" value="GEN.1">"#), "{form}");
    assert!(form.contains(r#"<input type="hidden" name="hide" value="w1">"#), "{form}");
    assert!(
        form.contains(r#"<input type="hidden" name="focus" value="toc-filter-q">"#),
        "{form}"
    );
}

#[tokio::test]
async fn a_term_keeps_the_matching_entries_and_opens_the_groups_holding_them() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    // The reader closed the outer group; it holds a match, so it opens. The
    // entry on screen does not match and is hidden.
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1&toc-closed=0&toc-q=exo")).await;
    let toc = toc_nav(&body);
    assert_eq!(entries(&body), ["Éxodo 1"], "{toc}");
    assert!(toc.contains(r#"aria-expanded="true">Antiguo Testamento</a>"#), "{toc}");
    assert!(toc.contains(r#"aria-expanded="true">Éxodo</a>"#), "{toc}");
    assert!(!toc.contains("Génesis"), "a group without a match is hidden: {toc}");
    // Entry links, group toggles and Next keep the term.
    assert!(toc.contains(&format!(r#"href="/0001/{slug}?w=EXO.1&amp;toc-closed=0&amp;toc-q=exo""#)));
    assert_eq!(
        toggle_href(&body, "Éxodo"),
        format!("/0001/{slug}?w=GEN.1&toc-closed=0,4&toc-q=exo#toc-g4")
    );
    assert!(body.contains(&format!(r#"href="/0001/{slug}?w=GEN.2&amp;toc-closed=0&amp;toc-q=exo""#)));
    let form = filter_form(&body);
    assert!(form.contains(r#"value="exo""#), "{form}");
    assert!(
        form.contains(&format!(
            r#"<a class="toc-filter-clear" href="/0001/{slug}?w=GEN.1&amp;toc-closed=0&amp;focus=toc-filter-q" aria-label="Clear filter" "#
        )),
        "{form}"
    );
}

#[tokio::test]
async fn every_word_prefixes_a_word_of_the_entry_folded_for_case_and_marks() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=EXO.1&toc-q=GEN%202")).await;
    assert_eq!(entries(&body), ["Génesis 2"]);
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=EXO.1&toc-q=EXODO")).await;
    assert_eq!(entries(&body), ["Éxodo 1"]);
}

#[tokio::test]
async fn a_matching_group_shows_its_entries_as_without_a_filter() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=EXO.1&toc-q=antiguo")).await;
    let toc = toc_nav(&body);
    assert!(toc.contains(r#"aria-expanded="true">Éxodo</a>"#), "{toc}");
    assert!(toc.contains(r#"aria-expanded="false">Génesis</a>"#), "{toc}");
    assert_eq!(entries(&body), ["Éxodo 1"]);
}

#[tokio::test]
async fn a_term_matching_nothing_says_so() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    // Inside a word is no prefix.
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1&toc-q=xodo")).await;
    assert_eq!(entries(&body), Vec::<String>::new());
    let form = filter_form(&body);
    assert!(form.contains(r#"aria-describedby="toc-filter-notice""#), "{form}");
    assert!(
        body.contains(
            r#"<div id="toc-filter-results"><p class="notice" id="toc-filter-notice">no match</p><nav class="toc""#
        ),
        "{body}"
    );
}

/// The inner markup of the fast filter's region on a page.
fn results_region(body: &str) -> &str {
    let open = r#"<div id="toc-filter-results">"#;
    let from = body.find(open).expect("results region") + open.len();
    let to = from + body[from..].find("</details>").expect("panel end") - "</div>".len();
    &body[from..to]
}

/// The response to a fragment request: status, Datastar target and mode, body.
async fn fragment(assets: &TempDir, uri: &str) -> (StatusCode, Option<(String, String)>, String) {
    let state = crate::support::state(assets.path(), labels(), Default::default())
        .await
        .expect("state");
    let resp = crate::support::mount(Arc::new(state))
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let header = |name: &str| resp.headers().get(name).map(|v| v.to_str().unwrap().to_string());
    let target = header("datastar-selector").zip(header("datastar-mode"));
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    (status, target, String::from_utf8_lossy(&body).to_string())
}

#[tokio::test]
async fn typing_in_the_filter_requests_the_entries_of_this_unit_with_its_reading_state() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1&hide=w1&toc-closed=0&toc-q=exo")).await;
    let form = filter_form(&body);
    assert!(
        form.contains(r#"data-on:input__debounce.200ms="(history.replaceState("#),
        "{form}"
    );
    assert!(
        form.contains(&format!(
            r#"@get('/0001/{slug}/toc?w=GEN.1&amp;hide=w1&amp;toc-closed=0&amp;toc-q=' + encodeURIComponent(el.value), {{retry: 'never', retryMaxCount: 0}}))""#
        )),
        "the request carries the reading state without the term: {form}"
    );
}

#[tokio::test]
async fn the_filter_has_one_clear_button_inside_its_field() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    for query in ["", "&toc-q=exo"] {
        let (_, body) = get(&assets, &format!("/0001/{slug}?w=GEN.1{query}")).await;
        assert_eq!(body.matches("toc-filter-clear").count(), 1, "{body}");
        let form = filter_form(&body);
        let field = &form[form.find(r#"<div class="toc-filter-field">"#).expect("field")..];
        let field = &field[..field.find("</div>").unwrap()];
        assert!(
            field.starts_with(r#"<div class="toc-filter-field"><input id="toc-filter-q""#),
            "{field}"
        );
        assert!(
            field.ends_with(&format!(
                r#"<a class="toc-filter-clear" href="/0001/{slug}?w=GEN.1&amp;focus=toc-filter-q" aria-label="Clear filter" data-on:click__prevent="(i =&gt; (i.value = '', i.focus(), i.dispatchEvent(new Event('input'))))(document.getElementById('toc-filter-q'))">×</a>"#
            )),
            "{field}"
        );
    }
}

#[tokio::test]
async fn the_fragment_holds_the_entries_the_page_shows_for_the_term() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    let query = "w=GEN.1&toc-closed=0&toc-q=exo";
    let (status, target, fragment_body) = fragment(&assets, &format!("/0001/{slug}/toc?{query}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(target, Some(("#toc-filter-results".into(), "inner".into())));
    let (_, page) = get(&assets, &format!("/0001/{slug}?{query}")).await;
    assert_eq!(fragment_body, results_region(&page));
    assert_eq!(entries(&fragment_body), ["Éxodo 1"]);
    assert!(
        fragment_body.contains(&format!(r#"href="/0001/{slug}?w=EXO.1&amp;toc-closed=0&amp;toc-q=exo""#)),
        "the links carry the term: {fragment_body}"
    );
    // Without a term, every entry the page shows.
    let (_, _, all) = fragment(&assets, &format!("/0001/{slug}/toc?w=GEN.1&toc-q=")).await;
    assert_eq!(entries(&all), ["Génesis 1", "Génesis 2"]);
    assert!(!all.contains("toc-filter-notice"), "{all}");
}

#[tokio::test]
async fn the_fragment_says_when_nothing_matches() {
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    let (status, _, body) = fragment(&assets, &format!("/0001/{slug}/toc?w=GEN.1&toc-q=xodo")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.starts_with(r#"<p class="notice" id="toc-filter-notice">no match</p><nav class="toc""#),
        "{body}"
    );
    assert_eq!(entries(&body), Vec::<String>::new());
}

#[tokio::test]
async fn the_fragment_is_not_found_without_a_filter_a_unit_or_a_published_view() {
    let (assets, slug) = seed(WINDOWS, Some(TOC));
    let (status, _, _) = fragment(&assets, &format!("/0001/{slug}/toc?w=GEN.1&toc-q=exo")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no filter");
    let (assets, slug) = seed_with(WINDOWS, Some(TOC), Some("Filtrar"));
    for uri in [
        format!("/0001/{slug}/toc?w=NOPE&toc-q=exo"),
        "/0001/nowhere/toc?w=GEN.1&toc-q=exo".to_string(),
        format!("/9999/{slug}/toc?w=GEN.1&toc-q=exo"),
    ] {
        let (status, _, _) = fragment(&assets, &uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    support::set_published_views(&assets.path().join("0001.sqlite"), &[]);
    let (status, _, _) = fragment(&assets, &format!("/0001/{slug}/toc?w=GEN.1&toc-q=exo")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "an unpublished view");
}
