//! Search marks drawn into a file-driven slot: a landing's occurrences as
//! `<mark>`s in the text the driven grid paints, and the render unchanged
//! without them.

#![allow(clippy::disallowed_methods)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use datei_store_build::ir::driven_grid::{DrivenBandDef, DrivenGridDef};
use datei_store_build::ir::dt_tables::DtCellDef;
use datei_store_build::ir::search_query::MarkRange;
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{driving_file, page_setup, IrDb, IrError, ViewId};
use datei_store_build::processing::dom_generator_ir::MarkMap;
use datei_web::presenter::search_page::{mark_map, LandingModel, MarkModel};
use datei_web::viewer::driven_printer::render_driven_grid;
use datei_web::viewer::dt_printer::DtRenderCtx;
use datei_web::viewer::entity_links::EntityLinks;
use datei_web::viewer::{
    render_html_for_chunk_with_links, render_html_for_chunk_with_variants, HighlightSpec, RequestParams,
};
use rusqlite::Connection;
use tempfile::TempDir;

const WIT_A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><ab xml:id="v1">alpha one</ab><ab xml:id="v2">alpha two</ab></body></text></TEI>"#;
const WIT_B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><ab xml:id="v1">beta one</ab></body></text></TEI>"#;

const DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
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

/// A `file_driven` view over two witnesses, its window painted by a
/// file-driven slot.
fn fixture() -> (TempDir, Connection, ViewId) {
    fixture_with(WIT_A, &[])
}

