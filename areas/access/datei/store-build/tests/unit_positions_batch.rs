//! `unit_positions_for_nodes` places every node of a view in one pass and
//! must agree, node for node, with the single-node
//! `find_unit_for_durable_id` for every unit model.

use std::collections::HashMap;

use datei_store_build::ir::cross_view::{
    find_unit_for_durable_id, holding_units_with_extents, unit_positions_for_nodes, unit_positions_with_extents,
    NodeTarget, UnitExtents,
};
use datei_store_build::ir::types::{NodeId, SlotPickerAttribute, SlotPickerAttributeOp};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_orders, IrDb, SourceFileId, ViewId};
use tempfile::TempDir;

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

const OTHER: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="B1"/><p>other one</p><pb n="B2"/><p>other two</p>
</body></text></TEI>"##;

struct Project {
    db: IrDb,
    files: Vec<SourceFileId>,
    _tmp: TempDir,
}

/// Load `docs`; nothing is bound to a view yet.
fn project(docs: &[&str]) -> Project {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    let mut files = Vec::new();
    for (i, xml) in docs.iter().enumerate() {
        let name = format!("f{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&name).unwrap(),
                &name,
                ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
        files.push(sf);
    }
    Project { db, files, _tmp: tmp }
}

fn bind(p: &mut Project, view: ViewId, file: usize) {
    p.db.bind_view_file(view, p.files[file], ViewFileKind::Tei, file as i32)
        .unwrap();
}

fn set(p: &mut Project, view: ViewId, key: ViewConfigKey, value: &str) {
    p.db.with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &key, &value.to_string()))
        .unwrap();
}

fn finish_chunked(p: &mut Project, view: ViewId) {
    p.db.rebuild_route_map(view).unwrap();
    p.db.materialise_layer_b_identity(view).unwrap();
}

