//! In a view split at `<pb>`, a node is placed in a unit by presence: it is
//! present in a unit iff one of its leaves lies in the unit's range, and it
//! resolves to the lowest display position among the units it is present in.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;

use datei_store_build::ir::cross_view::{find_chunk_for_durable_id, unit_positions_for_nodes, NodeTarget};
use datei_store_build::ir::query::{list_ref_edges_incoming_to_chunk, list_ref_edges_outgoing_from_chunk};
use datei_store_build::ir::types::NodeId;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{
    chunk_orders, page_setup, presence, IrDb, IrError, PointerConfig, SlotKind, SourceFileId, ViewId,
};
use tempfile::TempDir;

use crate::support::render::RenderExt;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>t</title></titleStmt><publicationStmt><p/></publicationStmt><sourceDesc><p/></sourceDesc></fileDesc></teiHeader><text><body><pb n="1"/><div xml:id="A"><head xml:id="hA">Poem A</head><p xml:id="a1">a1</p><p xml:id="a2">a2</p></div><div xml:id="B"><head xml:id="hB"><pb n="2"/>Poem B</head><p xml:id="b1">b1</p><p xml:id="b2">b2</p></div><div xml:id="C"><head xml:id="hC">Poem C</head><p xml:id="c1"><ref xml:id="r1" target="#hA">c1 <pb n="3"/>c1-cont</ref></p><p xml:id="c2">c2</p></div></body><back><p><ref xml:id="r2" target="#hB">see B</ref></p></back></text></TEI>"##;

struct Fixture {
    db: IrDb,
    view: ViewId,
    sf: SourceFileId,
    _tmp: TempDir,
}

fn fixture() -> Fixture {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open");
    db.set_pointer_config(&PointerConfig::PositiveList { attributes: vec!["target".to_string()], elements: None })
        .unwrap();
    let view = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "split", "Split"))
        .expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w.xml").unwrap(),
            "w.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    db.resolve_references().unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"split".into())?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )?;
        Ok::<_, IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    assert_eq!(db.list_route_map(view).unwrap().len(), 3);
    Fixture { db, view, sf, _tmp: tmp }
}

fn node(f: &mut Fixture, xml_id: &str) -> NodeId {
    let sf = f.sf;
    f.db.with_lifecycle_tx(|tx| {
        Ok::<_, IrError>(tx.conn().query_row(
            "SELECT id FROM nodes WHERE source_file_id = ?1 AND xml_id = ?2",
            rusqlite::params![sf.0, xml_id],
            |r| Ok(NodeId(r.get(0)?)),
        )?)
    })
    .unwrap()
}

fn durable_id(f: &mut Fixture, n: NodeId) -> String {
    f.db.with_lifecycle_tx(|tx| {
        Ok::<_, IrError>(
            tx.conn()
                .query_row("SELECT durable_id FROM nodes WHERE id = ?1", [n.0], |r| r.get::<_, String>(0))?,
        )
    })
    .unwrap()
}

fn position(f: &mut Fixture, xml_id: &str) -> Option<usize> {
    let n = node(f, xml_id);
    let id = durable_id(f, n);
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| find_chunk_for_durable_id(tx.conn(), view, &id))
        .unwrap()
}

