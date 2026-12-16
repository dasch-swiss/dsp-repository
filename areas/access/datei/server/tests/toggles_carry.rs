//! Reader toggle states on the public presenter: a `datei-{name}` param
//! resolves before the render, rides every link into the same view, and
//! never reaches another view.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::config::{Toggle, ToggleOption};
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::page_setup::{self, InsertPosition};
use datei_store_build::ir::types::SlotKind;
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

fn row(name: &str, condition: &str) -> DtRowDef {
    DtRowDef {
        name: name.into(),
        picker_element: "p".into(),
        filter_json: None,
        condition: condition.into(),
        style_json: None,
        level: None,
        cells: vec![DtCellDef {
            condition: "true".into(),
            value_json: Some(r#"[{"type":"node"}]"#.into()),
            style_json: None,
        }],
    }
}

fn link_row() -> DtRowDef {
    let mut link = row("unitlink", "true");
    link.cells[0].value_json =
        Some(r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"node"}]}]"#.into());
    link
}

fn toggles() -> String {
    let option = |name: &str| ToggleOption {
        name: name.into(),
        label: name.into(),
        levels: Default::default(),
    };
    serde_json::to_string(&[
        Toggle {
            name: "mode".into(),
            label: "Mode".into(),
            options: vec![option("base"), option("alt")],
            default: Some("base".into()),
        },
        Toggle {
            name: "flag".into(),
            label: "Flag".into(),
            options: vec![option("on")],
            default: None,
        },
    ])
    .unwrap()
}

