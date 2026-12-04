//! A file-driven slot on the page-setup grid paints the declared window.
//!
//! The end-to-end path this pins: a `file_driven` view, a driving
//! file, a file-driven slot bound to a grid cell, and the rendered page
//! carrying the aligned witnesses. Every earlier test exercised one
//! stage; this one is the wiring between them.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::TempDir;

use crate::support::render::RenderExt;

const WIT_A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><ab xml:id="v1">alpha one</ab><ab xml:id="v2">alpha two</ab></body></text></TEI>"#;
const WIT_B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><ab xml:id="v1">beta one</ab></body></text></TEI>"#;

/// Two witnesses, one window, two rows — the second row's B cell is
/// a declared absence.
const DRIVING: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" n="One" domains="#wA #wB">
      <link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>
      <link xml:id="w1.2" target="a.xml#v2 #nil"/>
    </linkGrp>
  </standOff>
</TEI>"##;

fn seed() -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .expect("kind");

    for (path, xml) in [("a.xml", WIT_A), ("b.xml", WIT_B)] {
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
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("load");
    (dir, db, view)
}

/// The whole point: bind the slot to a grid cell and the rendered
/// page carries both witnesses' text, aligned.
#[test]
fn a_bound_file_driven_slot_paints_the_declared_window() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| {
        page_setup::seed_default(tx.conn(), view)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "syn",
            SlotKind::FileDriven,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .expect("bind");

    let html = db.render_html_for_chunk(view, 0).expect("render");

    assert!(html.contains("alpha one"), "witness A's text: {html}");
    assert!(html.contains("beta one"), "witness B's text: {html}");
    assert!(html.contains("alpha two"), "the second row paints too: {html}");
    // Every column of every row is emitted, including the declared
    // absence — an alignment whose columns shift row to row is not one.
    // Each cell carries its row's `data-alignment`, so two rows across
    // two columns are four.
    assert_eq!(
        html.matches("data-alignment=").count(),
        4,
        "one painted row per declared row, in every column"
    );
    // `datei-driven-cell`, not `data-column=`: the heading row carries that
    // attribute too, one per window column.
    assert_eq!(
        html.matches(r#"class="datei-driven-cell"#).count(),
        4,
        "two rows across two columns, absence included: {html}"
    );
    assert_eq!(
        html.matches(r#"class="datei-driven-col-head"#).count(),
        2,
        "and one heading per column: {html}"
    );
}

/// With no driving file the view renders empty rather than erroring —
/// the state a view sits in between creation and its first load.
#[test]
fn a_driven_view_with_no_driving_file_renders_empty() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )?;
        page_setup::seed_default(tx.conn(), view)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "syn",
            SlotKind::FileDriven,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .expect("configure");

    let html = db.render_html_for_chunk(view, 0);
    assert!(
        html.is_err() || !html.unwrap().contains("datei-driven-cell"),
        "no windows means nothing painted, not an error page"
    );
}