/// Every element node of the file.
fn element_nodes(f: &mut Fixture) -> Vec<(NodeTarget, String)> {
    let sf = f.sf;
    f.db.with_lifecycle_tx(|tx| {
        let mut stmt = tx.conn().prepare(
            "SELECT id, doc_order, subtree_end, durable_id FROM nodes \
             WHERE source_file_id = ?1 AND element_name IS NOT NULL AND durable_id IS NOT NULL",
        )?;
        let rows = stmt
            .query_map([sf.0], |r| {
                Ok((
                    NodeTarget {
                        node_id: NodeId(r.get(0)?),
                        source_file_id: sf,
                        doc_order: r.get(1)?,
                        subtree_end: r.get(2)?,
                    },
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, IrError>(rows)
    })
    .unwrap()
}

#[test]
fn a_node_resolves_to_the_lowest_unit_it_is_present_in() {
    let mut f = fixture();
    let got: Vec<(&str, Option<usize>)> = ["B", "C", "hB", "c1", "a1", "b1", "hC", "c2"]
        .into_iter()
        .map(|id| (id, position(&mut f, id)))
        .collect();
    assert_eq!(
        got,
        vec![
            ("B", Some(1)),
            ("C", Some(1)),
            ("hB", Some(1)),
            ("c1", Some(1)),
            ("a1", Some(0)),
            ("b1", Some(1)),
            ("hC", Some(1)),
            ("c2", Some(2)),
        ]
    );
}

#[test]
fn a_reordered_unit_changes_the_lowest_display_position() {
    let mut f = fixture();
    let chunks = f.db.list_route_map(f.view).unwrap();
    let (u1, u2) = (chunks[1].root_node_id, chunks[2].root_node_id);
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        chunk_orders::upsert_order(tx.conn(), view, u1, 2)?;
        chunk_orders::upsert_order(tx.conn(), view, u2, 1)?;
        Ok::<_, IrError>(())
    })
    .unwrap();
    // c1 is present in both swapped units; the one now displayed first wins.
    assert_eq!(position(&mut f, "c1"), Some(1));
    assert_eq!(position(&mut f, "hB"), Some(2));
    assert_eq!(position(&mut f, "c2"), Some(1));
    assert_eq!(position(&mut f, "a1"), Some(0));
}

#[test]
fn the_batch_equals_the_single_lookup_for_every_node() {
    let mut f = fixture();
    let nodes = element_nodes(&mut f);
    let targets: Vec<NodeTarget> = nodes.iter().map(|(t, _)| *t).collect();
    let view = f.view;
    let batch =
        f.db.with_lifecycle_tx(|tx| unit_positions_for_nodes(tx.conn(), view, &targets))
            .unwrap();
    for (t, id) in &nodes {
        let single =
            f.db.with_lifecycle_tx(|tx| find_chunk_for_durable_id(tx.conn(), view, id))
                .unwrap();
        assert_eq!(batch.get(&t.node_id).copied(), single, "node {id}");
    }
}

#[test]
fn every_unit_overlapping_a_node_holds_one_of_its_leaves() {
    let mut f = fixture();
    let nodes = element_nodes(&mut f);
    let chunks = f.db.list_route_map(f.view).unwrap();
    let sf = f.sf;
    let extents: Vec<(i64, i64)> = chunks
        .iter()
        .map(|c| {
            let start: i64 =
                f.db.with_lifecycle_tx(|tx| {
                    Ok::<_, IrError>(tx.conn().query_row(
                        "SELECT doc_order FROM nodes WHERE id = ?1",
                        [c.root_node_id.0],
                        |r| r.get(0),
                    )?)
                })
                .unwrap();
            (start, c.doc_order_end)
        })
        .collect();
    let firsts: HashMap<NodeId, i64> =
        f.db.with_lifecycle_tx(|tx| {
            let targets: Vec<_> = nodes.iter().map(|(t, _)| (t.node_id, sf, t.doc_order)).collect();
            presence::first_leaves(tx.conn(), &targets)
        })
        .unwrap();
    assert_eq!(firsts.len(), nodes.len());
    let mut overlaps = 0;
    for (t, id) in &nodes {
        let leaves: Vec<i64> =
            f.db.with_lifecycle_tx(|tx| {
                let mut stmt = tx.conn().prepare(
                    "SELECT doc_order FROM nodes WHERE source_file_id = ?1 \
                     AND doc_order BETWEEN ?2 AND ?3 AND subtree_end = doc_order",
                )?;
                let rows = stmt
                    .query_map(rusqlite::params![sf.0, t.doc_order, t.subtree_end], |r| r.get::<_, i64>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok::<_, IrError>(rows)
            })
            .unwrap();
        let first = firsts[&t.node_id];
        for &(start, end) in &extents {
            if start <= t.subtree_end && end >= first {
                overlaps += 1;
                assert!(
                    leaves.iter().any(|&l| l >= start && l <= end),
                    "unit {start}..{end} overlaps {id} without holding a leaf of it"
                );
            }
        }
    }
    assert!(overlaps >= nodes.len());
}

#[test]
fn a_pointer_target_is_incoming_in_the_unit_holding_its_leaves() {
    let mut f = fixture();
    let (ha, hb) = (node(&mut f, "hA"), node(&mut f, "hB"));
    let (r1, r2) = (node(&mut f, "r1"), node(&mut f, "r2"));
    let chunks = f.db.list_route_map(f.view).unwrap();
    let view = f.view;
    let mut incoming = |idx: usize| {
        let root = chunks[idx].root_node_id;
        f.db.with_lifecycle_tx(|tx| list_ref_edges_incoming_to_chunk(tx.conn(), view, root))
            .unwrap()
    };
    let (u0, u1, u2) = (incoming(0), incoming(1), incoming(2));
    assert_eq!(u0, vec![(r1, ha)]);
    assert_eq!(u1, vec![(r2, hb)]);
    assert_eq!(u2, Vec::new());
}

#[test]
fn a_pointer_source_straddling_a_cut_is_outgoing_in_every_unit_holding_its_leaves() {
    let mut f = fixture();
    let (r1, r2) = (node(&mut f, "r1"), node(&mut f, "r2"));
    let (ha, hb) = (node(&mut f, "hA"), node(&mut f, "hB"));
    let chunks = f.db.list_route_map(f.view).unwrap();
    let view = f.view;
    let mut outgoing = |idx: usize| {
        let root = chunks[idx].root_node_id;
        f.db.with_lifecycle_tx(|tx| list_ref_edges_outgoing_from_chunk(tx.conn(), view, root))
            .unwrap()
    };
    let (u0, u1, u2) = (outgoing(0), outgoing(1), outgoing(2));
    assert_eq!(u0, Vec::new());
    assert_eq!(u1, vec![(r1, ha)]);
    assert_eq!(u2, vec![(r1, ha), (r2, hb)]);
}

#[test]
fn a_container_chunk_does_not_count_an_ancestor_of_its_root() {
    const NESTED: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><div xml:id="O"><head>O</head><div xml:id="I"><p>inner</p></div><p><ref xml:id="r" target="#O">see O</ref></p></div></body></text></TEI>"##;
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    db.set_pointer_config(&PointerConfig::PositiveList { attributes: vec!["target".to_string()], elements: None })
        .unwrap();
    let view = db
        .with_lifecycle_tx(|tx| {
            datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "container", "Container")
        })
        .unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("n.xml").unwrap(),
            "n.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, NESTED, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"container".into())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::ContainerElement, &"div".into())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::ContainerFilterJson, &"[]".into())?;
        Ok::<_, IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();

    let id_of = |db: &mut IrDb, xml_id: &str| -> NodeId {
        db.with_lifecycle_tx(|tx| {
            Ok::<_, IrError>(tx.conn().query_row(
                "SELECT id FROM nodes WHERE source_file_id = ?1 AND xml_id = ?2",
                rusqlite::params![sf.0, xml_id],
                |r| Ok(NodeId(r.get(0)?)),
            )?)
        })
        .unwrap()
    };
    let (o, i, r) = (id_of(&mut db, "O"), id_of(&mut db, "I"), id_of(&mut db, "r"));
    let mut incoming = |root: NodeId| {
        db.with_lifecycle_tx(|tx| list_ref_edges_incoming_to_chunk(tx.conn(), view, root))
            .unwrap()
    };
    assert_eq!(incoming(i), Vec::new());
    assert_eq!(incoming(o), vec![(r, o)]);
}

// ---------------------------------------------------------------------
// Rendering: a unit is the source tree reconstructed over its range.
// ---------------------------------------------------------------------

/// A full TEI around `text`, with a minimal header.
fn tei(text: &str) -> String {
    format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>t</title></titleStmt><publicationStmt><p>p</p></publicationStmt><sourceDesc><p>s</p></sourceDesc></fileDesc></teiHeader><text>{text}</text></TEI>"#
    )
}

const SHAPES: [(&str, &str); 5] = [
    (
        "between",
        r#"<body><pb n="1"/><p>a</p><pb n="2"/><p>b</p></body><back><p>note</p></back>"#,
    ),
    (
        "in_div",
        r#"<body><div><pb n="1"/><p>a</p></div><div><pb n="2"/><p>b</p></div></body>"#,
    ),
    (
        "in_head",
        r#"<body><div><head><pb n="1"/>H1</head><p>a</p></div><div><head><pb n="2"/>H2</head><p>b</p></div></body>"#,
    ),
    ("mid_p", r#"<body><pb n="1"/><p>a <hi>b <pb n="2"/>c</hi> d</p><p>e</p></body>"#),
    (
        "preamble",
        r#"<front><p>title page</p></front><body><div><head><pb n="1"/>H1</head><p>a</p></div></body>"#,
    ),
];

fn shape_xml(name: &str) -> String {
    tei(SHAPES.iter().find(|(n, _)| *n == name).expect("shape").1)
}

/// How a test configures the view the fixture builds.
#[derive(Clone)]
struct Setup {
    picker: &'static str,
    flags: page_setup::SlotFlags,
    /// `granularity.preamble_as_separate_chunk`.
    separate: bool,
    /// `None`: split at `<pb>`; `Some(path)`: split on that containment path.
    split_path: Option<Vec<datei_store_build::config::SplitSegment>>,
    pointers: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            picker: "text",
            flags: page_setup::SlotFlags::default(),
            separate: false,
            split_path: None,
            pointers: false,
        }
    }
}

