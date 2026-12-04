//! Container chunking: one chunk per node matching the view's container
//! definition, at any depth, in every bound file — exactly that node's
//! subtree.
//!
//! A split cuts each file into consecutive chunks and every node lands in
//! one. A container takes each occurrence as it stands: what lies between
//! occurrences, before the first and after the last, belongs to no chunk.
//! Everything keyed on a chunk — tables narrowed to it, text slots,
//! milestone carry-in, `?at=` — then works on container chunks unchanged.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::{
    RouteChunk, SlotKind, SlotPickerAttribute, SlotPickerAttributeOp, SplitPathSegment,
};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, SourceFileId, ViewId};
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

// Two books with headings — content a container leaves out. The Psalms
// chapter sits a tier deeper, under a sub-book. `<pb>`s sit inside a
// chapter and between books.
const BIBLE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text>
<front><p>Preface</p></front>
<body>
<div type="book" xml:id="GEN"><head>Genesis</head>
  <div type="chapter" xml:id="GEN.1"><head>Cap. 1.</head><p>one</p><pb n="2"/><p>one more</p></div>
  <div type="chapter" xml:id="GEN.2"><head>Cap. 2.</head><p>two</p></div>
</div>
<pb n="3"/>
<div type="book" xml:id="PSA"><head>Psalms</head>
  <div type="sub-book"><div type="chapter" xml:id="PSA.1"><head>Cap. 1.</head><p>psalm</p></div></div>
</div>
</body>
<back><p>Colophon</p></back>
</text></TEI>"##;

const NO_CHAPTERS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text>
<body><p>No divisions at all.</p></body>
</text></TEI>"##;

fn pred(attr: &str, value: &str) -> SlotPickerAttribute {
    SlotPickerAttribute {
        attr: attr.to_string(),
        op: SlotPickerAttributeOp::Eq,
        value: Some(value.to_string()),
    }
}

struct Fixture {
    db: IrDb,
    view: ViewId,
    files: Vec<SourceFileId>,
    _tmp: TempDir,
}

/// Bind `docs` in order to a container view and give it a page setup
/// with a `main` text slot. `element` + `filter` is the container
/// definition; `None` leaves the view without one.
fn fixture(docs: &[(&str, &str)], def: Option<(&str, Vec<SlotPickerAttribute>)>) -> Fixture {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    let view = db.ensure_view("v").unwrap();
    let mut files = Vec::new();
    for (i, (name, xml)) in docs.iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(name).unwrap(),
                name,
                ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).unwrap();
        files.push(sf);
    }
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"container".into())?;
        if let Some((element, filter)) = &def {
            view_config::set::<String>(tx, view, &ViewConfigKey::ContainerElement, &element.to_string())?;
            view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::ContainerFilterJson,
                &serde_json::to_string(filter).unwrap(),
            )?;
        }
        support::seed_default_with_main_text_slot(tx.conn(), view)
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    Fixture { db, view, files, _tmp: tmp }
}

fn chapters() -> Option<(&'static str, Vec<SlotPickerAttribute>)> {
    Some(("div", vec![pred("type", "chapter")]))
}

impl Fixture {
    fn chunks(&self) -> Vec<RouteChunk> {
        self.db.list_route_map(self.view).unwrap()
    }

    /// One `i64` read, through the lifecycle transaction the IR hands
    /// tests.
    fn query_i64(&mut self, sql: &str, param: rusqlite::types::Value) -> i64 {
        self.db
            .with_lifecycle_tx(|tx| Ok::<i64, IrError>(tx.conn().query_row(sql, [param], |r| r.get(0))?))
            .unwrap()
    }

    fn xml_ids(&self) -> Vec<String> {
        self.chunks()
            .iter()
            .map(|c| self.db.fetch_node(c.root_node_id).unwrap().xml_id.unwrap_or_default())
            .collect()
    }

    fn render(&self, idx: usize) -> String {
        self.db.render_html_for_chunk(self.view, idx).unwrap()
    }