/// [`fixture`] with witness A's TEI `wit_a` and the milestone kinds
/// `propagated` propagating every attribute.
fn fixture_with(wit_a: &str, propagated: &[&str]) -> (TempDir, Connection, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&path).expect("open");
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
    for kind in propagated {
        db.with_lifecycle_tx(|tx| {
            view_config::set(
                tx,
                view,
                &ViewConfigKey::MilestonePropMode { kind: kind.to_string() },
                &"all".to_string(),
            )
        })
        .expect("propagation");
    }
    for (path, xml) in [("a.xml", wit_a), ("b.xml", WIT_B)] {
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
    db.with_lifecycle_tx(|tx| driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("load");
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
    .expect("page setup");
    db.close().expect("close");
    let conn = Connection::open(&path).expect("open");
    (dir, conn, view)
}

fn text_node(conn: &Connection, text: &str) -> i64 {
    conn.query_row("SELECT id FROM nodes WHERE kind = 'text' AND text_value = ?1", [text], |r| {
        r.get(0)
    })
    .expect("text node")
}

fn render(conn: &Connection, view: ViewId, marks: &MarkMap) -> String {
    render_html_for_chunk_with_links(
        &datei_web::ReadHandle::new(conn),
        view,
        0,
        &[],
        &HighlightSpec::default(),
        &RequestParams::default(),
        Some(marks),
        &EntityLinks::default(),
    )
    .expect("render")
}

fn plain(conn: &Connection, view: ViewId) -> String {
    render_html_for_chunk_with_variants(
        &datei_web::ReadHandle::new(conn),
        view,
        0,
        &[],
        &HighlightSpec::default(),
        &RequestParams::default(),
    )
    .expect("render")
}

#[test]
fn a_driven_render_without_marks_is_the_render_with_none() {
    let (_dir, conn, view) = fixture();
    assert_eq!(render(&conn, view, &MarkMap::new()), plain(&conn, view));
}

/// Two occurrences in two columns of one window: each is marked where its
/// column paints it, the requested one focusable.
#[test]
fn hits_in_two_columns_are_marked_in_their_cells() {
    let (_dir, conn, view) = fixture();
    let a = text_node(&conn, "alpha one");
    let b = text_node(&conn, "beta one");
    let occurrence = |id: &str, node: i64, start: usize| MarkModel {
        id: id.into(),
        ranges: vec![MarkRange { node, start, end: start + 3 }],
        approximate: false,
    };
    let marks = mark_map(&LandingModel {
        back_to_results_href: "/proj/search?v=1&q=one".into(),
        marks: vec![occurrence("hit-1-1-1", a, 6), occurrence("hit-2-1-1", b, 5)],
        requested: true,
    });
    let expected = plain(&conn, view)
        .replacen(
            "alpha one",
            r#"alpha <mark class="datei-search-hit" id="hit-1-1-1" tabindex="-1" autofocus>one</mark>"#,
            1,
        )
        .replacen(
            "beta one",
            r#"beta <mark class="datei-search-hit" id="hit-2-1-1">one</mark>"#,
            1,
        );
    assert_eq!(render(&conn, view, &marks), expected);
}

/// One mark of `len` characters from `start` in `node`, with id `id`.
fn one(id: &str, node: i64, start: usize, len: usize) -> MarkModel {
    MarkModel {
        id: id.into(),
        ranges: vec![MarkRange { node, start, end: start + len }],
        approximate: false,
    }
}

fn marks_of(occurrences: Vec<MarkModel>) -> MarkMap {
    mark_map(&LandingModel {
        back_to_results_href: "/proj/search?v=1&q=x".into(),
        marks: occurrences,
        requested: true,
    })
}

/// A grid of `bands` bands, each painting `value` (a value part list) in
/// both columns.
fn grid(bands: usize, value: &str) -> DrivenGridDef {
    let cell = || DtCellDef {
        condition: "true".into(),
        value_json: Some(value.into()),
        style_json: None,
    };
    DrivenGridDef {
        bands: (0..bands)
            .map(|i| DrivenBandDef {
                name: format!("band{i}"),
                guard: "true".into(),
                default_cell: None,
                cells: vec![cell(), cell()],
            })
            .collect(),
    }
}

/// Window 0 painted by `def` under the query `query`, with `marks`.
fn paint(
    conn: &Connection,
    view: ViewId,
    def: &DrivenGridDef,
    query: &[(&str, &str)],
    marks: Option<&MarkMap>,
) -> String {
    let params: HashMap<String, String> = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let mut emitted = HashSet::new();
    let mut ctx = DtRenderCtx {
        view_id: view,
        chunk_root: None,
        params: RequestParams(Arc::new(params)),
        realisation: &datei_store_build::processing::substitution::RealisationRender::default(),
        emitted_ids: &mut emitted,
        marks,
        links: None,
        references: None,
        position: 0,
        carried_suffix: "",
    };
    render_driven_grid(&datei_web::ReadHandle::new(conn), def, 0, &mut ctx).expect("paint")
}

const NODE: &str = r#"[{"type":"node"}]"#;

/// A node two bands paint is marked in both; the hit's id sits on the
/// first.
#[test]
fn a_node_painted_twice_is_marked_twice_with_one_id() {
    let (_dir, conn, view) = fixture();
    let a = text_node(&conn, "alpha one");
    let marks = marks_of(vec![one("hit-1-1-1", a, 6, 3)]);
    let html = paint(&conn, view, &grid(2, NODE), &[], Some(&marks));
    assert_eq!(html.matches(r#"<mark class="datei-search-hit""#).count(), 2);
    assert_eq!(html.matches(r#"id="hit-1-1-1""#).count(), 1);
}

/// Text beside an element the node part excludes is marked in place.
#[test]
fn a_hit_beside_an_excluded_element_is_marked_in_place() {
    let wit_a = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><ab xml:id="v1">alpha <note>skip</note>one</ab><ab xml:id="v2">alpha two</ab></body></text></TEI>"#;
    let (_dir, conn, view) = fixture_with(wit_a, &[]);
    let after = text_node(&conn, "one");
    let def = grid(1, r#"[{"type":"node","exclude":["note"]}]"#);
    let plain = paint(&conn, view, &def, &[], None);
    let marks = marks_of(vec![one("hit-1-2-2", after, 0, 3)]);
    assert_eq!(
        paint(&conn, view, &def, &[], Some(&marks)),
        plain.replacen(
            "one</tei-ab>",
            r#"<mark class="datei-search-hit" id="hit-1-2-2" tabindex="-1" autofocus>one</mark></tei-ab>"#,
            1
        )
    );
}

/// Marked text in a driven cell keeps the milestone stamps of its element.
#[test]
fn marked_text_keeps_its_elements_milestone_stamps() {
    let wit_a = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><pb n="7"/><ab xml:id="v1">alpha one</ab><ab xml:id="v2">alpha two</ab></body></text></TEI>"#;
    let (_dir, conn, view) = fixture_with(wit_a, &["pb"]);
    let a = text_node(&conn, "alpha one");
    let def = grid(1, NODE);
    let plain = paint(&conn, view, &def, &[], None);
    assert!(plain.contains("data-ms-pb-n=\"7\""), "{plain}");
    let marks = marks_of(vec![one("hit-1-1-1", a, 6, 3)]);
    assert_eq!(
        paint(&conn, view, &def, &[], Some(&marks)),
        plain.replacen(
            "alpha one",
            r#"alpha <mark class="datei-search-hit" id="hit-1-1-1" tabindex="-1" autofocus>one</mark>"#,
            1
        )
    );
}

/// A hit in a hidden column is drawn there; the visible column's hit
/// carries its own id, which the page focuses.
#[test]
fn a_hidden_columns_hit_leaves_the_visible_hit_its_id() {
    let (_dir, conn, view) = fixture();
    let a = text_node(&conn, "alpha one");
    let b = text_node(&conn, "beta one");
    let marks = marks_of(vec![one("hit-1-1-1", a, 6, 3), one("hit-2-1-1", b, 5, 3)]);
    let html = paint(&conn, view, &grid(1, NODE), &[("hide", "wA")], Some(&marks));
    let hidden = html
        .find(r#"<div class="datei-driven-col" data-column="wA" hidden>"#)
        .expect("column A, hidden");
    let visible = html.find(r#"data-column="wB" style"#).expect("column B");
    let requested = html
        .find(r#"id="hit-1-1-1" tabindex="-1" autofocus"#)
        .expect("the requested mark");
    let other = html.find(r#"id="hit-2-1-1""#).expect("column B's mark");
    assert!(hidden < requested && requested < visible && visible < other, "{html}");
}