/// A view over one file with a single `main` text slot.
struct Shape {
    db: IrDb,
    view: ViewId,
    sf: SourceFileId,
    _tmp: TempDir,
}

fn build(xml: &str, setup: &Setup) -> Shape {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open");
    if setup.pointers {
        db.set_pointer_config(&PointerConfig::PositiveList { attributes: vec!["target".to_string()], elements: None })
            .unwrap();
    }
    let view = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "shape", "Shape"))
        .expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w.xml").unwrap(),
            "w.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    db.resolve_references().unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"split".into())?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        match &setup.split_path {
            None => view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
                &"pb".to_string(),
            )?,
            Some(path) => view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::SplitConfigSplitPath { source_file_id: sf },
                &serde_json::to_string(path).unwrap(),
            )?,
        }
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &setup.separate)?;
        let conn = tx.conn();
        page_setup::ensure_grid(conn, view)?;
        let item = page_setup::add_first_row(conn, view)?;
        let slot = page_setup::create_slot(conn, view, "main", SlotKind::Text, setup.flags, setup.picker, None)?;
        page_setup::bind_item_to_slot(conn, item, Some(slot))?;
        Ok::<_, IrError>(())
    })
    .expect("configure");
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    Shape { db, view, sf, _tmp: tmp }
}

impl Shape {
    fn with_conn<T>(&mut self, f: impl FnOnce(&rusqlite::Connection) -> T) -> T {
        self.db.with_lifecycle_tx(|tx| Ok::<_, IrError>(f(tx.conn()))).unwrap()
    }

    /// The durable id of the element with `xml:id` `xml_id`.
    fn durable(&mut self, xml_id: &str) -> String {
        let sf = self.sf;
        self.with_conn(|c| {
            c.query_row(
                "SELECT durable_id FROM nodes WHERE source_file_id = ?1 AND xml_id = ?2",
                rusqlite::params![sf.0, xml_id],
                |r| r.get(0),
            )
            .unwrap()
        })
    }

    fn units(&self) -> usize {
        self.db.list_route_map(self.view).unwrap().len()
    }

    fn html(&self, unit: usize) -> String {
        self.db
            .render_html_for_chunk(self.view, unit)
            .unwrap_or_else(|e| panic!("render unit {unit}: {e}"))
    }

    /// The skeleton of every unit, in order.
    fn skeletons(&self) -> Vec<String> {
        (0..self.units()).map(|u| skeleton(&self.html(u))).collect()
    }
}

/// The structure of rendered HTML as a compact string: `<name>` / `</name>`
/// per `tei-name` element, `<name/>` for an empty one, ` n="…"` for a
/// `data-n`, the trimmed text runs between tags. The teiHeader is dropped.
fn skeleton(html: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut open: Vec<String> = Vec::new();
    // Index into `out` of the last Open, to collapse it when it closes empty.
    let mut last_open: Option<usize> = None;
    let mut header_depth = 0usize;
    let mut rest = html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            push_text(&mut out, &mut last_open, header_depth, rest);
            break;
        };
        push_text(&mut out, &mut last_open, header_depth, &rest[..lt]);
        let gt = rest[lt..].find('>').expect("unterminated tag") + lt;
        let tag = &rest[lt + 1..gt];
        rest = &rest[gt + 1..];
        let (closing, tag) = match tag.strip_prefix('/') {
            Some(t) => (true, t),
            None => (false, tag),
        };
        let name_end = tag.find([' ', '/']).unwrap_or(tag.len());
        let Some(name) = tag[..name_end].strip_prefix("tei-") else {
            continue;
        };
        let name = match name {
            "tei" => "TEI",
            "teiheader" => "teiHeader",
            other => other,
        };
        if header_depth > 0 {
            header_depth = if closing { header_depth - 1 } else { header_depth + 1 };
            continue;
        }
        if name == "teiHeader" && !closing {
            header_depth = 1;
            continue;
        }
        if closing {
            assert_eq!(open.pop().as_deref(), Some(name), "balanced");
            match last_open.take() {
                Some(i) => {
                    let open = &out[i];
                    out[i] = format!("{}/>", open.trim_end_matches('>'));
                }
                None => out.push(format!("</{name}>")),
            }
        } else {
            let n = attr_of(tag, "data-n").map(|v| format!(r#" n="{v}""#)).unwrap_or_default();
            out.push(format!("<{name}{n}>"));
            open.push(name.to_string());
            last_open = Some(out.len() - 1);
        }
    }
    out.concat()
}