/// The seeded layout and the printed markup are two halves of one
/// contract: every class a seeded rule selects is a class the printer
/// emits, and one rule pins every column by its rank. A renamed
/// class on either side fails here rather than leaving a layout that
/// silently matches nothing.
#[test]
fn every_seeded_layout_rule_selects_classes_the_printer_emits() {
    use datei_store_build::ir::edited_css_seed::{seed_file_driven_layout_rows, FILE_DRIVEN_LAYOUT_GROUP};
    use datei_store_build::ir::view_edited_styles;

    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| {
        page_setup::seed_default(tx.conn(), view)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "syn",
            SlotKind::FileDriven,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        seed_file_driven_layout_rows(tx.conn(), view)
    })
    .expect("bind and seed");
    let html = db.render_html_for_chunk(view, 0).expect("render");
    let rows = db
        .with_lifecycle_tx(|tx| view_edited_styles::list_for_element(tx.conn(), view, FILE_DRIVEN_LAYOUT_GROUP))
        .expect("layout rows")
        .into_iter()
        .collect::<Vec<_>>();
    let selectors: Vec<String> = rows.iter().map(|row| row.selector.clone()).collect();

    // The printer's custom property and the seeded track lists name the
    // same property.
    let style = html
        .split(r#"class="datei-driven""#)
        .nth(1)
        .and_then(|rest| rest.split(r#"style=""#).nth(1))
        .and_then(|rest| rest.split(':').next())
        .expect("the .datei-driven root carries an inline style");
    assert!(style.starts_with("--"), "custom property name: {style}");
    for selector in [".datei-driven-body", ".datei-driven-head"] {
        let row = rows
            .iter()
            .find(|row| row.selector == selector)
            .unwrap_or_else(|| panic!("seeded `{selector}` rule"));
        assert!(
            row.css_body.contains(&format!("var({style})")),
            "`{selector}` must read `{style}`: {}",
            row.css_body
        );
    }

    // A class is emitted when it is a whole token of some `class="…"`.
    let emitted = |class: &str| {
        html.split(r#"class=""#)
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .any(|classes| classes.split(' ').any(|c| c == class))
    };
    for selector in &selectors {
        let classes = selector
            .split('.')
            .skip(1)
            .map(|rest| {
                rest.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                    .next()
                    .unwrap_or("")
            })
            .filter(|class| !class.is_empty());
        for class in classes {
            assert!(
                emitted(class),
                "seeded rule `{selector}` selects `.{class}`, which the printer \
                 never emits: {html}"
            );
        }
    }

    let pins: Vec<&String> = selectors
        .iter()
        .filter(|selector| selector.contains(".datei-driven-col > .datei-driven-cell"))
        .collect();
    assert_eq!(pins.len(), 1, "one pinning rule: {selectors:?}");
    let pin = rows.iter().find(|row| &row.selector == pins[0]).expect("pin row");
    assert!(
        pin.css_body.contains("var(--datei-driven-col"),
        "the pin reads the column's rank: {}",
        pin.css_body
    );
}

/// The hiding half of the contract: the printer marks a hidden column
/// and its heading with a bare `hidden` attribute, and a seeded row
/// selects exactly that attribute and removes the box.
#[test]
fn a_hidden_column_is_marked_the_way_the_seeded_rule_selects() {
    use std::collections::HashMap;
    use std::sync::Arc;

    use datei_store_build::ir::edited_css_seed::{seed_file_driven_layout_rows, FILE_DRIVEN_LAYOUT_GROUP};
    use datei_store_build::ir::view_edited_styles;
    use datei_web::viewer::{HighlightSpec, RequestParams};

    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| {
        page_setup::seed_default(tx.conn(), view)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "syn",
            SlotKind::FileDriven,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        seed_file_driven_layout_rows(tx.conn(), view)
    })
    .expect("bind and seed");
    let params = RequestParams(Arc::new(HashMap::from([("hide".to_string(), "wB".to_string())])));
    let html = db
        .render_html_for_chunk_with_variants(view, 0, &[], &HighlightSpec::default(), &params)
        .expect("render");
    let rows = db
        .with_lifecycle_tx(|tx| view_edited_styles::list_for_element(tx.conn(), view, FILE_DRIVEN_LAYOUT_GROUP))
        .expect("layout rows");

    assert!(
        html.contains(r#"<div class="datei-driven-col" data-column="wB" hidden>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"<span class="datei-driven-col-head" data-column="wB" hidden>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"<div class="datei-driven-col" data-column="wA" style="--datei-driven-col: 1">"#),
        "{html}"
    );
    let hiding = rows
        .iter()
        .find(|row| {
            row.selector.contains(".datei-driven-col[hidden]")
                && row.selector.contains(".datei-driven-col-head[hidden]")
        })
        .unwrap_or_else(|| panic!("a seeded row selecting the hidden attribute: {rows:?}"));
    assert!(hiding.css_body.contains("display: none"), "{}", hiding.css_body);
}
