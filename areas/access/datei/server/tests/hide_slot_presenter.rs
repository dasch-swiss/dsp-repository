//! `?hide-slot=` on the public presenter: the show/hide form in the
//! navigation bar, and the links into the current view that carry the
//! reading state.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::page_setup::{self, InsertPosition};
use datei_store_build::ir::types::{SlotKind, SlotPickerAttribute, SlotPickerAttributeOp};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{toc, IrDb};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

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
  </standOff>
</TEI>"##;

/// A published project `bibles` with two views: `chapters` (chunked, three
/// chunks; hideable slots `links` labelled "Links" and `side` with no
/// label, `main` not hideable) and `driven` (three windows, one witness,
/// one slot that is hideable only when `driven_hideable`), plus a TOC with
/// an entry per window of `driven` and one into `chapters`' sibling.
fn seed(driven_hideable: bool) -> TempDir {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("0001");
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");

    let (chapters, driven) = db
        .with_lifecycle_tx(|tx| {
            Ok::<_, datei_store_build::ir::IrError>((
                datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "chapters", "Chapters")?,
                datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "driven", "Driven")?,
            ))
        })
        .expect("views");
    let conflicts = datei_store_build::odd::conflict::ConflictMap::default();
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
        let conn = tx.conn();
        page_setup::seed_default(conn, chapters)?;
        page_setup::add_row_below(conn, chapters, 0)?;
        page_setup::insert_item_in_row(conn, chapters, 0, InsertPosition::Right)?;
        page_setup::insert_item_in_row(conn, chapters, 1, InsertPosition::Right)?;
        let items = page_setup::list_grid_items(conn, chapters)?;
        // Grid order: main, links (row 0); side (row 1).
        for (item, name, hideable, label) in [
            (items[0].id, "main", false, ""),
            (items[1].id, "links", true, "Links"),
            (items[2].id, "side", true, ""),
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
        if driven_hideable {
            page_setup::set_item_hideable(tx.conn(), driven, item, true, "Witness")?;
        }
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .expect("configure");
    db.rebuild_route_map(chapters).expect("route map");
    db.materialise_layer_b_identity(chapters).expect("identity");

    let toc_xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc"><item><list><head>Book</head><item corresp="driven#W1"/><item corresp="driven#W2"/><item corresp="driven#W3"/><item corresp="chapters#W1"/></list></item></list></standOff></TEI>"#;
    db.with_lifecycle_tx(|tx| {
        toc::load(
            tx.conn(),
            "books",
            datei_store_build::ir::toc::TocRole::Panel,
            "books.xml",
            toc_xml,
        )
    })
    .expect("load toc");
    support::mark_all_published(&mut db, &support::shortcode("0001"));
    db.close().expect("close");
    assets
}