    /// Replace the seeded `main` slot's element.
    fn pick(&mut self, element: &str) {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
                let slot = page_setup::create_slot(
                    tx.conn(),
                    view,
                    "picked",
                    SlotKind::Text,
                    page_setup::SlotFlags::default(),
                    element,
                    None,
                )?;
                page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
                Ok::<(), IrError>(())
            })
            .unwrap();
    }

    /// Replace the seeded `main` slot with a table painting every `<p>`.
    fn place_paragraph_table(&mut self, restrict_to_current_chunk: bool) {
        self.place_p_table(restrict_to_current_chunk, &[r#"[{"type":"node"}]"#]);
    }

    /// Replace the seeded `main` slot with a table whose every `<p>` row
    /// paints one cell per value blob.
    fn place_p_table(&mut self, restrict_to_current_chunk: bool, cells: &[&str]) {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                let table = dt_tables::create_table(tx.conn(), view, "paragraphs")?;
                dt_tables::save_definition(
                    tx.conn(),
                    table,
                    &DtTableDef {
                        name: "paragraphs".into(),
                        containment_path: None,
                        file_ids_json: DtFileSelection::All.to_json(),
                        restrict_to_current_chunk,
                        condition: "true".into(),
                        style_json: None,
                        rows: vec![DtRowDef {
                            name: "p".into(),
                            picker_element: "p".into(),
                            filter_json: None,
                            condition: "true".into(),
                            style_json: None,
                            level: None,
                            cells: cells
                                .iter()
                                .map(|value_json| DtCellDef {
                                    condition: "true".into(),
                                    value_json: Some(value_json.to_string()),
                                    style_json: None,
                                })
                                .collect(),
                        }],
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
                Ok::<(), IrError>(())
            })
            .unwrap();
    }

    fn set_pb_propagation(&mut self) {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                view_config::set::<String>(
                    tx,
                    view,
                    &ViewConfigKey::MilestonePropMode { kind: "pb".into() },
                    &"all".to_string(),
                )?;
                view_config::set::<bool>(tx, view, &ViewConfigKey::MilestonePropCarryIn { kind: "pb".into() }, &true)
            })
            .unwrap();
    }
}

#[test]
fn a_container_chunk_is_exactly_its_nodes_subtree() {
    let f = fixture(&[("b.xml", BIBLE)], chapters());
    assert_eq!(f.xml_ids(), ["GEN.1", "GEN.2", "PSA.1"]);
    for c in f.chunks() {
        let root = f.db.fetch_node(c.root_node_id).unwrap();
        assert_eq!(c.doc_order_end, root.subtree_end, "chunk ends at its subtree end");
    }
}

#[test]
fn the_container_matches_at_any_depth() {
    // PSA.1 sits under a sub-book; the definition names no ancestors.
    let f = fixture(&[("b.xml", BIBLE)], chapters());
    assert!(f.xml_ids().contains(&"PSA.1".to_string()));
}

#[test]
fn content_between_container_chunks_belongs_to_no_chunk() {
    let mut f = fixture(&[("b.xml", BIBLE)], chapters());
    let spans: Vec<(i64, i64)> = f
        .chunks()
        .iter()
        .map(|c| (f.db.fetch_node(c.root_node_id).unwrap().doc_order, c.doc_order_end))
        .collect();
    for text in ["Preface", "Genesis", "Psalms", "Colophon"] {
        let order = f.query_i64("SELECT doc_order FROM nodes WHERE text_value = ?1", text.to_string().into());
        assert!(
            !spans.iter().any(|(s, e)| *s <= order && order <= *e),
            "{text} lies in no chunk"
        );
    }
}

#[test]
fn an_xml_id_predicate_matches_through_the_native_column() {
    let f = fixture(&[("b.xml", BIBLE)], Some(("div", vec![pred("xml:id", "GEN.2")])));
    assert_eq!(f.xml_ids(), ["GEN.2"]);
}

#[test]
fn chunks_follow_bind_order_and_a_file_without_a_match_contributes_none() {
    let mut f = fixture(&[("a.xml", BIBLE), ("b.xml", NO_CHAPTERS), ("c.xml", BIBLE)], chapters());
    let roots: Vec<i64> = f.chunks().iter().map(|c| c.root_node_id.0).collect();
    let files: Vec<i64> = roots
        .into_iter()
        .map(|id| f.query_i64("SELECT source_file_id FROM nodes WHERE id = ?1", id.into()))
        .collect();
    let (a, c) = (f.files[0].0, f.files[2].0);
    assert_eq!(files, [a, a, a, c, c, c]);
}