fn push_text(out: &mut Vec<String>, last_open: &mut Option<usize>, header_depth: usize, text: &str) {
    let t = text.trim();
    if t.is_empty() || header_depth > 0 {
        return;
    }
    *last_open = None;
    out.push(t.to_string());
}

/// The value of attribute `name` in the tag text `tag`.
fn attr_of<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let at = tag.find(&key)? + key.len();
    let len = tag[at..].find('"')?;
    Some(&tag[at..at + len])
}

/// The tag text (between `<` and `>`) of every element named `tei-{name}`.
fn tags_of<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<tei-{name}");
    html.match_indices(&open)
        .filter_map(|(at, _)| {
            let after = &html[at + open.len()..];
            matches!(after.chars().next(), Some(' ' | '>')).then(|| {
                let end = html[at..].find('>').unwrap();
                &html[at + 1..at + end]
            })
        })
        .collect()
}

/// The skeletons of each shape, merged then separate: `(shape, merged,
/// separate)`.
const SHAPE_SKELETONS: [(&str, &[&str], &[&str]); 5] = [
    (
        "between",
        &[
            r#"<TEI><text><body><pb n="1"/><p>a</p></body></text></TEI>"#,
            r#"<text><body><pb n="2"/><p>b</p></body><back><p>note</p></back></text>"#,
        ],
        &[
            "",
            r#"<text><body><pb n="1"/><p>a</p></body></text>"#,
            r#"<text><body><pb n="2"/><p>b</p></body><back><p>note</p></back></text>"#,
        ],
    ),
    (
        "in_div",
        &[
            r#"<TEI><text><body><div><pb n="1"/><p>a</p></div></body></text></TEI>"#,
            r#"<text><body><div><pb n="2"/><p>b</p></div></body></text>"#,
        ],
        &[
            "",
            r#"<text><body><div><pb n="1"/><p>a</p></div></body></text>"#,
            r#"<text><body><div><pb n="2"/><p>b</p></div></body></text>"#,
        ],
    ),
    (
        "in_head",
        &[
            r#"<TEI><text><body><div><head><pb n="1"/>H1</head><p>a</p></div></body></text></TEI>"#,
            r#"<text><body><div><head><pb n="2"/>H2</head><p>b</p></div></body></text>"#,
        ],
        &[
            "",
            r#"<text><body><div><head><pb n="1"/>H1</head><p>a</p></div></body></text>"#,
            r#"<text><body><div><head><pb n="2"/>H2</head><p>b</p></div></body></text>"#,
        ],
    ),
    (
        "mid_p",
        &[
            r#"<TEI><text><body><pb n="1"/><p>a<hi>b</hi></p></body></text></TEI>"#,
            r#"<text><body><p><hi><pb n="2"/>c</hi>d</p><p>e</p></body></text>"#,
        ],
        &[
            "",
            r#"<text><body><pb n="1"/><p>a<hi>b</hi></p></body></text>"#,
            r#"<text><body><p><hi><pb n="2"/>c</hi>d</p><p>e</p></body></text>"#,
        ],
    ),
    (
        "preamble",
        &[
            r#"<TEI><text><front><p>title page</p></front><body><div><head><pb n="1"/>H1</head><p>a</p></div></body></text></TEI>"#,
        ],
        &[
            r#"<TEI><text><front><p>title page</p></front></text></TEI>"#,
            r#"<text><body><div><head><pb n="1"/>H1</head><p>a</p></div></body></text>"#,
        ],
    ),
];

#[test]
fn a_body_slot_over_poems_reopens_only_what_the_source_has_open() {
    let on = build(FIXTURE, &Setup { picker: "body", pointers: true, ..Setup::default() });
    assert_eq!(
        on.skeletons(),
        vec![
            r#"<TEI><text><body><pb n="1"/><div><head>Poem A</head><p>a1</p><p>a2</p></div></body></text></TEI>"#,
            r#"<body><div><head><pb n="2"/>Poem B</head><p>b1</p><p>b2</p></div><div><head>Poem C</head><p><ref>c1</ref></p></div></body>"#,
            r#"<body><div><p><ref><pb n="3"/>c1-cont</ref></p><p>c2</p></div></body>"#,
        ]
    );
}

#[test]
fn without_dom_equivalence_no_element_is_emitted_that_the_source_closes_before_it_opens() {
    let off = build(
        FIXTURE,
        &Setup {
            picker: "body",
            flags: page_setup::SlotFlags { dom_equivalent: false, ..page_setup::SlotFlags::default() },
            pointers: true,
            ..Setup::default()
        },
    );
    assert_eq!(
        off.skeletons()[1],
        r#"<pb n="2"/>Poem B<p>b1</p><p>b2</p><div><head>Poem C</head><p><ref>c1</ref></p></div>"#
    );
}