async fn get(assets: &TempDir, uri: &str) -> (StatusCode, String) {
    let labels = HashMap::from([(support::shortcode("0001"), "Bibles".into())]);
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

/// The chunk navigation, whole.
fn nav(body: &str) -> &str {
    let nav = &body[body.find(r#"<nav class="chunknav">"#).expect("nav")..];
    &nav[..nav.find("</nav>").expect("nav end") + "</nav>".len()]
}

/// The opening tags of the page's `toc-entry` links.
fn toc_anchors(body: &str) -> Vec<&str> {
    body.split(r#"<a class="toc-entry"#)
        .skip(1)
        .filter_map(|rest| rest.split('>').next())
        .collect()
}

#[tokio::test]
async fn every_hideable_slot_has_a_button_and_each_toggles_only_itself() {
    let assets = seed(false);
    let (status, body) = get(&assets, "/0001/chapters/chunk/1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        nav(&body),
        concat!(
            r#"<nav class="chunknav"><div class="nav-show">"#,
            r#"<form class="slot-toggles" id="slot-toggles" method="get" action="/0001/chapters/chunk/1">"#,
            r#"<button class="slot-toggle" type="submit" name="hide-slot" value="links" aria-pressed="true">Links</button>"#,
            r#"<button class="slot-toggle" type="submit" name="hide-slot" value="side" aria-pressed="true">side</button>"#,
            r#"</form></div><div class="nav-units">"#,
            r#"<a class="navlink" href="/0001/chapters/chunk/0" title="Previous" aria-keyshortcuts="ArrowLeft" aria-label="Previous">←</a>"#,
            r#"<span class="navpos">Chunk 2</span>"#,
            r#"<a class="navlink" href="/0001/chapters/chunk/2" title="Next" aria-keyshortcuts="ArrowRight" aria-label="Next">→</a>"#,
            r#"</div><div class="nav-choices"></div><div class="nav-info"></div></nav>"#,
        )
    );
}

#[tokio::test]
async fn a_hidden_slot_is_unpressed_and_its_button_shows_it_again() {
    let assets = seed(false);
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?hide-slot=side,nope").await;
    let nav = nav(&body);
    assert!(
        nav.contains(r#"name="hide-slot" value="links,side" aria-pressed="true">Links</button>"#),
        "{nav}"
    );
    assert!(
        nav.contains(r#"<button class="slot-toggle" type="submit" aria-pressed="false">side</button>"#),
        "{nav}"
    );
}

#[tokio::test]
async fn the_empty_value_a_toggle_submits_hides_nothing() {
    let assets = seed(false);
    let (status, body) = get(&assets, "/0001/chapters/chunk/1?hide-slot=").await;
    assert_eq!(status, StatusCode::OK);
    assert!(nav(&body).contains(r#"value="links" aria-pressed="true">Links</button>"#));
}

#[tokio::test]
async fn the_form_keeps_the_highlight_and_hidden_columns_and_never_hide_slot() {
    let assets = seed(false);
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?elem=p&hi=true&hide-slot=links").await;
    let nav = nav(&body);
    let form = &nav[nav.find("<form").unwrap()..];
    assert!(
        form.starts_with(concat!(
            r#"<form class="slot-toggles" id="slot-toggles" method="get" action="/0001/chapters/chunk/1">"#,
            r#"<input type="hidden" name="elem" value="p">"#,
            r#"<input type="hidden" name="hi" value="true">"#,
            r#"<button"#,
        )),
        "{form}"
    );
    // Showing `links` hides nothing, so only the `side` button names it.
    assert_eq!(form.matches(r#"name="hide-slot""#).count(), 1, "{form}");
}

#[tokio::test]
async fn a_window_view_form_posts_to_the_view_with_its_window_and_hidden_columns() {
    let assets = seed(true);
    let (_, body) = get(&assets, "/0001/driven?w=W2&hide=wA&hide-slot=syn").await;
    assert_eq!(
        nav(&body).split("<form").nth(1).unwrap().split("</form>").next().unwrap(),
        concat!(
            r#" class="slot-toggles" id="slot-toggles" method="get" action="/0001/driven">"#,
            r#"<input type="hidden" name="w" value="W2">"#,
            r#"<input type="hidden" name="hide" value="wA">"#,
            r#"<button class="slot-toggle" type="submit" aria-pressed="false">Witness</button>"#,
        )
    );
}

#[tokio::test]
async fn a_view_without_a_hideable_item_has_the_plain_navigation() {
    let assets = seed(false);
    let (_, body) = get(&assets, "/0001/driven?w=W2").await;
    assert_eq!(
        nav(&body),
        concat!(
            r#"<nav class="chunknav"><div class="nav-show"></div><div class="nav-units">"#,
            r#"<a class="navlink" href="/0001/driven?w=W1" title="Previous" aria-keyshortcuts="ArrowLeft" aria-label="Previous">←</a>"#,
            r#"<span class="navpos">Window W2</span>"#,
            r#"<a class="navlink" href="/0001/driven?w=W3" title="Next" aria-keyshortcuts="ArrowRight" aria-label="Next">→</a>"#,
            r#"</div><div class="nav-choices"></div><div class="nav-info"></div></nav>"#,
        )
    );
}

#[tokio::test]
async fn prev_and_next_carry_hide_slot_in_both_forms() {
    let assets = seed(true);
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?hide-slot=side,links").await;
    let chunked = nav(&body);
    assert!(
        chunked.contains(r#"href="/0001/chapters/chunk/0?hide-slot=links,side" title="#),
        "{chunked}"
    );
    assert!(
        chunked.contains(r#"href="/0001/chapters/chunk/2?hide-slot=links,side" title="#),
        "{chunked}"
    );
    let (_, body) = get(&assets, "/0001/driven?w=W2&hide=wA&hide-slot=syn").await;
    let windowed = nav(&body);
    assert!(
        windowed.contains(r#"href="/0001/driven?w=W1&amp;hide=wA&amp;hide-slot=syn" title="#),
        "{windowed}"
    );
    assert!(
        windowed.contains(r#"href="/0001/driven?w=W3&amp;hide=wA&amp;hide-slot=syn" title="#),
        "{windowed}"
    );
}

#[tokio::test]
async fn toc_entries_into_this_view_carry_hide_slot() {
    let assets = seed(true);
    let (_, body) = get(&assets, "/0001/driven?w=W2&hide-slot=syn").await;
    let anchors = toc_anchors(&body);
    let same: Vec<_> = anchors.iter().filter(|a| a.contains("/0001/driven?w=")).collect();
    assert_eq!(same.len(), 3);
    for anchor in same {
        assert!(anchor.contains("&amp;hide-slot=syn\""), "{anchor}");
    }
}

#[tokio::test]
async fn a_unit_link_address_keeps_the_hidden_slots_for_the_unit_it_resolves_to() {
    let assets = seed(false);
    let durable: String = rusqlite::Connection::open(assets.path().join("0001.sqlite"))
        .unwrap()
        .query_row("SELECT durable_id FROM nodes WHERE xml_id = 'two'", [], |r| r.get(0))
        .unwrap();
    let (status, body) = get(&assets, &format!("/0001/chapters?at={durable}&hide-slot=links")).await;
    assert_eq!(status, StatusCode::OK);
    let nav = nav(&body);
    assert!(nav.contains(r#"href="/0001/chapters/chunk/0?hide-slot=links" title="#), "{nav}");
    assert!(nav.contains(r#"action="/0001/chapters/chunk/1""#), "{nav}");
}

/// Switch on the unit filter of both views: `Kapitel` on `chapters`,
/// `Fenster` on `driven`.
fn with_unit_select(assets: &TempDir) {
    let mut db = IrDb::open(&assets.path().join("0001.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| {
        for (view, label) in [("chapters", "Kapitel"), ("driven", "Fenster")] {
            let id = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), view)?.unwrap();
            view_config::set::<String>(tx, id, &ViewConfigKey::ViewUnitSelectLabel, &label.into())?;
        }
        Ok(())
    })
    .expect("label");
    db.close().expect("close");
}

/// The unit filter form of `body`.
fn unit_select(body: &str) -> &str {
    let form = &body[body.find(r#"<form class="unit-select""#).expect("select")..];
    &form[..form.find("</form>").expect("form end") + "</form>".len()]
}

/// The query a browser submits for the filter `form` with `chosen`
/// typed or picked: the label, then the hidden inputs.
fn submit(form: &str, chosen: &str) -> String {
    let mut pairs = vec![format!("unit={}", urlencoding::encode(chosen))];
    for input in form.split(r#"<input type="hidden" name=""#).skip(1) {
        let mut parts = input.split('"');
        let key = parts.next().unwrap();
        let value = parts.nth(1).unwrap();
        pairs.push(format!("{key}={}", value.replace(',', "%2C")));
    }
    pairs.join("&")
}

/// The unit `body`'s filter shows: its placeholder.
fn shown(body: &str) -> String {
    let form = unit_select(body);
    form.split(r#"placeholder=""#)
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("placeholder")
        .to_string()
}

#[tokio::test]
async fn a_unit_filter_lists_every_unit_and_opens_the_chosen_one_keeping_the_state() {
    let assets = seed(false);
    with_unit_select(&assets);
    let (status, body) = get(&assets, "/0001/chapters/chunk/1?hide-slot=side&elem=p&hi=true").await;
    assert_eq!(status, StatusCode::OK);
    let form = unit_select(&body);
    assert_eq!(
        form,
        concat!(
            r#"<form class="unit-select" method="get" action="/0001/chapters">"#,
            r#"<label class="sr-only" for="unit-select-q">Kapitel</label>"#,
            r#"<input id="unit-select-q" type="text" name="unit" placeholder="Chunk 2" autocomplete="off" "#,
            r#"data-on:focus="@get('/0001/chapters/units?n=1&amp;elem=p&amp;hi=true&amp;hide-slot=side&amp;q=' + encodeURIComponent(el.value), {retry: 'never', retryMaxCount: 0})" "#,
            r#"data-on:input__debounce.150ms="@get('/0001/chapters/units?n=1&amp;elem=p&amp;hi=true&amp;hide-slot=side&amp;q=' + encodeURIComponent(el.value), {retry: 'never', retryMaxCount: 0})">"#,
            r#"<div class="unit-select-list" id="unit-select-list"></div>"#,
            r#"<input type="hidden" name="n" value="1">"#,
            r#"<input type="hidden" name="elem" value="p">"#,
            r#"<input type="hidden" name="hi" value="true">"#,
            r#"<input type="hidden" name="hide-slot" value="side">"#,
            r#"</form>"#,
        )
    );
    // It sits between Prev and Next.
    let nav = nav(&body);
    assert!(nav.find(r#"aria-label="Previous""#).unwrap() < nav.find("unit-select").unwrap());
    assert!(nav.find("unit-select").unwrap() < nav.find(r#"aria-label="Next""#).unwrap());

    let query = submit(form, "Chunk 3");
    let (status, opened) = get(&assets, &format!("/0001/chapters?{query}")).await;
    assert_eq!(status, StatusCode::OK, "{query}");
    assert_eq!(shown(&opened), "Chunk 3");
    let form = unit_select(&opened);
    assert!(form.contains(r#"<input type="hidden" name="hide-slot" value="side">"#));
    assert!(form.contains(r#"<input type="hidden" name="elem" value="p">"#));
}

#[tokio::test]
async fn a_driven_view_s_unit_filter_opens_the_chosen_window() {
    let assets = seed(false);
    with_unit_select(&assets);
    let (status, body) = get(&assets, "/0001/driven?w=W2").await;
    assert_eq!(status, StatusCode::OK);
    let form = unit_select(&body);
    assert!(form.contains("/0001/driven/units?n=1"), "{form}");
    assert_eq!(shown(&body), "Window W2");
    let (_, opened) = get(&assets, &format!("/0001/driven?{}", submit(form, "Window W3"))).await;
    assert_eq!(shown(&opened), "Window W3");
}

#[tokio::test]
async fn unit_addresses_a_unit_below_w_and_at_and_above_n() {
    let assets = seed(false);
    with_unit_select(&assets);
    let (_, body) = get(&assets, "/0001/chapters?n=2").await;
    assert_eq!(shown(&body), "Chunk 3");
    // An unresolvable `at` falls back to `n`; a non-number `n` is ignored.
    let (_, body) = get(&assets, "/0001/chapters?at=nowhere&n=1").await;
    assert_eq!(shown(&body), "Chunk 2");
    let (_, body) = get(&assets, "/0001/chapters?n=two").await;
    assert_eq!(shown(&body), "Chunk 1");
    // `unit` beats `n`; a label the view does not have, or none, keeps `n`.
    let (_, body) = get(&assets, "/0001/chapters?unit=Chunk%203&n=1").await;
    assert_eq!(shown(&body), "Chunk 3");
    let (_, body) = get(&assets, "/0001/chapters?unit=Nowhere&n=1").await;
    assert_eq!(shown(&body), "Chunk 2");
    let (_, body) = get(&assets, "/0001/chapters?unit=&n=1").await;
    assert_eq!(shown(&body), "Chunk 2");
    // `w` beats `unit` and `n`.
    let (_, body) = get(&assets, "/0001/driven?w=W1&unit=Window%20W3&n=2").await;
    assert_eq!(shown(&body), "Window W1");
    let (status, _) = get(&assets, "/0001/chapters?n=9").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

fn set_popover_slots(assets: &TempDir, json: &str) {
    let mut db = IrDb::open(&assets.path().join("0001.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| {
        let view =
            datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "chapters")?.expect("chapters view");
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewPopoverSlots, &json.into())
    })
    .expect("set");
    db.close().expect("close");
}

#[tokio::test]
async fn a_popover_slot_renders_outside_the_grid_and_its_toggle_opens_it() {
    let assets = seed(false);
    set_popover_slots(&assets, r#"["links"]"#);
    let (status, body) = get(&assets, "/0001/chapters/chunk/1").await;
    assert_eq!(status, StatusCode::OK);

    let grid_start = body.find(r#"<div class="datei-grid""#).expect("grid");
    let popover = body
        .find(r#"<div popover id="slot-popover-links" class="datei-popover""#)
        .expect("popover");
    let grid = &body[grid_start..popover];
    assert!(grid.contains("datei-grid-cell"));
    assert!(grid.contains("datei-slot-main") && grid.contains("datei-slot-side"));
    assert!(!grid.contains("datei-slot-links"));
    let nav = nav(&body);
    assert!(nav.contains(
        r#"<div class="nav-info"><button class="slot-toggle slot-popover" type="button" popovertarget="slot-popover-links">Links</button></div>"#
    ), "{nav}");
    assert!(nav.contains(r#"name="hide-slot" value="side""#));

    // Naming a popover slot in `hide-slot` changes nothing.
    let (_, hidden) = get(&assets, "/0001/chapters/chunk/1?hide-slot=links").await;
    assert!(hidden.contains(r#"<div popover id="slot-popover-links" class="datei-popover""#));
}

#[tokio::test]
async fn a_popover_opens_with_its_buttons_label_and_a_close_button() {
    let assets = seed(false);
    set_popover_slots(&assets, r#"["links"]"#);
    let (_, body) = get(&assets, "/0001/chapters/chunk/1").await;
    assert!(body.contains(
        r#"<div popover id="slot-popover-links" class="datei-popover" role="dialog" aria-labelledby="slot-popover-links-label" tabindex="-1"><div class="datei-popover-head"><span class="datei-popover-label" id="slot-popover-links-label">Links</span><button type="button" class="datei-popover-close" popovertarget="slot-popover-links" popovertargetaction="hide" aria-label="Close"><span aria-hidden="true">×</span></button></div>"#
    ));
}

#[tokio::test]
async fn a_view_without_popover_slots_has_no_popover() {
    let assets = seed(false);
    let (_, body) = get(&assets, "/0001/chapters/chunk/1").await;
    assert!(!body.contains("<div popover"));
    assert!(!body.contains("popovertarget"));
}

/// The `key` values of a followed target's query.
fn query_values(target: &str, key: &str) -> Vec<String> {
    url::form_urlencoded::parse(target.split_once('?').expect("query").1.as_bytes())
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .collect()
}

#[tokio::test]
async fn submitting_a_slot_toggle_keeps_the_hidden_column() {
    let assets = seed(true);
    let (_, body) = get(&assets, "/0001/driven?w=W2&hide=wA").await;
    let target = support::follow::form_target(&body, "#slot-toggles", Some("button.slot-toggle"));
    assert_eq!(query_values(&target, "hide"), ["wA"], "{target}");
    assert_eq!(query_values(&target, "hide-slot"), ["syn"], "{target}");
    let (status, after) = get(&assets, &target).await;
    assert_eq!(status, StatusCode::OK);
    let nav = nav(&after);
    assert!(
        nav.contains(r#"href="/0001/driven?w=W1&amp;hide=wA&amp;hide-slot=syn" title="#),
        "{nav}"
    );
}

#[tokio::test]
async fn showing_the_last_hidden_slot_submits_no_hide_slot() {
    let assets = seed(true);
    let (_, body) = get(&assets, "/0001/driven?w=W2&hide=wA&hide-slot=syn").await;
    let target = support::follow::form_target(&body, "#slot-toggles", Some("button.slot-toggle"));
    assert!(query_values(&target, "hide-slot").is_empty(), "{target}");
    assert_eq!(query_values(&target, "hide"), ["wA"], "{target}");
    let (status, after) = get(&assets, &target).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!after.contains("data-hidden-slots"));
}

/// The opened panel groups ride every reading form and Prev/Next.
#[tokio::test]
async fn the_opened_panel_groups_ride_the_reading_forms_and_prev_next() {
    let assets = seed(true);
    with_unit_select(&assets);
    let (_, body) = get(&assets, "/0001/driven?w=W2&hide-slot=syn&toc-open=4").await;
    let hidden = r#"<input type="hidden" name="toc-open" value="4">"#;
    assert!(unit_select(&body).contains(hidden), "unit filter");
    let slots = &body[body.find(r#"id="slot-toggles""#).expect("slot toggles")..];
    let slots = &slots[..slots.find("</form>").expect("form end")];
    assert!(slots.contains(hidden), "slot toggles: {slots}");
    let windowed = nav(&body);
    assert!(
        windowed.contains(r#"href="/0001/driven?w=W1&amp;hide-slot=syn&amp;toc-open=4" title="#),
        "{windowed}"
    );
    assert!(
        windowed.contains(r#"href="/0001/driven?w=W3&amp;hide-slot=syn&amp;toc-open=4" title="#),
        "{windowed}"
    );
}

#[tokio::test]
async fn submitting_the_unit_select_keeps_the_hidden_column() {
    let assets = seed(true);
    with_unit_select(&assets);
    let (_, body) = get(&assets, "/0001/driven?w=W2&hide=wA&hide-slot=syn").await;
    // Submitted with nothing typed, it stays on the window.
    let target = support::follow::form_target(&body, "form.unit-select", None);
    assert_eq!(query_values(&target, "hide"), ["wA"], "{target}");
    assert_eq!(query_values(&target, "hide-slot"), ["syn"], "{target}");
    assert_eq!(query_values(&target, "n"), ["1"], "{target}");
    let (status, after) = get(&assets, &target).await;
    assert_eq!(status, StatusCode::OK);
    let nav = nav(&after);
    assert!(
        nav.contains(r#"href="/0001/driven?w=W3&amp;hide=wA&amp;hide-slot=syn" title="#),
        "{nav}"
    );
}

/// The ids and attributes of the filter's list for `uri`, with the status.
async fn unit_list(assets: &TempDir, uri: &str) -> (StatusCode, String) {
    get(assets, uri).await
}

#[tokio::test]
async fn the_unit_list_holds_the_units_containing_the_typed_text() {
    let assets = seed(false);
    with_unit_select(&assets);
    let (status, all) = unit_list(&assets, "/0001/chapters/units?n=1&hide-slot=side&q=").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        all,
        concat!(
            r#"<a class="toc-entry" href="/0001/chapters/chunk/0?hide-slot=side">Chunk 1</a>"#,
            r#"<a class="toc-entry toc-current" href="/0001/chapters/chunk/1?hide-slot=side" aria-current="page">Chunk 2</a>"#,
            r#"<a class="toc-entry" href="/0001/chapters/chunk/2?hide-slot=side">Chunk 3</a>"#,
        )
    );
    let (_, none_typed) = unit_list(&assets, "/0001/chapters/units?n=1&hide-slot=side").await;
    assert_eq!(none_typed, all);
    let (_, narrowed) = unit_list(&assets, "/0001/chapters/units?n=0&q=CHUNK%203").await;
    assert_eq!(narrowed, r#"<a class="toc-entry" href="/0001/chapters/chunk/2">Chunk 3</a>"#);
    let (status, empty) = unit_list(&assets, "/0001/chapters/units?q=zzz").await;
    assert_eq!((status, empty.as_str()), (StatusCode::OK, ""));
    let (_, driven) = unit_list(&assets, "/0001/driven/units?n=0&q=w2").await;
    assert_eq!(driven, r#"<a class="toc-entry" href="/0001/driven?w=W2">Window W2</a>"#);
}

#[tokio::test]
async fn the_unit_list_is_a_patch_of_its_container() {
    let assets = seed(false);
    with_unit_select(&assets);
    let app = crate::support::mount(Arc::new(
        crate::support::state(assets.path(), Default::default(), Default::default())
            .await
            .expect("state"),
    ));
    let resp = app
        .oneshot(Request::get("/0001/chapters/units?q=").body(Body::empty()).unwrap())
        .await
        .expect("response");
    let header = |name: &str| resp.headers()[name].to_str().unwrap().to_string();
    assert_eq!(header("datastar-selector"), "#unit-select-list");
    assert_eq!(header("datastar-mode"), "inner");
}

#[tokio::test]
async fn the_unit_list_is_not_found_without_a_published_view_or_a_filter() {
    let assets = seed(false);
    let (status, _) = unit_list(&assets, "/0001/chapters/units?q=").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no filter");
    with_unit_select(&assets);
    for uri in ["/0001/nowhere/units?q=", "/9999/chapters/units?q="] {
        let (status, _) = unit_list(&assets, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
}
