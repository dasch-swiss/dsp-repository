//! Milestone stamping reads only the doc_order range a render covers plus,
//! per kind, the last occurrence before it. These cases pin where such a
//! bounded read could differ from reading the whole file: a seed far before
//! the range, a range that grows down or up as nodes are painted, a clip
//! that ends before the painted events do, generic `<milestone>` units, and
//! one element spelled two ways.

#![allow(clippy::disallowed_methods)]

use std::collections::HashSet;
use std::sync::Arc;

use datei_store_build::ir::driven_grid::{DrivenBandDef, DrivenGridDef};
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, PointerConfig, ViewId};
use datei_web::viewer::driven_printer::render_driven_grid;
use datei_web::viewer::dt_printer::{DtRenderCtx, RequestParams};
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

struct Fixture {
    db: IrDb,
    view: ViewId,
    _tmp: TempDir,
}

/// A view over one TEI body.
struct Setup<'a> {
    /// The element the file is split on; `None` is a view with no chunking.
    split: Option<&'a str>,
    /// Kinds propagating every attribute.
    props: &'a [&'a str],
    /// Kinds re-emitted at a chunk's top.
    carry_in: &'a [&'a str],
    /// A table in the one grid cell: whether it is restricted to the
    /// current chunk, and its rows. `None` is a text slot.
    table: Option<(bool, Vec<DtRowDef>)>,
}

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>{body}</body></text></TEI>"#)
}

fn load(db: &mut IrDb, path: &str, xml: &str) -> datei_store_build::ir::SourceFileId {
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(path).unwrap(),
            path,
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    sf
}

fn build(body: &str, setup: &Setup) -> Fixture {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = load(&mut db, "doc.xml", &tei(body));
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.with_lifecycle_tx(|tx| {
        match setup.split {
            Some(element) => {
                view_config::set(tx, view, &ViewConfigKey::ViewChunking, &"split".to_string())?;
                view_config::set(
                    tx,
                    view,
                    &ViewConfigKey::SplitConfigMode { source_file_id: sf },
                    &"per_element".to_string(),
                )?;
                view_config::set(
                    tx,
                    view,
                    &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
                    &element.to_string(),
                )?;
            }
            None => view_config::set(tx, view, &ViewConfigKey::ViewChunking, &"none".to_string())?,
        }
        for kind in setup.props {
            view_config::set(
                tx,
                view,
                &ViewConfigKey::MilestonePropMode { kind: kind.to_string() },
                &"all".to_string(),
            )?;
        }
        for kind in setup.carry_in {
            view_config::set::<bool>(tx, view, &ViewConfigKey::MilestonePropCarryIn { kind: kind.to_string() }, &true)?;
        }
        match &setup.table {
            None => support::seed_default_with_main_text_slot(tx.conn(), view)?,
            Some((restrict, rows)) => {
                page_setup::seed_default(tx.conn(), view)?;
                let table = dt_tables::create_table(tx.conn(), view, "t")?;
                dt_tables::save_definition(
                    tx.conn(),
                    table,
                    &DtTableDef {
                        name: "t".into(),
                        containment_path: None,
                        file_ids_json: DtFileSelection::All.to_json(),
                        restrict_to_current_chunk: *restrict,
                        condition: "true".into(),
                        style_json: None,
                        rows: rows.clone(),
                    },
                )?;
                let slot = page_setup::create_slot(
                    tx.conn(),
                    view,
                    "table",
                    SlotKind::Table,
                    page_setup::SlotFlags::default(),
                    "",
                    None,
                )?;
                page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
                let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
                page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
            }
        }
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    Fixture { db, view, _tmp: tmp }
}

impl Fixture {
    /// The first chunk whose HTML contains `needle`.
    fn chunk_with(&self, needle: &str) -> String {
        let chunks = self.db.list_route_map(self.view).unwrap();
        (0..chunks.len())
            .map(|idx| self.db.render_html_for_chunk(self.view, idx).unwrap())
            .find(|html| html.contains(needle))
            .unwrap_or_else(|| panic!("no chunk contains {needle}"))
    }
}

/// A row painting every `element` as a node.
fn node_row(name: &str, element: &str) -> DtRowDef {
    DtRowDef {
        name: name.into(),
        picker_element: element.into(),
        filter_json: None,
        condition: "true".into(),
        style_json: None,
        level: None,
        cells: vec![DtCellDef {
            condition: "true".into(),
            value_json: Some(r#"[{"type":"node"}]"#.into()),
            style_json: None,
        }],
    }
}

/// The open tag from `from` to its `>`.
fn tag_at(html: &str, from: usize) -> &str {
    &html[from..from + html[from..].find('>').unwrap()]
}

/// The open tag carrying `data-xml-id="{xml_id}"`.
fn tag_of<'a>(html: &'a str, xml_id: &str) -> &'a str {
    let at = html
        .find(&format!("data-xml-id=\"{xml_id}\""))
        .unwrap_or_else(|| panic!("{xml_id} not painted: {html}"));
    tag_at(html, html[..at].rfind('<').unwrap())
}

/// The value of attribute `name` in an open tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let from = tag.find(&marker)? + marker.len();
    Some(&tag[from..from + tag[from..].find('"')?])
}