/// Every element node of the project, as batch targets with its durable id.
fn all_nodes(p: &mut Project) -> Vec<(NodeTarget, String)> {
    p.db.with_lifecycle_tx(|tx| {
        let mut stmt = tx.conn().prepare(
            "SELECT id, source_file_id, doc_order, durable_id, subtree_end FROM nodes \
             WHERE element_name IS NOT NULL AND durable_id IS NOT NULL",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    NodeTarget {
                        node_id: NodeId(r.get(0)?),
                        source_file_id: SourceFileId(r.get(1)?),
                        doc_order: r.get(2)?,
                        subtree_end: r.get(4)?,
                    },
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, datei_store_build::ir::IrError>(rows)
    })
    .unwrap()
}

/// The batch answer for every node equals the single-node answer.
/// Returns the batch map so a test can pin down what it resolved.
fn assert_batch_matches_single(p: &mut Project, view: ViewId) -> HashMap<NodeId, usize> {
    let nodes = all_nodes(p);
    assert!(!nodes.is_empty());
    let targets: Vec<NodeTarget> = nodes.iter().map(|(t, _)| *t).collect();
    let batch =
        p.db.with_lifecycle_tx(|tx| unit_positions_for_nodes(tx.conn(), view, &targets))
            .unwrap();
    for (t, durable_id) in &nodes {
        let single =
            p.db.with_lifecycle_tx(|tx| find_unit_for_durable_id(tx.conn(), view, durable_id))
                .unwrap();
        assert_eq!(
            batch.get(&t.node_id).copied(),
            single,
            "node {} ({durable_id}) disagrees",
            t.node_id.0
        );
    }
    batch
}

fn split_at_pb(p: &mut Project, view: ViewId, file: usize) {
    let sf = p.files[file];
    set(p, view, ViewConfigKey::SplitConfigMode { source_file_id: sf }, "per_element");
    set(p, view, ViewConfigKey::SplitConfigSplitElement { source_file_id: sf }, "pb");
}

#[test]
fn a_split_view_agrees_with_the_single_node_lookup() {
    let mut p = project(&[BIBLE, OTHER]);
    let view = p.db.ensure_view("v").unwrap();
    bind(&mut p, view, 0);
    bind(&mut p, view, 1);
    split_at_pb(&mut p, view, 0);
    split_at_pb(&mut p, view, 1);
    finish_chunked(&mut p, view);
    let batch = assert_batch_matches_single(&mut p, view);
    assert!(batch.values().any(|&i| i > 0), "more than one chunk is hit");
}

#[test]
fn a_container_view_with_overlapping_chunks_agrees() {
    let mut p = project(&[BIBLE, OTHER]);
    let view = p.db.ensure_view("v").unwrap();
    bind(&mut p, view, 0);
    bind(&mut p, view, 1);
    set(&mut p, view, ViewConfigKey::ViewChunking, "container");
    // Every `<div>`: books, sub-books and chapters nest inside each other.
    set(&mut p, view, ViewConfigKey::ContainerElement, "div");
    set(
        &mut p,
        view,
        ViewConfigKey::ContainerFilterJson,
        &serde_json::to_string(&Vec::<SlotPickerAttribute>::new()).unwrap(),
    );
    finish_chunked(&mut p, view);
    let batch = assert_batch_matches_single(&mut p, view);
    let total = all_nodes(&mut p).len();
    assert!(
        !batch.is_empty() && batch.len() < total,
        "some nodes lie in a chunk, others (preface, back matter, the other file) in none"
    );
}

#[test]
fn a_nested_chunk_ordered_before_its_container_wins() {
    let mut p = project(&[BIBLE]);
    let view = p.db.ensure_view("v").unwrap();
    bind(&mut p, view, 0);
    set(&mut p, view, ViewConfigKey::ViewChunking, "container");
    set(&mut p, view, ViewConfigKey::ContainerElement, "div");
    set(
        &mut p,
        view,
        ViewConfigKey::ContainerFilterJson,
        &serde_json::to_string(&Vec::<SlotPickerAttribute>::new()).unwrap(),
    );
    finish_chunked(&mut p, view);

    let node_of = |p: &mut Project, durable_id: &str| -> NodeId {
        p.db.with_lifecycle_tx(|tx| {
            Ok::<_, datei_store_build::ir::IrError>(tx.conn().query_row(
                "SELECT id FROM nodes WHERE durable_id LIKE ?1",
                rusqlite::params![format!("%{durable_id}")],
                |r| Ok(NodeId(r.get(0)?)),
            )?)
        })
        .unwrap()
    };
    let outer = node_of(&mut p, "GEN");
    let inner = node_of(&mut p, "GEN.1");
    let para =
        p.db.with_lifecycle_tx(|tx| {
            Ok::<_, datei_store_build::ir::IrError>(tx.conn().query_row(
                "SELECT n.id FROM nodes n JOIN nodes c ON c.id = ?1 \
                 WHERE n.element_name = 'p' AND n.source_file_id = c.source_file_id \
                   AND n.doc_order > c.doc_order ORDER BY n.doc_order LIMIT 1",
                rusqlite::params![inner.0],
                |r| Ok(NodeId(r.get(0)?)),
            )?)
        })
        .unwrap();
    let orders = |p: &mut Project| {
        let o =
            p.db.with_lifecycle_tx(|tx| chunk_orders::read_for_view(tx.conn(), view))
                .unwrap();
        (o[&outer.0] as usize, o[&inner.0] as usize)
    };

    // The container starts first and is ordered first.
    let (outer_order, inner_order) = orders(&mut p);
    assert!(outer_order < inner_order);
    let batch = assert_batch_matches_single(&mut p, view);
    assert_eq!(batch.get(&para), Some(&outer_order));

    // Swap the two chunks' orders: the nested chunk now precedes its container.
    p.db.with_lifecycle_tx(|tx| {
        chunk_orders::upsert_order(tx.conn(), view, outer, inner_order as i64)?;
        chunk_orders::upsert_order(tx.conn(), view, inner, outer_order as i64)?;
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .unwrap();
    assert_eq!(orders(&mut p), (inner_order, outer_order));
    let batch = assert_batch_matches_single(&mut p, view);
    assert_eq!(
        batch.get(&para),
        Some(&outer_order),
        "a node in both chunks takes the smaller position, the nested chunk's"
    );
}

#[test]
fn a_container_view_resolves_by_the_enclosing_start_tag_not_presence() {
    let mut p = project(&[BIBLE]);
    let view = p.db.ensure_view("v").unwrap();
    bind(&mut p, view, 0);
    set(&mut p, view, ViewConfigKey::ViewChunking, "container");
    set(&mut p, view, ViewConfigKey::ContainerElement, "div");
    set(
        &mut p,
        view,
        ViewConfigKey::ContainerFilterJson,
        &serde_json::to_string(&Vec::<SlotPickerAttribute>::new()).unwrap(),
    );
    finish_chunked(&mut p, view);

    let id_of = |p: &mut Project, sql: &str, xml_id: &str| -> NodeId {
        p.db.with_lifecycle_tx(|tx| {
            Ok::<_, datei_store_build::ir::IrError>(
                tx.conn().query_row(sql, rusqlite::params![xml_id], |r| Ok(NodeId(r.get(0)?)))?,
            )
        })
        .unwrap()
    };
    let by_xml_id = "SELECT id FROM nodes WHERE xml_id = ?1";
    let outer = id_of(&mut p, by_xml_id, "GEN");
    let inner = id_of(&mut p, by_xml_id, "GEN.1");
    let sibling = id_of(&mut p, by_xml_id, "GEN.2");
    let in_inner = id_of(
        &mut p,
        "SELECT n.id FROM nodes n JOIN nodes c ON c.xml_id = ?1 \
         WHERE n.element_name = 'p' AND n.source_file_id = c.source_file_id \
           AND n.doc_order > c.doc_order ORDER BY n.doc_order LIMIT 1",
        "GEN.1",
    );

    let o =
        p.db.with_lifecycle_tx(|tx| chunk_orders::read_for_view(tx.conn(), view))
            .unwrap();
    let (outer_order, inner_order) = (o[&outer.0] as usize, o[&inner.0] as usize);
    p.db.with_lifecycle_tx(|tx| {
        chunk_orders::upsert_order(tx.conn(), view, outer, inner_order as i64)?;
        chunk_orders::upsert_order(tx.conn(), view, inner, outer_order as i64)?;
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .unwrap();

    let batch = assert_batch_matches_single(&mut p, view);
    // The outer div's start tag lies in its own chunk alone; the inner div's
    // start tag and everything inside it lie in both, the nested chunk
    // (now ordered first) winning; the next sibling lies in the outer only.
    assert_eq!(batch.get(&outer), Some(&inner_order));
    assert_eq!(batch.get(&inner), Some(&outer_order));
    assert_eq!(batch.get(&in_inner), Some(&outer_order));
    assert_eq!(batch.get(&sibling), Some(&inner_order));
}

#[test]
fn a_container_view_with_a_filter_agrees() {
    let mut p = project(&[BIBLE]);
    let view = p.db.ensure_view("v").unwrap();
    bind(&mut p, view, 0);
    set(&mut p, view, ViewConfigKey::ViewChunking, "container");
    set(&mut p, view, ViewConfigKey::ContainerElement, "div");
    set(
        &mut p,
        view,
        ViewConfigKey::ContainerFilterJson,
        &serde_json::to_string(&[SlotPickerAttribute {
            attr: "type".to_string(),
            op: SlotPickerAttributeOp::Eq,
            value: Some("chapter".to_string()),
        }])
        .unwrap(),
    );
    finish_chunked(&mut p, view);
    assert_batch_matches_single(&mut p, view);
}

#[test]
fn a_whole_view_places_bound_files_only() {
    let mut p = project(&[BIBLE, OTHER]);
    let view = p.db.ensure_view("v").unwrap();
    bind(&mut p, view, 0);
    set(&mut p, view, ViewConfigKey::ViewChunking, "none");
    p.db.rebuild_route_map(view).unwrap();
    let batch = assert_batch_matches_single(&mut p, view);
    let other = p.files[1];
    let nodes = all_nodes(&mut p);
    assert!(nodes
        .iter()
        .filter(|(t, _)| t.source_file_id == other)
        .all(|(t, _)| !batch.contains_key(&t.node_id)));
    assert!(nodes
        .iter()
        .filter(|(t, _)| t.source_file_id != other)
        .all(|(t, _)| batch.get(&t.node_id) == Some(&0)));
}

#[test]
fn relocation_rows_lower_a_position_in_both_lookups() {
    let mut p = project(&[BIBLE]);
    let view = p.db.ensure_view("v").unwrap();
    bind(&mut p, view, 0);
    split_at_pb(&mut p, view, 0);
    finish_chunked(&mut p, view);

    let before = assert_batch_matches_single(&mut p, view);
    let (last_node, last_pos) = before.iter().max_by_key(|(_, pos)| **pos).map(|(n, pos)| (*n, *pos)).unwrap();
    assert!(last_pos > 0);
    // A node relocated to chunk 0 and another to a later chunk than its
    // own: the earliest wins in both.
    let first_node = all_nodes(&mut p)
        .into_iter()
        .find(|(t, _)| before.get(&t.node_id) == Some(&0))
        .map(|(t, _)| t.node_id)
        .unwrap();
    p.db.with_lifecycle_tx(|tx| {
        for (node, chunk) in [(last_node, 0_i64), (first_node, last_pos as i64)] {
            tx.conn().execute(
                "INSERT INTO slot_relocation_membership (view_id, node_id, chunk_index) \
                 VALUES (?1, ?2, ?3)",
                rusqlite::params![view.0, node.0, chunk],
            )?;
        }
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .unwrap();
    let after = assert_batch_matches_single(&mut p, view);
    assert_eq!(after.get(&last_node), Some(&0));
    assert_eq!(after.get(&first_node), Some(&0));
}

#[test]
fn a_driven_view_without_a_driving_file_places_nothing() {
    let mut p = project(&[BIBLE]);
    let view = p.db.ensure_view("driven").unwrap();
    bind(&mut p, view, 0);
    set(
        &mut p,
        view,
        ViewConfigKey::ViewDisplayUnitKind,
        DisplayUnitKind::FileDriven.as_sql(),
    );
    let batch = assert_batch_matches_single(&mut p, view);
    assert!(batch.is_empty());
}

const DRIVEN_TEI: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body xml:id="body">
<p xml:id="p1">one <persName xml:id="name">Name</persName></p>
<note xml:id="note">a note</note>
<p xml:id="p2">two</p>
<p xml:id="loose">loose</p>
</body></text></TEI>"##;

const UNBOUND_TEI: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p xml:id="unbound">elsewhere</p>
</body></text></TEI>"##;

/// Windows at positions 0, 2 and 4 hold nothing: a declared absence, a
/// missing id and a file bound to no view. `note` is held at 1 and 3.
const DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit><witness xml:id="wA"><abbr>A</abbr></witness></listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp xml:id="w0" domains="#wA"><link xml:id="l0" target="#nil"/></linkGrp>
    <linkGrp xml:id="w1" domains="#wA">
      <link xml:id="l1" target="f0.xml#p1"/><ptr xml:id="t1" target="f0.xml#note"/>
    </linkGrp>
    <linkGrp xml:id="w2" domains="#wA"><link xml:id="l2" target="f0.xml#missing"/></linkGrp>
    <linkGrp xml:id="w3" domains="#wA">
      <link xml:id="l3" target="f0.xml#p2"/><ptr xml:id="t3" target="f0.xml#note"/>
    </linkGrp>
    <linkGrp xml:id="w4" domains="#wA"><link xml:id="l4" target="f1.xml#unbound"/></linkGrp>
  </standOff>
</TEI>"##;

fn driven_project() -> (Project, ViewId) {
    driven_project_of(&[DRIVEN_TEI, UNBOUND_TEI], 1, DRIVING)
}

/// A `file_driven` view over the first `bound` of `docs`.
fn driven_project_of(docs: &[&str], bound: usize, driving: &str) -> (Project, ViewId) {
    let mut p = project(docs);
    let view = p.db.ensure_view("driven").unwrap();
    for file in 0..bound {
        bind(&mut p, view, file);
    }
    set(
        &mut p,
        view,
        ViewConfigKey::ViewDisplayUnitKind,
        DisplayUnitKind::FileDriven.as_sql(),
    );
    p.db.with_lifecycle_tx(|tx| {
        datei_store_build::pipeline::load_driving_file(tx, view, "d.xml", driving)?;
        datei_store_build::ir::driving_file_resolve::resolve(tx.conn(), view)
    })
    .unwrap();
    (p, view)
}

fn by_xml_id(p: &mut Project, xml_id: &str) -> (NodeTarget, String) {
    let id: i64 =
        p.db.with_lifecycle_tx(|tx| {
            Ok::<_, datei_store_build::ir::IrError>(tx.conn().query_row(
                "SELECT id FROM nodes WHERE xml_id = ?1",
                rusqlite::params![xml_id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    all_nodes(p).into_iter().find(|(t, _)| t.node_id.0 == id).unwrap()
}

fn holding(p: &mut Project, view: ViewId, target: NodeTarget, extents: &mut UnitExtents) -> Option<Vec<usize>> {
    p.db.with_lifecycle_tx(|tx| holding_units_with_extents(tx.conn(), view, &[target], extents))
        .unwrap()
        .remove(&target.node_id)
}

#[test]
fn a_node_inside_a_cell_s_subtree_is_held_by_its_window() {
    let (mut p, view) = driven_project();
    let batch = assert_batch_matches_single(&mut p, view);
    for xml_id in ["p1", "name"] {
        let (t, _) = by_xml_id(&mut p, xml_id);
        assert_eq!(batch.get(&t.node_id), Some(&1), "{xml_id}");
    }
}

#[test]
fn a_node_two_windows_hold_lists_both_and_places_at_the_lower() {
    let (mut p, view) = driven_project();
    let (note, durable_id) = by_xml_id(&mut p, "note");
    assert_eq!(holding(&mut p, view, note, &mut UnitExtents::default()), Some(vec![1, 3]));
    let batch = assert_batch_matches_single(&mut p, view);
    assert_eq!(batch.get(&note.node_id), Some(&1));
    let single =
        p.db.with_lifecycle_tx(|tx| find_unit_for_durable_id(tx.conn(), view, &durable_id))
            .unwrap();
    assert_eq!(single, Some(1));
}

#[test]
fn windows_without_resolved_cells_still_count_in_a_window_s_position() {
    let (mut p, view) = driven_project();
    let (p2, _) = by_xml_id(&mut p, "p2");
    let batch = assert_batch_matches_single(&mut p, view);
    assert_eq!(batch.get(&p2.node_id), Some(&3));
}

#[test]
fn a_node_no_resolved_cell_covers_is_absent() {
    let (mut p, view) = driven_project();
    let batch = assert_batch_matches_single(&mut p, view);
    for xml_id in ["loose", "body", "unbound"] {
        let (t, durable_id) = by_xml_id(&mut p, xml_id);
        assert!(!batch.contains_key(&t.node_id), "{xml_id}");
        assert_eq!(holding(&mut p, view, t, &mut UnitExtents::default()), None, "{xml_id}");
        let single =
            p.db.with_lifecycle_tx(|tx| find_unit_for_durable_id(tx.conn(), view, &durable_id))
                .unwrap();
        assert_eq!(single, None, "{xml_id}");
    }
}

const SECOND_TEI: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p xml:id="q1">first</p>
<p xml:id="q2">second</p>
</body></text></TEI>"##;

/// Every window after `w0` points into both files.
const TWO_FILE_DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit><witness xml:id="wA"><abbr>A</abbr></witness></listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp xml:id="w0" domains="#wA"><link xml:id="l0" target="f0.xml#p1"/></linkGrp>
    <linkGrp xml:id="w1" domains="#wA">
      <link xml:id="l1" target="f1.xml#q1"/><ptr xml:id="t1" target="f0.xml#p2"/>
    </linkGrp>
    <linkGrp xml:id="w2" domains="#wA">
      <link xml:id="l2" target="f1.xml#q2"/><ptr xml:id="t2" target="f0.xml#note"/>
    </linkGrp>
  </standOff>
</TEI>"##;

#[test]
fn a_driven_view_over_two_files_numbers_windows_across_both() {
    let (mut p, view) = driven_project_of(&[DRIVEN_TEI, SECOND_TEI], 2, TWO_FILE_DRIVING);
    let batch = assert_batch_matches_single(&mut p, view);
    for (xml_id, window) in [("p1", 0), ("p2", 1), ("q1", 1), ("q2", 2), ("note", 2)] {
        let (t, _) = by_xml_id(&mut p, xml_id);
        assert_eq!(batch.get(&t.node_id), Some(&window), "{xml_id}");
        assert_eq!(
            holding(&mut p, view, t, &mut UnitExtents::default()),
            Some(vec![window]),
            "{xml_id}"
        );
    }
}

#[test]
fn a_relocation_row_moves_no_position_in_a_driven_view() {
    let (mut p, view) = driven_project();
    let (p2, _) = by_xml_id(&mut p, "p2");
    let (loose, _) = by_xml_id(&mut p, "loose");
    p.db.with_lifecycle_tx(|tx| {
        for node in [p2.node_id, loose.node_id] {
            tx.conn().execute(
                "INSERT INTO slot_relocation_membership (view_id, node_id, chunk_index) \
                 VALUES (?1, ?2, 0)",
                rusqlite::params![view.0, node.0],
            )?;
        }
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .unwrap();
    let batch = assert_batch_matches_single(&mut p, view);
    assert_eq!(batch.get(&p2.node_id), Some(&3));
    assert_eq!(batch.get(&loose.node_id), None);
}

#[test]
fn a_chunked_view_holds_a_node_in_the_one_unit_it_is_placed_in() {
    let mut p = project(&[BIBLE, OTHER]);
    let view = p.db.ensure_view("v").unwrap();
    bind(&mut p, view, 0);
    bind(&mut p, view, 1);
    split_at_pb(&mut p, view, 0);
    split_at_pb(&mut p, view, 1);
    finish_chunked(&mut p, view);
    let targets: Vec<NodeTarget> = all_nodes(&mut p).into_iter().map(|(t, _)| t).collect();
    let (held, placed) =
        p.db.with_lifecycle_tx(|tx| {
            let mut extents = UnitExtents::default();
            let held = holding_units_with_extents(tx.conn(), view, &targets, &mut extents)?;
            let placed = unit_positions_with_extents(tx.conn(), view, &targets, &mut extents)?;
            Ok::<_, datei_store_build::ir::IrError>((held, placed))
        })
        .unwrap();
    assert!(placed.values().any(|&i| i > 0));
    let expected: HashMap<NodeId, Vec<usize>> = placed.into_iter().map(|(n, i)| (n, vec![i])).collect();
    assert_eq!(held, expected);
}

#[test]
fn a_driven_view_s_cells_are_read_once_per_extents() {
    let (mut p, view) = driven_project();
    let (note, _) = by_xml_id(&mut p, "note");
    let mut extents = UnitExtents::default();
    assert_eq!(holding(&mut p, view, note, &mut extents), Some(vec![1, 3]));
    p.db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "DELETE FROM driven_cell WHERE view_id = ?1 AND window_id = 'w1'",
            rusqlite::params![view.0],
        )?;
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .unwrap();
    assert_eq!(holding(&mut p, view, note, &mut extents), Some(vec![1, 3]));
    assert_eq!(holding(&mut p, view, note, &mut UnitExtents::default()), Some(vec![3]));
}