#[test]
fn nested_matches_give_overlapping_chunks() {
    // Bare `div` matches both books, the sub-book and every chapter.
    let f = fixture(&[("b.xml", BIBLE)], Some(("div", vec![])));
    assert_eq!(f.chunks().len(), 6);
}

#[test]
fn a_node_inside_overlapping_chunks_resolves_to_the_first_in_display_order() {
    let mut f = fixture(&[("b.xml", BIBLE)], Some(("div", vec![])));
    let durable: String =
        f.db.with_lifecycle_tx(|tx| {
            Ok::<String, IrError>(tx.conn().query_row(
                "SELECT n.durable_id FROM nodes n JOIN nodes t ON t.parent_id = n.id \
                 WHERE t.text_value = 'two'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    // The `<p>` of GEN.2 lies in the GEN book chunk (position 0) and the
    // GEN.2 chapter chunk (position 2); the earlier one wins.
    assert_eq!(f.db.resolve_durable_id(f.view, &durable).unwrap(), Some(0));
}

#[test]
fn a_container_view_without_a_definition_has_no_chunks() {
    let f = fixture(&[("b.xml", BIBLE)], None);
    assert!(f.chunks().is_empty());
}

#[test]
fn a_one_segment_containment_path_matches_the_containers_nodes() {
    // The table scope and the picker's subtree query resolve a one-segment
    // path like the container definition, `@xml:id` included.
    let mut f = fixture(&[("b.xml", BIBLE)], chapters());
    let view = f.view;
    let chapter_path = vec![SplitPathSegment {
        name: "div".into(),
        attributes: vec![pred("type", "chapter")],
    }];
    let gen2_path = vec![SplitPathSegment {
        name: "div".into(),
        attributes: vec![pred("xml:id", "GEN.2")],
    }];
    let expected: Vec<(i64, i64)> = f
        .chunks()
        .iter()
        .map(|c| (f.db.fetch_node(c.root_node_id).unwrap().doc_order, c.doc_order_end))
        .collect();
    let (scope, gen2_scope, gen2_names) =
        f.db.with_lifecycle_tx(|tx| {
            let scope = datei_store_build::ir::dt_scope::resolve_scope(
                tx.conn(),
                view,
                None,
                &DtFileSelection::All,
                Some(&chapter_path),
                false,
            )?;
            let gen2_scope = datei_store_build::ir::dt_scope::resolve_scope(
                tx.conn(),
                view,
                None,
                &DtFileSelection::All,
                Some(&gen2_path),
                false,
            )?;
            let names = datei_store_build::ir::query::subtree_element_names_for_path(tx.conn(), view, &gen2_path)?;
            Ok::<_, IrError>((scope, gen2_scope, names))
        })
        .unwrap();
    let got: Vec<(i64, i64)> = scope.iter().map(|r| (r.doc_order_start, r.doc_order_end)).collect();
    assert_eq!(got, expected);
    assert_eq!(gen2_scope.len(), 1);
    assert!(gen2_names.iter().any(|n| n == "head"), "{gen2_names:?}");
}

#[test]
fn milestones_carry_into_a_container_chunk_and_are_replaced_inside_it() {
    let mut f = fixture(&[("b.xml", BIBLE)], chapters());
    f.set_pb_propagation();
    // GEN.1 holds `<pb n="2"/>`: what follows it carries page 2.
    assert!(f.render(0).contains(r#"data-ms-pb-n="2""#));
    // GEN.2 inherits page 2 from inside GEN.1, and the carried-in
    // element is emitted at its top.
    let gen2 = f.render(1);
    assert!(gen2.contains(r#"data-ms-pb-n="2""#), "{gen2}");
    assert!(gen2.contains("<tei-pb"), "carry-in element: {gen2}");
    // PSA.1 inherits the `<pb n="3"/>` between the books.
    assert!(f.render(2).contains(r#"data-ms-pb-n="3""#));
}

#[test]
fn a_table_restricted_to_the_chunk_prints_only_the_chunk() {
    let mut f = fixture(&[("b.xml", BIBLE)], chapters());
    f.place_paragraph_table(true);
    let gen2 = f.render(1);
    assert!(gen2.contains(">two<"), "{gen2}");
    assert!(!gen2.contains(">one<") && !gen2.contains(">psalm<"), "{gen2}");
}

#[test]
fn a_table_ignoring_chunk_boundaries_prints_its_whole_scope() {
    let mut f = fixture(&[("b.xml", BIBLE)], chapters());
    f.place_paragraph_table(false);
    let gen2 = f.render(1);
    for text in [">one<", ">two<", ">psalm<"] {
        assert!(gen2.contains(text), "{text} in {gen2}");
    }
}

#[test]
fn a_text_slot_prints_the_first_match_in_the_chunk_once() {
    let mut f = fixture(&[("b.xml", BIBLE)], chapters());
    f.pick("head");
    let gen2 = f.render(1);
    assert_eq!(gen2.matches("Cap. 2.").count(), 1, "{gen2}");
    assert!(!gen2.contains("Genesis"), "{gen2}");
}

/// Repopulating a container view labels each chunk from the label
/// generator, evaluated against the chunk's container node.
#[test]
fn repopulating_labels_each_container_chunk_from_its_node() {
    use datei_store_build::config::{AttrMode, LabelGenerator, LabelPart, Target};
    const NUMBERED: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<div type="book"><div type="chapter" n="1"><p>a</p></div><div type="chapter" n="2"><p>b</p></div></div>
</body></text></TEI>"##;
    let mut f = fixture(&[("numbered.xml", NUMBERED)], chapters());
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        view_config::set(
            tx,
            view,
            &ViewConfigKey::ViewLabelGenerator,
            &LabelGenerator {
                parts: vec![LabelPart::AttributeRef {
                    target: Target::InScope,
                    attribute: "n".to_string(),
                    mode: AttrMode::Value,
                    regex: None,
                }],
                ..Default::default()
            },
        )?;
        let spec = datei_store_build::ir::view_spec::materialize(tx.conn(), view)?;
        datei_store_build::pipeline::repopulate_layer_b(tx, &spec)
    })
    .unwrap();
    let labels: Vec<String> = f.db.list_chunks_for_tab(view).unwrap().into_iter().map(|r| r.label).collect();
    assert_eq!(labels, ["1", "2"]);
}

const DURABLE_ID_CELL: &str = r#"[{"type":"durable_id"}]"#;
const UNIT_LINK_CELL: &str = r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"text","value":"go"}]}]"#;

/// Each `datei-table-row` of a rendered table: the durable id its first cell
/// prints, and the `href` its second cell's anchor carries (`None` when
/// the cell has no anchor).
fn link_rows(html: &str) -> Vec<(String, Option<String>)> {
    html.split(r#"<div class="datei-table-row"#)
        .skip(1)
        .map(|row| {
            let id_cell = row.split_once("datei-table-cell-p-1\">").unwrap().1;
            let id = id_cell.split_once("</span>").unwrap().0.to_string();
            let href = row
                .split_once("<a href=\"")
                .map(|(_, rest)| rest.split_once('"').unwrap().0.to_string());
            (id, href)
        })
        .collect()
}

#[test]
fn a_unit_link_opens_the_container_chunk_holding_its_node() {
    let mut f = fixture(&[("b.xml", BIBLE)], chapters());
    f.place_p_table(false, &[DURABLE_ID_CELL, UNIT_LINK_CELL]);
    let rows = link_rows(&f.render(0));
    assert_eq!(rows.len(), 6, "every <p> of the file is a row");
    let linked: Vec<&(String, Option<String>)> = rows.iter().filter(|(_, h)| h.is_some()).collect();
    assert_eq!(linked.len(), 4, "the four <p> inside a chapter link");
    for (id, href) in linked {
        let enc = urlencoding::encode(id);
        assert_eq!(href.as_deref(), Some(format!("?at={enc}").as_str()));
    }
}

#[test]
fn a_node_outside_every_container_chunk_has_no_unit_link() {
    let mut f = fixture(&[("b.xml", BIBLE)], chapters());
    f.place_p_table(false, &[DURABLE_ID_CELL, UNIT_LINK_CELL]);
    let rows = link_rows(&f.render(0));
    // Preface (front) and Colophon (back) lie in no chapter.
    assert_eq!(rows.first().unwrap().1, None, "front matter");
    assert_eq!(rows.last().unwrap().1, None, "back matter");
}