#[test]
fn each_shape_renders_its_units_as_the_source_tree_over_their_range() {
    for (name, merged, separate) in SHAPE_SKELETONS {
        for (is_separate, expected) in [(false, merged), (true, separate)] {
            let view = build(&shape_xml(name), &Setup { separate: is_separate, ..Setup::default() });
            assert_eq!(view.skeletons(), expected, "{name}, preamble separate: {is_separate}");
        }
    }
}

#[test]
fn a_paragraph_holding_two_pbs_is_present_in_all_three_units_with_one_durable_id() {
    let xml = tei(r#"<body><pb n="1"/><p xml:id="x">a <pb n="2"/>b <pb n="3"/>c</p></body>"#);
    let mut view = build(&xml, &Setup::default());
    let durable = view.durable("x");
    assert_eq!(view.units(), 3);
    let ids: Vec<Vec<String>> = (0..3)
        .map(|u| {
            let html = view.html(u);
            tags_of(&html, "p")
                .into_iter()
                .filter_map(|t| attr_of(t, "id").map(str::to_owned))
                .collect()
        })
        .collect();
    assert_eq!(ids, vec![vec![durable]; 3]);
}

/// The trimmed text runs of a rendered unit, in order.
fn texts(html: &str) -> Vec<String> {
    html.split('<')
        .filter_map(|part| part.split_once('>').map(|(_, text)| text.trim()))
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_text_run_of_a_file_is_emitted_in_exactly_one_unit() {
    for (name, _) in SHAPES {
        for separate in [false, true] {
            let mut view = build(&shape_xml(name), &Setup { separate, ..Setup::default() });
            let sf = view.sf;
            let mut in_file: Vec<String> = view.with_conn(|conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT text_value FROM nodes WHERE source_file_id = ?1 AND kind = 'text' \
                         AND doc_order > (SELECT subtree_end FROM nodes WHERE source_file_id = ?1 \
                                          AND element_name = 'teiHeader')",
                    )
                    .unwrap();
                let rows = stmt
                    .query_map([sf.0], |r| r.get::<_, String>(0))
                    .unwrap()
                    .map(|t| t.unwrap().trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect();
                rows
            });
            let mut emitted: Vec<String> = (0..view.units()).flat_map(|u| texts(&view.html(u))).collect();
            in_file.sort();
            emitted.sort();
            assert_eq!(emitted, in_file, "{name}, preamble separate: {separate}");
        }
    }
}

#[test]
fn an_ancestor_picker_reopens_the_chain_from_the_picker_down() {
    let view = build(&shape_xml("in_head"), &Setup { picker: "div", ..Setup::default() });
    assert_eq!(view.skeletons()[1], r#"<div><head><pb n="2"/>H2</head><p>b</p></div>"#);
}

#[test]
fn a_tei_picker_renders_the_first_unit_whole_and_closes_at_its_end() {
    let view = build(&shape_xml("between"), &Setup { picker: "TEI", ..Setup::default() });
    assert_eq!(
        view.skeletons(),
        vec![
            r#"<TEI><text><body><pb n="1"/><p>a</p></body></text></TEI>"#,
            r#"<TEI><text><body><pb n="2"/><p>b</p></body><back><p>note</p></back></text></TEI>"#,
        ]
    );
}

#[test]
fn an_at_link_to_a_head_lands_on_the_unit_that_carries_it() {
    let mut view = build(FIXTURE, &Setup { pointers: true, ..Setup::default() });
    let (head_b, head_c) = (view.durable("hB"), view.durable("hC"));
    let v = view.view;
    let landed = view.with_conn(|c| find_chunk_for_durable_id(c, v, &head_b).unwrap());
    assert_eq!(landed, Some(1));
    let html = view.html(1);
    let heads: Vec<Option<&str>> = tags_of(&html, "head").into_iter().map(|t| attr_of(t, "id")).collect();
    assert_eq!(heads, vec![Some(head_b.as_str()), Some(head_c.as_str())]);
}

fn seg(name: &str) -> datei_store_build::config::SplitSegment {
    datei_store_build::config::SplitSegment { name: name.to_string(), attributes: Vec::new() }
}

#[test]
fn an_enclosing_division_ending_inside_a_structural_unit_closes_there() {
    let xml = tei(
        r#"<body><div><head>O</head><div><p>i1</p></div><div><p>i2</p></div><p>tail</p></div><div><p>other</p></div></body>"#,
    );
    let view = build(
        &xml,
        &Setup {
            split_path: Some(vec![seg("text"), seg("body"), seg("div"), seg("div")]),
            ..Setup::default()
        },
    );
    assert_eq!(
        view.skeletons(),
        vec![
            "<TEI><text><body><div><head>O</head><div><p>i1</p></div></div></body></text></TEI>",
            "<text><body><div><div><p>i2</p></div><p>tail</p></div><div><p>other</p></div></body></text>",
        ]
    );
}

#[test]
fn a_structural_unit_holding_only_start_tags_renders_an_empty_cell() {
    // Every `div` is a boundary, so the unit from the outer `div` to the
    // inner one holds the outer start tag and no leaf.
    let xml = tei(r#"<body><div><div><p>a</p></div></div></body>"#);
    let view = build(&xml, &Setup { split_path: Some(vec![seg("div")]), ..Setup::default() });
    assert_eq!(
        view.skeletons(),
        vec!["", "<text><body><div><div><p>a</p></div></div></body></text>"]
    );
}

/// A value-variant on `div` labelled `L` plus the sibling counter, placed at `at`.
fn div_label(at: datei_store_build::config::InjectAt) -> Vec<datei_store_build::ir::view_spec::ValueVariant> {
    use datei_store_build::config::{LabelGenerator, LabelPart};
    vec![datei_store_build::ir::view_spec::ValueVariant {
        selector: datei_store_build::processing::selector_match::parse("tei-div").unwrap(),
        label_generator: LabelGenerator {
            parts: vec![LabelPart::Text { value: "L".to_string() }, LabelPart::Counter],
            inject_at: at,
        },
        order_idx: 0,
    }]
}

/// The text of every injected label in `html`, in order.
fn injected(html: &str) -> Vec<String> {
    html.split(r#"<datei-label class="datei-label">"#)
        .skip(1)
        .map(|rest| rest[..rest.find("</datei-label>").unwrap()].to_owned())
        .collect()
}

#[test]
fn a_reopened_element_gets_its_label_without_a_counter_and_its_end_label_before_its_close() {
    let view = build(FIXTURE, &Setup { picker: "body", pointers: true, ..Setup::default() });
    let html = view
        .db
        .render_html_for_chunk_with_variants(
            view.view,
            1,
            &div_label(datei_store_build::config::InjectAt::End),
            &datei_web::viewer::HighlightSpec::default(),
            &datei_web::viewer::RequestParams::default(),
        )
        .unwrap();
    // `div B` is open at the unit's first leaf: no counter. `div C` starts
    // in the unit and is the first `div` the unit counts.
    assert_eq!(injected(&html), vec!["L", "L1"]);
    // B's label sits right before B's close, which precedes C's open.
    let (b2, rest) = html.split_once("b2</tei-p>").unwrap();
    assert!(b2.ends_with('>'));
    assert!(
        rest.starts_with(r#"<datei-label class="datei-label">L</datei-label></tei-div><tei-div id=""#),
        "{rest}"
    );
}

#[test]
fn a_carried_in_milestone_sits_at_the_top_of_the_innermost_reopened_element() {
    let xml = tei(
        r#"<body><div><head><pb n="1"/>H1</head><cb n="c"/><p>a</p></div><div><head><pb n="2"/>H2</head><p>b</p></div></body>"#,
    );
    let mut view = build(&xml, &Setup::default());
    let v = view.view;
    view.db
        .with_lifecycle_tx(|tx| {
            view_config::set::<bool>(tx, v, &ViewConfigKey::MilestonePropCarryIn { kind: "cb".to_string() }, &true)
        })
        .unwrap();
    assert_eq!(
        view.skeletons(),
        vec![
            r#"<TEI><text><body><div><head><pb n="1"/>H1</head><cb n="c"/><p>a</p></div></body></text></TEI>"#,
            r#"<text><body><div><head><cb n="c"/><pb n="2"/>H2</head><p>b</p></div></body></text>"#,
        ]
    );
}

#[test]
fn a_ref_filtered_slot_stays_balanced_when_the_reopened_chain_closes_mid_unit() {
    let xml = tei(
        r##"<body><pb n="1"/><div xml:id="D"><p xml:id="k1">keep</p><pb n="2"/><p xml:id="k2"><ref xml:id="r" target="#k3">see</ref></p></div><div xml:id="E"><p xml:id="k3">three</p></div></body>"##,
    );
    let view = build(
        &xml,
        &Setup {
            flags: page_setup::SlotFlags {
                keep_only_targets_of_chunk_refs: true,
                ..page_setup::SlotFlags::default()
            },
            pointers: true,
            ..Setup::default()
        },
    );
    // Unit 1 reopens `div D`, which closes before `div E`; the reference
    // from unit 1 targets a paragraph of `E`.
    assert_eq!(view.skeletons()[1], "<text><body><div/><div><p>three</p></div></body></text>");
}

#[test]
fn a_space_at_a_divisions_start_leaves_it_out_of_the_earlier_unit() {
    let xml = tei(r#"<body><pb n="1"/><div> <head><pb n="2"/>H</head></div></body>"#);
    let view = build(&xml, &Setup::default());
    assert_eq!(
        view.skeletons(),
        vec![
            r#"<TEI><text><body><pb n="1"/></body></text></TEI>"#,
            r#"<text><body><div><head><pb n="2"/>H</head></div></body></text>"#,
        ]
    );
}

#[test]
fn two_chain_elements_closing_at_once_leave_the_unit_balanced() {
    let xml = tei(r#"<body><pb n="1"/><p><hi>a <pb n="2"/>c</hi></p><p>e</p></body>"#);
    let view = build(&xml, &Setup::default());
    assert_eq!(
        view.skeletons(),
        vec![
            r#"<TEI><text><body><pb n="1"/><p><hi>a</hi></p></body></text></TEI>"#,
            r#"<text><body><p><hi><pb n="2"/>c</hi></p><p>e</p></body></text>"#,
        ]
    );
}

#[test]
fn a_chain_elements_start_label_precedes_the_carried_in_element() {
    let xml = tei(r#"<body><div><pb n="1"/><cb n="c"/><p>a</p><pb n="2"/><p>b</p></div></body>"#);
    let mut view = build(&xml, &Setup::default());
    let v = view.view;
    view.db
        .with_lifecycle_tx(|tx| {
            view_config::set::<bool>(tx, v, &ViewConfigKey::MilestonePropCarryIn { kind: "cb".to_string() }, &true)
        })
        .unwrap();
    let html = view
        .db
        .render_html_for_chunk_with_variants(
            view.view,
            1,
            &div_label(datei_store_build::config::InjectAt::Start),
            &datei_web::viewer::HighlightSpec::default(),
            &datei_web::viewer::RequestParams::default(),
        )
        .unwrap();
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle}: {html}"));
    let div = at("<tei-div");
    let label = at(r#"<datei-label class="datei-label">L</datei-label>"#);
    let carried = at("<tei-cb");
    let body = at("<tei-pb");
    assert!(div < label && label < carried && carried < body, "{html}");
}

#[test]
fn a_strict_whitespace_division_is_a_leaf_in_the_unit_it_stands_in() {
    let xml = tei(r#"<body><pb n="1"/><p>a</p><div> </div><pb n="2"/><p>b</p></body>"#);
    let view = build(&xml, &Setup::default());
    assert_eq!(
        view.skeletons(),
        vec![
            r#"<TEI><text><body><pb n="1"/><p>a</p><div/></body></text></TEI>"#,
            r#"<text><body><pb n="2"/><p>b</p></body></text>"#,
        ]
    );
}

#[test]
fn a_head_picker_renders_the_head_present_in_each_unit() {
    let view = build(FIXTURE, &Setup { picker: "head", pointers: true, ..Setup::default() });
    assert_eq!(
        view.skeletons(),
        vec![
            r#"<TEI><text><body><div><head>Poem A</head></div></body></text></TEI>"#,
            r#"<head><pb n="2"/>Poem B</head>"#,
            "",
        ]
    );
}

const SHELL_HEAD: &str = r#"<body><pb n="1"/><p>a</p><div><head><pb n="2"/>H2</head><p>b</p></div></body>"#;

#[test]
fn a_head_with_only_its_start_tag_in_a_unit_is_not_a_candidate_there() {
    let view = build(&tei(SHELL_HEAD), &Setup { picker: "head", ..Setup::default() });
    assert_eq!(
        view.skeletons(),
        vec!["".to_string(), r#"<head><pb n="2"/>H2</head>"#.to_string()]
    );
}

#[test]
fn relocation_membership_places_no_node_through_a_shell_picker_root() {
    // The `head` starts in unit 0 but holds no leaf there, so unit 0's
    // reference to `#t` inside it must not relocate `t` into unit 0.
    let xml = tei(
        r##"<body><pb n="1"/><p><ref target="#t">a</ref></p><div><head><pb n="2"/><hi xml:id="t">H</hi><hi xml:id="t2">X</hi></head><p><ref target="#t2">b</ref></p></div></body>"##,
    );
    let mut view = build(
        &xml,
        &Setup {
            picker: "head",
            flags: page_setup::SlotFlags {
                keep_only_targets_of_chunk_refs: true,
                ..page_setup::SlotFlags::default()
            },
            pointers: true,
            ..Setup::default()
        },
    );
    let vid = view.view;
    let rows = view.with_conn(|c| {
        datei_store_build::viewer::slot_render::rebuild_slot_relocation_membership_in_conn(c, vid).unwrap();
        let mut stmt = c
            .prepare(
                "SELECT m.chunk_index, n.element_name, n.xml_id \
                 FROM slot_relocation_membership m JOIN nodes n ON n.id = m.node_id \
                 ORDER BY m.chunk_index, n.doc_order",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
    });
    assert_eq!(
        rows,
        vec![
            (1, Some("head".to_string()), None),
            (1, Some("hi".to_string()), Some("t2".to_string())),
            (1, None, None),
        ]
    );
}

// ---------------------------------------------------------------------
// A restricted DaTEI table in a split view fires and paints by presence.
// ---------------------------------------------------------------------

const TABLE_POEMS: &str = r#"<body><pb n="1"/><div xml:id="A"><head>Poem A</head><p xml:id="a1">a1</p><p xml:id="a2">a2</p></div><div xml:id="B"><head><pb n="2"/>Poem B</head><p xml:id="b1">b1</p><p xml:id="b2">b2</p></div><div xml:id="C"><head>Poem C</head><p xml:id="c1">c1 <pb n="3"/>c1-cont</p><p xml:id="c2">c2</p></div></body>"#;

/// A view over `xml` chunked `chunking` (`split` at `<pb>`, or `container`
/// on `<div>`), `handShift` propagating, with one table slot: a table over
/// `text > body` restricted to the chunk, with a row each for `head` and `p`
/// painting the node.
fn build_table(xml: &str, chunking: &str) -> Shape {
    let node = |name: &str| table_row(name, name, r#"[{"type":"node"}]"#);
    build_table_with(&[xml], chunking, vec![node("head"), node("p")], false)
}

/// A row named `name` over `picker`, painting `value_json` in its one cell.
fn table_row(name: &str, picker: &str, value_json: &str) -> datei_store_build::ir::dt_tables::DtRowDef {
    use datei_store_build::ir::dt_tables::{DtCellDef, DtRowDef};
    DtRowDef {
        name: name.into(),
        picker_element: picker.into(),
        filter_json: None,
        condition: "true".into(),
        style_json: None,
        level: None,
        cells: vec![DtCellDef {
            condition: "true".into(),
            value_json: Some(value_json.into()),
            style_json: None,
        }],
    }
}

/// As [`build_table`], over one file per entry of `xmls` (all bound; the
/// shape's `sf` is the first), with the table's `rows`, and `handShift`'s
/// "carry in as element" on when `carry_in_hand_shift`.
fn build_table_with(
    xmls: &[&str],
    chunking: &str,
    rows: Vec<datei_store_build::ir::dt_tables::DtRowDef>,
    carry_in_hand_shift: bool,
) -> Shape {
    use datei_store_build::ir::dt_file_selection::DtFileSelection;
    use datei_store_build::ir::dt_tables::{self, DtTableDef};

    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open");
    let view = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "table", "Table"))
        .expect("view");
    let mut sfs = Vec::new();
    for (i, xml) in xmls.iter().enumerate() {
        let name = format!("w{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&name).unwrap(),
                &name,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        sfs.push(sf);
    }
    let sf = sfs[0];
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &chunking.into())?;
        if chunking == "container" {
            view_config::set::<String>(tx, view, &ViewConfigKey::ContainerElement, &"div".to_string())?;
        } else {
            for &sf in &sfs {
                view_config::set::<String>(
                    tx,
                    view,
                    &ViewConfigKey::SplitConfigMode { source_file_id: sf },
                    &"per_element".to_string(),
                )?;
                view_config::set::<String>(
                    tx,
                    view,
                    &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
                    &"pb".to_string(),
                )?;
            }
        }
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::MilestonePropMode { kind: "handshift".into() },
            &"all".to_string(),
        )?;
        if carry_in_hand_shift {
            view_config::set::<bool>(
                tx,
                view,
                &ViewConfigKey::MilestonePropCarryIn { kind: "handshift".into() },
                &true,
            )?;
        }
        let conn = tx.conn();
        page_setup::ensure_grid(conn, view)?;
        let item = page_setup::add_first_row(conn, view)?;
        let table = dt_tables::create_table(conn, view, "poems")?;
        dt_tables::save_definition(
            conn,
            table,
            &DtTableDef {
                name: "poems".into(),
                containment_path: Some(r#"[{"name":"text"},{"name":"body"}]"#.into()),
                file_ids_json: DtFileSelection::All.to_json(),
                restrict_to_current_chunk: true,
                condition: "true".into(),
                style_json: None,
                rows,
            },
        )?;
        let slot =
            page_setup::create_slot(conn, view, "table", SlotKind::Table, page_setup::SlotFlags::default(), "", None)?;
        page_setup::set_slot_kind(conn, slot, SlotKind::Table, Some(table))?;
        page_setup::bind_item_to_slot(conn, item, Some(slot))?;
        Ok::<_, IrError>(())
    })
    .expect("configure");
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    Shape { db, view, sf, _tmp: tmp }
}

#[test]
fn a_restricted_table_fires_in_every_unit_an_element_is_present_in() {
    let view = build_table(&tei(TABLE_POEMS), "split");
    assert_eq!(
        view.skeletons(),
        vec![
            "<head>Poem A</head><p>a1</p><p>a2</p>".to_string(),
            r#"<head><pb n="2"/>Poem B</head><p>b1</p><p>b2</p><head>Poem C</head><p>c1</p>"#.to_string(),
            r#"<p><pb n="3"/>c1-cont</p><p>c2</p>"#.to_string(),
        ]
    );
    let text: String = (1..=2).map(|u| view.html(u)).collect();
    assert!(text.contains("c1") && text.contains("c1-cont"), "{text}");
}

#[test]
fn a_clipped_node_carries_the_milestones_in_force_at_the_unit_start() {
    let xml = tei(&TABLE_POEMS.replace(r#"c1 <pb n="3"/>"#, r##"c1 <handShift new="#h2"/>x <pb n="3"/>"##));
    let view = build_table(&xml, "split");
    let html = view.html(2);
    let p = tags_of(&html, "p")[0];
    assert_eq!(attr_of(p, "data-xml-id"), Some("c1"), "{html}");
    assert_eq!(attr_of(p, "data-ms-handshift-new"), Some("#h2"), "{html}");
}

#[test]
fn a_restricted_table_of_a_container_view_paints_whole_subtrees() {
    let view = build_table(&tei(TABLE_POEMS), "container");
    let units = view.skeletons();
    assert_eq!(units[1], r#"<head><pb n="2"/>Poem B</head><p>b1</p><p>b2</p>"#);
    assert_eq!(units[2], r#"<head>Poem C</head><p>c1<pb n="3"/>c1-cont</p><p>c2</p>"#);
}

/// A milestone carried into a unit lies wholly before it, so it paints
/// whole where the elements present in the unit are clipped to it.
#[test]
fn a_carried_in_milestone_paints_whole_in_a_clipped_table() {
    let xml = tei(&TABLE_POEMS.replace(r#"c1 <pb n="3"/>"#, r##"c1 <handShift new="#h2"/>x <pb n="3"/>"##));
    let rows = vec![
        table_row("shift", "handShift", r#"[{"type":"node"}]"#),
        table_row("p", "p", r#"[{"type":"node"}]"#),
    ];
    let view = build_table_with(&[&xml], "split", rows, true);
    let html = view.html(2);
    let shift = tags_of(&html, "handshift");
    assert_eq!(shift.len(), 1, "{html}");
    assert_eq!(attr_of(shift[0], "data-new"), Some("#h2"), "{html}");
    assert_eq!(skeleton(&html), r#"<p><pb n="3"/>c1-cont</p><handshift/><p>c2</p>"#);
}

#[test]
fn an_excluded_element_is_dropped_from_a_clipped_node() {
    let rows = vec![table_row("p", "p", r#"[{"type":"node","exclude":["pb"]}]"#)];
    let view = build_table_with(&[&tei(TABLE_POEMS)], "split", rows, false);
    assert_eq!(view.skeletons()[2], "<p>c1-cont</p><p>c2</p>");
}

/// Of two bound files, a unit fires only for the one it lies in.
#[test]
fn a_restricted_table_fires_only_for_the_units_own_file() {
    let other = tei(r#"<body><pb n="1"/><p xml:id="z1">z1</p></body>"#);
    let rows = vec![table_row("p", "p", r#"[{"type":"node"}]"#)];
    let view = build_table_with(&[&tei(TABLE_POEMS), &other], "split", rows, false);
    let skeletons = view.skeletons();
    assert_eq!(skeletons.len(), 4, "{skeletons:?}");
    assert_eq!(skeletons[0], "<p>a1</p><p>a2</p>");
    assert_eq!(skeletons[1], "<p>b1</p><p>b2</p><p>c1</p>");
    assert_eq!(skeletons[2], r#"<p><pb n="3"/>c1-cont</p><p>c2</p>"#);
    assert_eq!(skeletons[3], "<p>z1</p>");
}
