//! `?hide=` on the public presenter: Prev/Next carry the reader's column
//! selection, TOC entries into the same view carry it, entries into
//! another view do not, and the selection never
//! changes which window a request addresses.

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

/// Witnesses `wA` and `wC` are encoded with plain `<ab>`; only `wB` holds a
/// `<foreign>` child, so a highlight on it can only match inside `wB`'s
/// column.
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
fn seed(windows: &[(&str, &[&str])], per_window_axis: bool) -> (TempDir, String) {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("0001");
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");

    let view = db.ensure_view("driven").expect("view");
    let other = db.ensure_view("other").expect("other view");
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
        db.bind_view_file(other, sf, ViewFileKind::Tei, 0).expect("bind other");
    }
    let xml = driving_file(windows);
    let (slug, other_slug) = db
        .with_lifecycle_tx(|tx| {
            view_config::set(
                tx,
                view,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            view_config::set(
                tx,
                other,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            datei_store_build::ir::driving_file::load(tx.conn(), other, "other.xml", &xml)?;
            if per_window_axis {
                view_config::set(tx, view, &ViewConfigKey::ViewColumnAxis, &"per_window".to_string())?;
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
            let other_slug: String = tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?", [other.0], |r| r.get(0))?;
            Ok((slug, other_slug))
        })
        .expect("seed view");
    let items: String = windows
        .iter()
        .map(|(id, _)| format!(r#"<item corresp="{slug}#{id}"/>"#))
        .chain(std::iter::once(format!(r#"<item corresp="{other_slug}#W1"/>"#)))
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
const WINDOWS: &[(&str, &[&str])] = &[("W1", ALL), ("W2", ALL), ("W3", ALL)];

/// The text of the chunk navigation: both arrows and the position.
/// The unit navigation, without its arrow-key bindings.
fn nav(body: &str) -> String {
    let nav = &body[body.find(r#"<nav class="chunknav">"#).expect("nav")..];
    crate::support::without_step_keys(&nav[..nav.find("</nav>").expect("nav end")])
}

/// Every `href` value in `html`, as written (still escaped).
fn hrefs(html: &str) -> Vec<&str> {
    html.split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect()
}

#[tokio::test]
async fn prev_and_next_carry_hide() {
    let (assets, slug) = seed(WINDOWS, false);
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wB")).await;
    assert_eq!(status, StatusCode::OK);

    let nav = nav(&body);
    assert!(
        nav.contains(&format!("/0001/{slug}?w=W1&amp;hide=wB")),
        "Prev keeps the selection: {nav}"
    );
    assert!(
        nav.contains(&format!("/0001/{slug}?w=W3&amp;hide=wB")),
        "Next keeps the selection: {nav}"
    );
    assert!(
        body.contains(r#"<div class="datei-driven-col" data-column="wA" style="--datei-driven-col: 1">"#)
            && body.contains(r#"<div class="datei-driven-col" data-column="wB" hidden>"#),
        "and the page itself marks the column hidden"
    );
}

#[tokio::test]
async fn prev_and_next_carry_the_canonical_selection() {
    let (assets, slug) = seed(WINDOWS, false);
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wC,nope,wA,wC")).await;
    assert_eq!(status, StatusCode::OK);
    let nav = nav(&body);
    assert!(nav.contains("w=W1&amp;hide=wA,wC\""), "Prev: {nav}");
    assert!(nav.contains("w=W3&amp;hide=wA,wC\""), "Next: {nav}");
    assert!(!nav.contains("nope"), "{nav}");
}

/// The opening tags of the page's `toc-entry` links.
fn toc_anchors(body: &str) -> Vec<&str> {
    body.split(r#"<a class="toc-entry"#)
        .skip(1)
        .filter_map(|rest| rest.split('>').next())
        .collect()
}

#[tokio::test]
async fn same_view_toc_entries_carry_the_canonical_selection() {
    let (assets, slug) = seed(WINDOWS, false);
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wC,nope,wA")).await;

    let same_view: Vec<&str> = toc_anchors(&body)
        .into_iter()
        .filter(|a| a.contains(&format!("/0001/{slug}?w=")))
        .collect();
    assert_eq!(same_view.len(), WINDOWS.len(), "one TOC entry per window");
    for anchor in same_view {
        assert!(
            anchor.contains("&amp;hide=wA,wC\""),
            "a same-view TOC entry carries the selection: {anchor}"
        );
    }
}

#[tokio::test]
async fn same_view_toc_entries_carry_no_hide_when_nothing_is_hidden() {
    let (assets, slug) = seed(WINDOWS, false);
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=W2")).await;
    let same_view: Vec<&str> = toc_anchors(&body)
        .into_iter()
        .filter(|a| a.contains(&format!("/0001/{slug}?w=")))
        .collect();
    assert_eq!(same_view.len(), WINDOWS.len());
    for anchor in same_view {
        assert!(!anchor.contains("hide=wB"), "{anchor}");
    }
}

#[tokio::test]
async fn a_toc_entry_into_another_view_carries_nothing() {
    let (assets, slug) = seed(WINDOWS, false);
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wB")).await;
    let cross: Vec<&str> = toc_anchors(&body)
        .into_iter()
        .filter(|a| !a.contains(&format!("/0001/{slug}?w=")))
        .collect();
    assert_eq!(cross.len(), 1, "one cross-view entry");
    assert!(!cross[0].contains("hide"), "{}", cross[0]);
}

#[tokio::test]
async fn every_anchor_into_this_views_windows_carries_the_selection() {
    let (assets, slug) = seed(WINDOWS, false);
    let (_, body) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wB")).await;
    let prefix = format!("/0001/{slug}?w=");
    let mut same = 0;
    for tag in body.split("<a ").skip(1) {
        let tag = tag.split('>').next().unwrap();
        let Some(href) = hrefs(tag).into_iter().next() else {
            continue;
        };
        // A group's toggle carries the selection.
        if tag.contains("toc-toggle") {
            assert!(href.contains("&amp;hide=wB"), "{tag}");
        } else if href.starts_with(&prefix) {
            same += 1;
            assert!(href.ends_with("&amp;hide=wB"), "{tag}");
        }
    }
    assert!(same >= WINDOWS.len() + 2, "TOC entries and Prev/Next: {same}");
}

#[tokio::test]
async fn an_all_hidden_window_still_renders_its_navigation() {
    let (assets, slug) = seed(WINDOWS, false);
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wA,wB,wC")).await;
    assert_eq!(status, StatusCode::OK);
    let nav = nav(&body);
    assert!(
        nav.contains(r#"aria-label="Previous">←"#) && nav.contains(r#"aria-label="Next">→"#),
        "{nav}"
    );
    assert!(nav.contains("href="), "both arrows are links: {nav}");
    assert!(nav.contains("hide=wA,wB,wC"), "{nav}");
}

/// `?hide=` never changes which window answers, and `?w=` still beats the
/// positional chunk.
#[tokio::test]
async fn hide_does_not_change_which_window_a_request_addresses() {
    let (assets, slug) = seed(WINDOWS, false);
    let heading = |body: &str| {
        let start = body.find("<title>").expect("title");
        body[start..body.find("</title>").expect("title end")].to_string()
    };

    let (_, w) = get(&assets, &format!("/0001/{slug}?w=W2")).await;
    let (_, w_hidden) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wB")).await;
    assert_eq!(heading(&w), heading(&w_hidden));

    // `?w=` still beats the chunk in the path.
    let (_, both) = get(&assets, &format!("/0001/{slug}/chunk/0?w=W3&hide=wB")).await;
    assert_eq!(heading(&both), heading(&w_hidden).replace("W2", "W3"));
}

#[tokio::test]
async fn per_window_axis_keeps_a_hidden_id_the_window_has_no_column_for() {
    // W2 declares no wB column; its neighbours do.
    let (assets, slug) = seed(&[("W1", &["wA", "wB"]), ("W2", &["wA", "wC"]), ("W3", &["wA", "wB"])], true);
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wB")).await;
    assert_eq!(status, StatusCode::OK);
    let nav = nav(&body);
    assert!(nav.contains("w=W1") && nav.contains("w=W3"), "{nav}");
    assert_eq!(nav.matches("hide=wB").count(), 2, "both arrows keep the id: {nav}");
}

/// A highlight criterion that can match solely inside a hidden
/// witness's cells leaves that text inside the hidden column only.
#[tokio::test]
async fn a_highlight_inside_a_hidden_column_keeps_its_text_in_the_hidden_column() {
    let (assets, slug) = seed(WINDOWS, false);
    let (status, body) = get(&assets, &format!("/0001/{slug}?w=W1&elem=foreign&hi=true&hide=wB")).await;
    assert_eq!(status, StatusCode::OK);
    let hidden_start = body
        .find(r#"<div class="datei-driven-col" data-column="wB" hidden>"#)
        .expect("the hidden column is emitted");
    let hidden_col = &body[hidden_start..];
    let hidden_col = &hidden_col[..hidden_col[1..]
        .find(r#"<div class="datei-driven-col""#)
        .map_or(hidden_col.len(), |i| i + 1)];
    assert!(hidden_col.contains("beta"), "{body}");
    let visible_start = body
        .find(r#"<div class="datei-driven-col" data-column="wA""#)
        .expect("the visible column is emitted");
    let visible_col = &body[visible_start..hidden_start];
    assert!(!visible_col.contains("beta"), "{body}");
}

#[tokio::test]
async fn canonicalisation_drops_an_unknown_hostile_id_so_no_raw_value_reaches_an_href() {
    let (assets, slug) = seed(WINDOWS, false);
    for (raw, encoded) in [("<script>", "%3Cscript%3E"), ("'\"", "%27%22")] {
        let (status, body) = get(&assets, &format!("/0001/{slug}?w=W2&hide=wB,{encoded}")).await;
        assert_eq!(status, StatusCode::OK);
        let nav = nav(&body);
        assert!(nav.contains("hide=wB"), "the known id is carried: {nav}");
        for href in hrefs(&nav) {
            assert!(!href.contains('<') && !href.contains('>'), "{href}");
            assert!(!href.contains('\''), "{href}");
        }
        assert!(!nav.contains(raw), "raw value reached the nav: {nav}");
    }
}