/// A published project `0001` with `chapters` (three chunks, a table slot
/// whose rows read the toggles, a unit filter) and `driven` (three
/// windows), both defining the toggles `mode` (`base` | `alt`, default
/// `base`) and `flag` (a checkbox), and a panel TOC with an entry per
/// window of `driven` and one into `chapters`.
fn seed() -> TempDir {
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
    for (view, path, xml) in [(chapters, "b.xml", BIBLE), (driven, "a.xml", WITNESS)] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &conflicts).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    }

    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, chapters, &ViewConfigKey::ViewChunking, &"container".into())?;
        view_config::set::<String>(tx, chapters, &ViewConfigKey::ContainerElement, &"div".into())?;
        view_config::set::<String>(
            tx,
            chapters,
            &ViewConfigKey::ContainerFilterJson,
            &serde_json::to_string(&[datei_store_build::ir::types::SlotPickerAttribute {
                attr: "type".into(),
                op: datei_store_build::ir::types::SlotPickerAttributeOp::Eq,
                value: Some("chapter".into()),
            }])
            .unwrap(),
        )?;
        view_config::set::<String>(tx, chapters, &ViewConfigKey::ViewUnitSelectLabel, &"Kapitel".into())?;
        support::seed_default_with_main_text_slot(tx.conn(), chapters)?;
        // A hideable second slot, so the hide-slot control exists.
        page_setup::insert_item_in_row(tx.conn(), chapters, 0, InsertPosition::Right)?;
        let links = page_setup::list_grid_items(tx.conn(), chapters)?[1].id;
        let slot = page_setup::create_slot(
            tx.conn(),
            chapters,
            "links",
            SlotKind::Text,
            page_setup::SlotFlags::default(),
            "p",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), links, Some(slot))?;
        page_setup::set_item_hideable(tx.conn(), chapters, links, true, "Links")?;
        let table = dt_tables::create_table(tx.conn(), chapters, "painted")?;
        dt_tables::save_definition(
            tx.conn(),
            table,
            &DtTableDef {
                name: "painted".into(),
                containment_path: None,
                file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
                restrict_to_current_chunk: true,
                condition: "true".into(),
                style_json: None,
                rows: vec![
                    row("modebase", r#"param("datei-mode") == "base""#),
                    row("modealt", r#"param("datei-mode") == "alt""#),
                    row("flagoff", r#"param("datei-flag") == "off""#),
                    row("flagon", r#"param("datei-flag") == "on""#),
                    row("ghostraw", r#"param("datei-ghost") == "1""#),
                    link_row(),
                ],
            },
        )?;
        let slot = page_setup::list_slots(tx.conn(), chapters)?
            .into_iter()
            .find(|s| s.name == "main")
            .expect("main slot");
        page_setup::set_slot_kind(tx.conn(), slot.id, SlotKind::Table, Some(table))?;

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
        for view in [chapters, driven] {
            view_config::set::<String>(tx, view, &ViewConfigKey::ViewToggles, &toggles())?;
        }
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .expect("configure");
    db.rebuild_route_map(chapters).expect("route map");
    db.materialise_layer_b_identity(chapters).expect("identity");

    let toc_xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc"><item><list><head>Book</head><item corresp="driven#W1"/><item corresp="driven#W2"/><item corresp="driven#W3"/><item corresp="chapters"/></list></item></list></standOff></TEI>"#;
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

/// The unit filter form of `body`.
fn unit_select(body: &str) -> &str {
    let form = &body[body.find(r#"<form class="unit-select""#).expect("select")..];
    &form[..form.find("</form>").expect("form end") + "</form>".len()]
}

/// The opening tags of the page's `toc-entry` links.
fn toc_anchors(body: &str) -> Vec<&str> {
    body.split(r#"<a class="toc-entry"#)
        .skip(1)
        .filter_map(|rest| rest.split('>').next())
        .collect()
}

/// Prev and Next hrefs of the navigation.
fn nav_links(body: &str) -> Vec<&str> {
    nav(body)
        .split(r#"<a class="navlink" href=""#)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect()
}

#[tokio::test]
async fn prev_next_and_unit_select_carry_the_state() {
    let assets = seed();
    let (status, body) = get(&assets, "/0001/chapters/chunk/1?datei-mode=alt").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        nav_links(&body),
        [
            "/0001/chapters/chunk/0?datei-mode=alt",
            "/0001/chapters/chunk/2?datei-mode=alt"
        ]
    );
    assert!(
        unit_select(&body).contains(r#"<input type="hidden" name="datei-mode" value="alt">"#),
        "{}",
        unit_select(&body)
    );
}

#[tokio::test]
async fn a_checkbox_state_is_carried_as_its_option() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?datei-flag=on").await;
    assert_eq!(
        nav_links(&body),
        [
            "/0001/chapters/chunk/0?datei-flag=on",
            "/0001/chapters/chunk/2?datei-flag=on"
        ]
    );
}

#[tokio::test]
async fn toc_entries_into_this_view_carry_the_state() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/driven?w=W2&datei-mode=alt").await;
    let anchors = toc_anchors(&body);
    let same: Vec<_> = anchors.iter().filter(|a| a.contains("/0001/driven?w=")).collect();
    assert_eq!(same.len(), 3);
    for anchor in same {
        assert!(anchor.contains("&amp;datei-mode=alt\""), "{anchor}");
    }
}

#[tokio::test]
async fn a_toc_entry_into_another_view_links_with_the_targets_own_query_only() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/driven?w=W2&datei-mode=alt").await;
    let (_, plain) = get(&assets, "/0001/driven?w=W2").await;
    let cross = |body: &str| -> Vec<String> {
        toc_anchors(body)
            .into_iter()
            .filter(|a| !a.contains("/0001/driven?w="))
            .map(str::to_string)
            .collect()
    };
    let cross_with_state = cross(&body);
    assert_eq!(cross_with_state.len(), 1);
    assert!(
        cross_with_state[0].ends_with(r#"href="/0001/chapters""#),
        "{}",
        cross_with_state[0]
    );
    assert_eq!(cross_with_state, cross(&plain));
}

#[tokio::test]
async fn an_at_address_resolves_the_unit_and_its_links_carry_the_state() {
    let assets = seed();
    let durable: String = rusqlite::Connection::open(assets.path().join("0001.sqlite"))
        .unwrap()
        .query_row("SELECT durable_id FROM nodes WHERE xml_id = 'two'", [], |r| r.get(0))
        .unwrap();
    let (status, body) = get(&assets, &format!("/0001/chapters?at={durable}&datei-mode=alt")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        nav_links(&body),
        [
            "/0001/chapters/chunk/0?datei-mode=alt",
            "/0001/chapters/chunk/2?datei-mode=alt"
        ]
    );
    assert!(body.contains("second chapter text"));
}

#[tokio::test]
async fn the_unit_list_is_the_same_with_and_without_a_state() {
    let assets = seed();
    let hrefs = |list: &str| -> Vec<String> {
        list.split("href=\"")
            .skip(1)
            .map(|h| h.split('"').next().unwrap().to_string())
            .collect()
    };
    let (_, plain) = get(&assets, "/0001/chapters/units?n=1&q=").await;
    let (_, toggled) = get(&assets, "/0001/chapters/units?n=1&datei-mode=alt&q=").await;
    assert_eq!(hrefs(&plain).len(), 3);
    assert_eq!(
        hrefs(&toggled),
        [
            "/0001/chapters/chunk/0?datei-mode=alt",
            "/0001/chapters/chunk/1?datei-mode=alt",
            "/0001/chapters/chunk/2?datei-mode=alt",
        ]
    );
}

#[tokio::test]
async fn a_table_condition_paints_in_the_requested_state() {
    let assets = seed();
    let (_, alt) = get(&assets, "/0001/chapters/chunk/1?datei-mode=alt&datei-flag=on").await;
    for painted in ["datei-table-row-modealt", "datei-table-row-flagon"] {
        assert!(alt.contains(painted), "{painted}");
    }
}

#[tokio::test]
async fn a_table_condition_paints_the_default_when_no_param_is_given() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/chapters/chunk/1").await;
    for painted in ["datei-table-row-modebase", "datei-table-row-flagoff"] {
        assert!(body.contains(painted), "{painted}");
    }
}

#[tokio::test]
async fn an_undefined_datei_param_reaches_a_condition_raw_and_is_not_carried() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?datei-ghost=1").await;
    assert!(body.contains("datei-table-row-ghostraw"), "painted raw");
    let (_, plain) = get(&assets, "/0001/chapters/chunk/1").await;
    assert_eq!(nav_links(&body), nav_links(&plain));
}

#[tokio::test]
async fn the_default_state_answers_like_no_param() {
    let assets = seed();
    let (status, with) = get(&assets, "/0001/chapters/chunk/1?datei-mode=base").await;
    assert_eq!(status, StatusCode::OK);
    let (_, without) = get(&assets, "/0001/chapters/chunk/1").await;
    assert_eq!(nav_links(&with), nav_links(&without));
}

#[tokio::test]
async fn a_table_unit_link_carries_the_state() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?datei-mode=alt").await;
    assert!(body.contains("?at="), "{body}");
    assert!(body.contains("&amp;datei-mode=alt\""), "{body}");
}

/// The toggle form of `name` in `body`.
fn toggle_form<'a>(body: &'a str, name: &str) -> &'a str {
    let at = body
        .split(r#"<form class="datei-toggle""#)
        .skip(1)
        .find(|f| {
            f.contains(&format!(r#"<select name="datei-{name}""#))
                || f.contains(&format!(r#"type="checkbox" name="datei-{name}""#))
        })
        .unwrap_or_else(|| panic!("no toggle form for {name}"));
    &at[..at.find("</form>").expect("form end")]
}

fn attr<'a>(form: &'a str, name: &str) -> &'a str {
    let rest = &form[form.find(&format!("{name}=\"")).expect(name) + name.len() + 2..];
    &rest[..rest.find('"').unwrap()]
}

/// The hidden inputs of `form`, the `focus` naming its control among them.
fn hidden_inputs(form: &str) -> Vec<(&str, &str)> {
    form.split(r#"<input type="hidden" "#)
        .skip(1)
        .map(|i| (attr(i, "name"), attr(i, "value")))
        .collect()
}

/// The query `form` submits on change: its hidden inputs, then `chosen`.
fn submission(form: &str, chosen: &[(&str, &str)]) -> String {
    let mut pairs: Vec<(String, String)> = form
        .split(r#"<input type="hidden" "#)
        .skip(1)
        .map(|i| (attr(i, "name").to_string(), attr(i, "value").to_string()))
        .collect();
    pairs.extend(chosen.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
}

#[tokio::test]
async fn a_select_form_keeps_the_state_and_applies_with_focus_on_its_select() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?datei-flag=on&hide-slot=links").await;
    let form = toggle_form(&body, "mode");
    assert_eq!(attr(form, "action"), "/0001/chapters/chunk/1");
    assert_eq!(
        hidden_inputs(form),
        [
            ("hide-slot", "links"),
            ("datei-flag", "on"),
            ("focus", "datei-toggle-mode")
        ]
    );
    assert_eq!(form.matches(r#"name="datei-mode""#).count(), 1);

    let query = submission(form, &[("datei-mode", "alt")]);
    let (status, applied) = get(&assets, &format!("{}?{query}", attr(form, "action"))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(applied.contains(r#"data-datei-toggle-mode="alt""#));
    assert!(applied.contains(r#"data-datei-toggle-flag="on""#));
    let control = toggle_form(&applied, "mode");
    assert!(
        control.contains(r#"id="datei-toggle-mode" onchange="this.form.requestSubmit()" autofocus>"#),
        "{control}"
    );
}

#[tokio::test]
async fn a_windowed_view_form_carries_the_window() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/driven?w=W2&datei-flag=on&hide=wA").await;
    let form = toggle_form(&body, "mode");
    assert_eq!(attr(form, "action"), "/0001/driven");
    assert!(form.contains(r#"name="w" value="W2""#), "{form}");
    assert!(form.contains(r#"name="hide" value="wA""#), "{form}");
    let query = submission(form, &[("datei-mode", "alt")]);
    let (_, applied) = get(&assets, &format!("/0001/driven?{query}")).await;
    assert!(applied.contains(r#"data-datei-toggle-mode="alt""#));
    assert!(applied.contains("alpha two"));
}

#[tokio::test]
async fn an_unchecked_checkbox_submits_off_and_keeps_the_other_toggle() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?datei-flag=on&datei-mode=alt").await;
    let form = toggle_form(&body, "flag");
    assert!(form.contains(r#"name="datei-mode" value="alt""#));
    // Unchecked: the browser sends no `datei-flag`.
    let query = submission(form, &[]);
    assert_eq!(query, "datei-mode=alt&focus=datei-toggle-flag", "{query}");
    let (_, applied) = get(&assets, &format!("/0001/chapters/chunk/1?{query}")).await;
    assert!(applied.contains(r#"data-datei-toggle-flag="off""#));
    assert!(applied.contains(r#"data-datei-toggle-mode="alt""#));
    assert_eq!(
        nav_links(&applied),
        [
            "/0001/chapters/chunk/0?datei-mode=alt",
            "/0001/chapters/chunk/2?datei-mode=alt"
        ]
    );
}

#[tokio::test]
async fn a_checked_checkbox_submits_its_option_once() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?datei-flag=on").await;
    let form = toggle_form(&body, "flag");
    assert!(form.contains(r#"type="checkbox" name="datei-flag" value="on""#));
    assert!(form.contains(" checked onchange="));
    let query = submission(form, &[("datei-flag", "on")]);
    assert_eq!(query.matches("datei-flag=on").count(), 1, "{query}");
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
async fn the_edition_wrapper_carries_every_toggle_state_and_holds_the_popover_slot() {
    let assets = seed();
    set_popover_slots(&assets, r#"["links"]"#);
    let (_, body) = get(&assets, "/0001/chapters/chunk/1?datei-mode=alt").await;
    let at = body.find(r#"<div class="edition" data-ignore"#).expect("wrapper");
    let wrapper = &body[at..];
    let tag = &wrapper[..wrapper.find('>').unwrap()];
    assert_eq!(
        tag,
        r#"<div class="edition" data-ignore data-datei-toggle-mode="alt" data-datei-toggle-flag="off""#
    );
    assert!(wrapper.contains(r#"<div popover id="slot-popover-links" class="datei-popover""#));
}