/// `data-n` of every `<tei-{element}` open tag, in document order.
fn data_n_of(html: &str, element: &str) -> Vec<String> {
    let open = format!("<tei-{element} ");
    html.match_indices(&open)
        .map(|(at, _)| attr(tag_at(html, at), "data-n").unwrap_or("").to_string())
        .collect()
}

/// Dozens of occurrences of a kind precede a chunk that starts mid-file:
/// the reopened ancestors and the body before the chunk's first
/// occurrence carry the last one before the chunk, and what follows an
/// in-chunk occurrence carries that one.
#[test]
fn a_chunk_far_into_the_file_is_seeded_from_the_last_occurrence_before_it() {
    let mut body = String::from(r#"<div xml:id="d"><pb n="1"/><cb n="c1"/>"#);
    for i in 1..=40 {
        body.push_str(&format!(r#"<lb n="l{i}"/><p>line {i}</p>"#));
    }
    body.push_str(r#"<pb n="2"/><p xml:id="x0">a</p><lb n="in1"/><p xml:id="x1">b</p></div><pb n="3"/><p>c</p>"#);
    let f = build(
        &body,
        &Setup {
            split: Some("pb"),
            props: &["lb", "cb"],
            carry_in: &[],
            table: None,
        },
    );
    let html = f.chunk_with("data-xml-id=\"x0\"");
    let div = tag_at(&html, html.find("<tei-div").unwrap());
    assert_eq!(attr(div, "data-ms-lb-n"), Some("l40"), "{html}");
    assert_eq!(attr(div, "data-ms-cb-n"), Some("c1"), "{html}");
    let x0 = tag_of(&html, "x0");
    assert_eq!(attr(x0, "data-ms-lb-n"), Some("l40"), "{html}");
    assert_eq!(attr(x0, "data-ms-cb-n"), Some("c1"), "{html}");
    let x1 = tag_of(&html, "x1");
    assert_eq!(attr(x1, "data-ms-lb-n"), Some("in1"), "{html}");
    assert_eq!(attr(x1, "data-ms-cb-n"), Some("c1"), "{html}");
}

/// A table restricted to the chunk, with the page turn carried in: the
/// carried `<pb>` paints from before the chunk, then the candidate that
/// opened before the chunk paints over the chunk; each is stamped from the
/// last page turn before where it starts.
#[test]
fn a_chunk_table_stamps_a_carried_candidate_and_paints_the_carried_milestone() {
    let body = r#"<div xml:id="outer"><pb n="1"/><ab xml:id="a0">zero</ab><cb n="c1"/><ab xml:id="a1">one</ab><pb n="2"/><ab xml:id="a2">two</ab><cb n="c2"/><ab xml:id="a3"><hi xml:id="h3">x</hi><pb n="3"/><hi xml:id="h4">y</hi></ab></div>"#;
    let f = build(
        body,
        &Setup {
            split: Some("cb"),
            props: &["pb"],
            carry_in: &["pb"],
            table: Some((true, vec![node_row("page", "pb"), node_row("unit", "div")])),
        },
    );
    let html = f.chunk_with("data-xml-id=\"h4\"");
    // The page row fires for the carried page turn, then the one inside
    // the chunk.
    let page_row = &html[html.find("datei-table-row-page").unwrap()..];
    assert_eq!(data_n_of(page_row, "pb"), ["2", "3"], "{html}");
    assert_eq!(attr(tag_of(&html, "outer"), "data-ms-pb-n"), Some("2"), "{html}");
    assert_eq!(attr(tag_of(&html, "a3"), "data-ms-pb-n"), Some("2"), "{html}");
    assert_eq!(attr(tag_of(&html, "h3"), "data-ms-pb-n"), Some("2"), "{html}");
    assert_eq!(attr(tag_of(&html, "h4"), "data-ms-pb-n"), Some("3"), "{html}");
}

/// A table restricted to a unit of a view split on `<pb>`, whose candidate
/// is a `<div>` spanning several pages, paints from the unit's `<pb>`: the
/// stamping must read to the unit's end, not to the end of the `<pb>`'s
/// own subtree, or a line break inside the unit is never seen.
#[test]
fn a_clipped_candidate_is_stamped_by_the_line_breaks_inside_the_unit() {
    let body = r#"<div xml:id="big"><pb n="1"/><lb n="a1"/><p xml:id="y0">x</p><pb n="2"/><p xml:id="x0">a</p><lb n="b1"/><p xml:id="x1">b</p><lb n="b2"/><p xml:id="x2">c</p><pb n="3"/><lb n="c1"/><p xml:id="x3">d</p></div>"#;
    let f = build(
        body,
        &Setup {
            split: Some("pb"),
            props: &["lb"],
            carry_in: &[],
            table: Some((true, vec![node_row("unit", "div")])),
        },
    );
    let html = f.chunk_with("data-xml-id=\"x1\"");
    assert_eq!(attr(tag_of(&html, "x0"), "data-ms-lb-n"), Some("a1"), "{html}");
    assert_eq!(attr(tag_of(&html, "x1"), "data-ms-lb-n"), Some("b1"), "{html}");
    assert_eq!(attr(tag_of(&html, "x2"), "data-ms-lb-n"), Some("b2"), "{html}");
}

/// Renders a driven window over one file whose cells are the nodes named in
/// `cells`, in that order, through `bands`.
fn render_driven(body: &str, prop_kind: &str, cells: &[&str], bands: Vec<DrivenBandDef>) -> String {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    load(&mut db, "doc.xml", &tei(body));
    let view = db.ensure_view("driven").unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set(
            tx,
            view,
            &ViewConfigKey::MilestonePropMode { kind: prop_kind.into() },
            &"all".to_string(),
        )?;
        let conn = tx.conn();
        conn.execute(
            "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
             VALUES (?1, 'win1', 0, NULL)",
            rusqlite::params![view.0],
        )?;
        conn.execute(
            "INSERT INTO driven_column (view_id, window_id, col_id, sort_index) \
             VALUES (?1, 'win1', 'wA', 0)",
            rusqlite::params![view.0],
        )?;
        datei_store_build::ir::driven_grid_read::rebuild_axis(conn, view)?;
        for (idx, xml_id) in (0_i64..).zip(cells) {
            let alignment = format!("r{idx}");
            conn.execute(
                "INSERT INTO driven_alignment \
                 (view_id, window_id, alignment_id, alignment_idx, kind, type) \
                 VALUES (?1, 'win1', ?2, ?3, 'link', NULL)",
                rusqlite::params![view.0, alignment, idx],
            )?;
            let node: i64 =
                conn.query_row("SELECT id FROM nodes WHERE xml_id = ?1", rusqlite::params![xml_id], |r| {
                    r.get(0)
                })?;
            conn.execute(
                "INSERT INTO driven_cell (view_id, window_id, alignment_id, alignment_idx, \
                 col_idx, pointer_text, node_id) VALUES (?1, 'win1', ?2, ?3, 0, ?4, ?5)",
                rusqlite::params![view.0, alignment, idx, format!("doc.xml#{xml_id}"), node],
            )?;
        }
        Ok::<(), IrError>(())
    })
    .unwrap();

    let def = DrivenGridDef { bands };
    db.with_lifecycle_tx(|tx| {
        let mut emitted = HashSet::new();
        let mut ctx = DtRenderCtx {
            view_id: view,
            chunk_root: None,
            params: RequestParams(Arc::new(Default::default())),
            realisation: &datei_store_build::processing::substitution::RealisationRender::default(),
            emitted_ids: &mut emitted,
            marks: None,
            links: None,
            references: None,
            position: 0,
            carried_suffix: "",
        };
        render_driven_grid(&datei_web::ReadHandle::new(tx.conn()), &def, 0, &mut ctx)
    })
    .unwrap()
}

/// A band whose one cell paints each node.
fn node_band() -> DrivenBandDef {
    DrivenBandDef {
        name: "line".into(),
        guard: "true".into(),
        default_cell: Some(DtCellDef {
            condition: "true".into(),
            value_json: Some(r#"[{"type":"node"}]"#.into()),
            style_json: None,
        }),
        cells: Vec::new(),
    }
}

/// A band whose one cell prints `value_json` where `condition` holds.
fn print_band(name: &str, condition: &str, value_json: &str) -> DrivenBandDef {
    DrivenBandDef {
        name: name.into(),
        guard: "true".into(),
        default_cell: Some(DtCellDef {
            condition: condition.into(),
            value_json: Some(value_json.into()),
            style_json: None,
        }),
        cells: Vec::new(),
    }
}

/// A driven window whose cells lie far apart in one file: each cell is
/// seeded from its own last occurrence, whichever order they paint in.
#[test]
fn driven_cells_far_apart_in_one_file_are_each_seeded_from_before_them() {
    let mut body = String::from(r#"<lb n="first"/><p xml:id="p1">one</p>"#);
    for i in 1..=30 {
        body.push_str(&format!(r#"<lb n="m{i}"/><p>filler {i}</p>"#));
    }
    body.push_str(r#"<p xml:id="p2">two</p><lb n="last"/><p xml:id="p3">three</p>"#);
    // The late cell first, then the early one, then one in between.
    let html = render_driven(&body, "lb", &["p3", "p1", "p2"], vec![node_band()]);
    assert_eq!(attr(tag_of(&html, "p1"), "data-ms-lb-n"), Some("first"), "{html}");
    assert_eq!(attr(tag_of(&html, "p2"), "data-ms-lb-n"), Some("m30"), "{html}");
    assert_eq!(attr(tag_of(&html, "p3"), "data-ms-lb-n"), Some("last"), "{html}");
}

/// The `milestone` value part and the `milestone(…)` condition of a driven
/// cell read the last occurrence before that cell's node, for cells far
/// apart in one file with several occurrences between them, painted late
/// cell first.
#[test]
fn driven_cells_print_the_last_page_turn_before_each_cell() {
    let mut body = String::from(r#"<pb n="a1"/><p xml:id="p1">one</p>"#);
    for i in 1..=25 {
        body.push_str(&format!(r#"<pb n="f{i}"/><p>filler {i}</p>"#));
    }
    body.push_str(r#"<p xml:id="p2">two</p><pb n="g1"/><pb n="g2"/><p xml:id="p3">three</p>"#);
    for i in 1..=25 {
        body.push_str(&format!(r#"<pb n="h{i}"/><p>more {i}</p>"#));
    }
    body.push_str(r#"<p xml:id="p4">four</p>"#);
    let html = render_driven(
        &body,
        "pb",
        &["p4", "p1", "p3", "p2"],
        vec![
            print_band(
                "print",
                "true",
                r#"[{"type":"attribute_ref","attribute":"xml:id"},{"type":"text","value":"@["},{"type":"milestone","kind":"pb","attribute":"n"},{"type":"text","value":"]"}]"#,
            ),
            print_band("test", r#"milestone("pb", "n") == "g2""#, r#"[{"type":"text","value":"HIT"}]"#),
        ],
    );
    assert!(html.contains("p1@[a1]"), "{html}");
    assert!(html.contains("p2@[f25]"), "{html}");
    assert!(html.contains("p3@[g2]"), "{html}");
    assert!(html.contains("p4@[h25]"), "{html}");
    assert_eq!(html.matches("HIT").count(), 1, "{html}");
}

/// Generic `<milestone>` kinds per `@unit`: each unit, and the unit-less
/// kind, is seeded from its own last occurrence before the chunk and
/// replaced by its own in-chunk occurrences; a unit that first appears
/// inside the chunk stamps what follows it. The carried-in elements come
/// in the kinds' sorted order.
#[test]
fn generic_milestone_units_are_seeded_and_carried_in_separately() {
    let body = r#"<div><pb n="1"/><milestone unit="chapter" n="c1"/><milestone unit="verse" n="v1"/><milestone unit="chapter" n="c2"/><milestone n="u1"/><pb n="2"/><p xml:id="x0">a</p><milestone unit="section" n="s1"/><p xml:id="x1">b</p><milestone unit="chapter" n="c3"/><p xml:id="x2">c</p></div>"#;
    let f = build(
        body,
        &Setup {
            split: Some("pb"),
            props: &["milestone", "milestone-chapter", "milestone-verse", "milestone-section"],
            carry_in: &["milestone", "milestone-chapter", "milestone-verse"],
            table: None,
        },
    );
    let html = f.chunk_with("data-xml-id=\"x0\"");
    let ch = "data-ms-milestone-chapter-n";
    let vs = "data-ms-milestone-verse-n";
    let un = "data-ms-milestone-n";
    let sc = "data-ms-milestone-section-n";
    let x0 = tag_of(&html, "x0");
    assert_eq!(attr(x0, ch), Some("c2"), "{html}");
    assert_eq!(attr(x0, vs), Some("v1"), "{html}");
    assert_eq!(attr(x0, un), Some("u1"), "{html}");
    assert_eq!(attr(x0, sc), None, "{html}");
    let x1 = tag_of(&html, "x1");
    assert_eq!(attr(x1, ch), Some("c2"), "{html}");
    assert_eq!(attr(x1, sc), Some("s1"), "{html}");
    let x2 = tag_of(&html, "x2");
    assert_eq!(attr(x2, ch), Some("c3"), "{html}");
    assert_eq!(attr(x2, vs), Some("v1"), "{html}");
    assert_eq!(attr(x2, sc), Some("s1"), "{html}");
    // Carried in: unit-less, chapter, verse; then the chunk's own.
    assert_eq!(data_n_of(&html, "milestone"), ["u1", "c2", "v1", "s1", "c3"], "{html}");
}

/// A unit first seen by a later painted node of a table: the nodes painted
/// before it do not carry it, the ones after do, and the units known from
/// the start keep their values.
#[test]
fn a_milestone_unit_first_seen_by_a_later_cell_stamps_the_cells_after_it() {
    let body = r#"<milestone unit="chapter" n="c0"/><milestone unit="verse" n="v0"/><ab xml:id="ab1">one</ab><milestone unit="chapter" n="c1"/><ab xml:id="ab2"><hi xml:id="h1">a</hi><milestone unit="section" n="s1"/><hi xml:id="h2">b</hi></ab><ab xml:id="ab3">three</ab>"#;
    let f = build(
        body,
        &Setup {
            split: None,
            props: &["milestone-chapter", "milestone-verse", "milestone-section"],
            carry_in: &[],
            table: Some((false, vec![node_row("verse", "ab")])),
        },
    );
    let html = f.db.render_html_for_chunk(f.view, 0).unwrap();
    let ch = "data-ms-milestone-chapter-n";
    let vs = "data-ms-milestone-verse-n";
    let sc = "data-ms-milestone-section-n";
    let ab1 = tag_of(&html, "ab1");
    assert_eq!(attr(ab1, ch), Some("c0"), "{html}");
    assert_eq!(attr(ab1, vs), Some("v0"), "{html}");
    assert_eq!(attr(ab1, sc), None, "{html}");
    let ab2 = tag_of(&html, "ab2");
    assert_eq!(attr(ab2, ch), Some("c1"), "{html}");
    assert_eq!(attr(ab2, sc), None, "{html}");
    assert_eq!(attr(tag_of(&html, "h1"), sc), None, "{html}");
    assert_eq!(attr(tag_of(&html, "h2"), sc), Some("s1"), "{html}");
    let ab3 = tag_of(&html, "ab3");
    assert_eq!(attr(ab3, ch), Some("c1"), "{html}");
    assert_eq!(attr(ab3, vs), Some("v0"), "{html}");
    assert_eq!(attr(ab3, sc), Some("s1"), "{html}");
}

/// A file spelling the page break `PB` and `pb` has two page-break names,
/// processed in byte order (`PB` first). Both are the kind `pb`, so an
/// occurrence of either replaces the page for what follows it. Seeding a
/// chunk takes the last `pb`-spelled occurrence when there is one, else the
/// `PB`-spelled one, and the carried-in elements come in the names' order.
#[test]
fn a_page_break_spelled_two_ways_is_one_kind_with_two_names() {
    let body = r#"<div><cb n="c1"/><PB n="P1"/><pb n="p1"/><PB n="P2"/><cb n="c2"/><p xml:id="x0">a</p><PB n="P3"/><p xml:id="x1">b</p><pb n="p3"/><p xml:id="x2">c</p></div>"#;
    let f = build(
        body,
        &Setup {
            split: Some("cb"),
            props: &["pb"],
            carry_in: &["pb"],
            table: None,
        },
    );
    let html = f.chunk_with("data-xml-id=\"x0\"");
    let pb = "data-ms-pb-n";
    assert_eq!(attr(tag_of(&html, "x0"), pb), Some("p1"), "{html}");
    assert_eq!(attr(tag_of(&html, "x1"), pb), Some("P3"), "{html}");
    assert_eq!(attr(tag_of(&html, "x2"), pb), Some("p3"), "{html}");
    assert_eq!(
        data_n_of(&html.to_lowercase(), "pb"),
        ["P2", "p1", "P3", "p3"].map(str::to_lowercase),
        "{html}"
    );
}

/// A table restricted to a chunk, whose candidates are a `<div>` opened long
/// before the chunk and a paragraph inside it: each prints the last page
/// turn before where it starts, the `<div>`'s from far before the chunk.
#[test]
fn a_chunk_table_prints_the_page_before_a_candidate_that_opened_before_the_chunk() {
    let mut body = String::new();
    for i in 1..=30 {
        body.push_str(&format!(r#"<pb n="f{i}"/><p>filler {i}</p>"#));
    }
    body.push_str(r#"<div xml:id="outer"><pb n="in1"/><p>x</p><pb n="in2"/><ab xml:id="a1">one</ab><pb n="in3"/><ab xml:id="a2">two</ab></div>"#);
    let print = |label: &str| {
        format!(
            r#"[{{"type":"text","value":"{label}@["}},{{"type":"milestone","kind":"pb","attribute":"n"}},{{"type":"text","value":"]"}}]"#
        )
    };
    let mut div_row = node_row("unit", "div");
    div_row.cells[0].value_json = Some(print("div"));
    let mut ab_row = node_row("para", "ab");
    ab_row.cells[0].value_json = Some(print("ab"));
    let f = build(
        &body,
        &Setup {
            split: Some("pb"),
            props: &[],
            carry_in: &[],
            table: Some((true, vec![div_row, ab_row])),
        },
    );
    let html = f.chunk_with("ab@[in2]");
    assert!(html.contains("div@[f30]"), "{html}");
    assert!(html.contains("ab@[in2]"), "{html}");
    assert!(!html.contains("ab@[in3]"), "{html}");
}

/// Generic `<milestone>` units and the unit-less kind, looked up by a
/// table: each kind prints its own last occurrence before the candidate,
/// with several units' occurrences before and between the candidates.
#[test]
fn generic_milestone_kinds_are_printed_per_unit_for_each_candidate() {
    let body = r#"<milestone unit="chapter" n="c1"/><milestone unit="verse" n="v1"/><milestone n="u1"/><ab xml:id="k1">one</ab><milestone unit="chapter" n="c2"/><milestone n="u2"/><milestone unit="section" n="s1"/><ab xml:id="k2">two</ab><milestone unit="verse" n="v2"/><ab xml:id="k3">three</ab>"#;
    let kinds = [
        ("chapter", "milestone-chapter"),
        ("verse", "milestone-verse"),
        ("section", "milestone-section"),
        ("none", "milestone"),
    ];
    let mut value = String::from(r#"[{"type":"attribute_ref","attribute":"xml:id"}"#);
    for (label, kind) in kinds {
        value.push_str(&format!(
            r#",{{"type":"text","value":" {label}="}},{{"type":"milestone","kind":"{kind}","attribute":"n"}}"#
        ));
    }
    value.push(']');
    let mut row = node_row("ab", "ab");
    row.cells[0].value_json = Some(value);
    let f = build(
        body,
        &Setup {
            split: None,
            props: &[],
            carry_in: &[],
            table: Some((false, vec![row])),
        },
    );
    let html = f.db.render_html_for_chunk(f.view, 0).unwrap();
    assert!(html.contains("k1 chapter=c1 verse=v1 section= none=u1"), "{html}");
    assert!(html.contains("k2 chapter=c2 verse=v1 section=s1 none=u2"), "{html}");
    assert!(html.contains("k3 chapter=c2 verse=v2 section=s1 none=u2"), "{html}");
}
