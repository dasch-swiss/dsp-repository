//! Three files and five views for links between units, views and files.
//!
//! `a.xml`'s first unit holds a `ref` to each kind of target: on the page
//! (`here`), in `b.xml`, held by `v1`, `v2` and the unpublished `v4`
//! (`to_b`), in `c.xml`, held by `v3` only (`to_c`), in the front of `b.xml`,
//! held by `v4` only (`to_b_front`), in the front of `a.xml`, held by no
//! unit (`to_a_front`), an id `b.xml` lacks (`absent`), a missing file
//! (`missing`), `a.xml`'s next unit by filename (`next`), an `https`, a
//! `mailto` and an `ftp` URL (`web`, `mail`, `ftp`), one URL twice
//! (`twice`), an unresolved token, a node and a URL together (`mixed`), its
//! own paragraph and `a.xml`'s next unit (`within`), both paragraphs of
//! `b.xml` (`both_b`), and a URL, its own paragraph and that URL again
//! (`out_and_here`). Its `ptr`s point at `b.xml`'s paragraphs (`app_b1`,
//! `app_b2`) and `a.xml`'s next unit (`app_next`), which also holds the
//! note `m1_note` an id rule derives from its `anchor` `m1`; `c.xml`'s
//! second paragraph holds a `ptr` to `b.xml`'s second (`c_app_b2`).
//!
//! | view | label | files | units |
//! |------|-------|-------|-------|
//! | `v1` | Erste | a, b | one per `div`: "A eins", "A zwei", "B eins", and an unlabelled one |
//! | `v2` | Zweite | b | one per `div`: "B eins", "B zwei" |
//! | `v3` | Dritte | c | chunking `none` |
//! | `v4` | Vierte | b | chunking `none`; not in [`PUBLISHED`] |
//! | `v5` | Fünfte | a | `file_driven` |
//!
//! [`DRIVING`] is a driving file for `v5`: one window holding `a.xml`'s
//! first paragraph.

use datei_store_build::files::LogicalPath;
use datei_store_build::ir::db::ensure_view_with_name_in_conn;
use datei_store_build::ir::route::list_route_map_ordered;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, IrDb, IrError, NodeId, SourceFileId, ViewFileKind, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use rusqlite::Connection;

pub const A: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><front><p xml:id="a_front">front of A</p></front><body>
<div xml:id="a1"><p xml:id="a1p">
<ref xml:id="here" target="#a1p">here</ref>
<ref xml:id="to_b" target="b.xml#b1">b one</ref>
<ref xml:id="to_c" target="c.xml#c1">c one</ref>
<ref xml:id="to_b_front" target="b.xml#b_front">front of b</ref>
<ref xml:id="to_a_front" target="#a_front">front of a</ref>
<ref xml:id="absent" target="b.xml#nowhere">absent</ref>
<ref xml:id="missing" target="missing.xml#x">missing</ref>
<ref xml:id="next" target="a.xml#a2p">next</ref>
<ref xml:id="web" target="https://example.org/a?b=1&amp;c=2">web</ref>
<ref xml:id="mail" target="mailto:info@example.org">mail</ref>
<ref xml:id="ftp" target="ftp://example.org/f">ftp</ref>
<ref xml:id="twice" target="https://example.org/x https://example.org/x">twice</ref>
<ref xml:id="mixed" target="#nowhere b.xml#b2 http://example.org/y">mixed</ref>
<ref xml:id="within" target="#a1p #a2p">within</ref>
<ref xml:id="both_b" target="b.xml#b1 b.xml#b2">both b</ref>
<ref xml:id="out_and_here" target="https://example.org/z #a1p https://example.org/z">out and here</ref>
<ptr xml:id="app_b1" target="b.xml#b1"/>
<ptr xml:id="app_b2" target="b.xml#b2"/>
<ptr xml:id="app_next" target="#a2p"/>
<anchor xml:id="m1"/>
</p></div>
<div xml:id="a2"><p xml:id="a2p">second unit of A</p><note xml:id="m1_note">on m1</note></div>
</body></text></TEI>"##;

pub const B: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><front><p xml:id="b_front">front of B</p></front><body>
<div xml:id="bd1"><p xml:id="b1">B one</p></div>
<div xml:id="bd2"><p xml:id="b2">B two</p></div>
</body></text></TEI>"##;

pub const C: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p xml:id="c1">C one</p><p xml:id="c2"><ptr xml:id="c_app_b2" target="b.xml#b2"/></p></body></text></TEI>"##;

pub const DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit><witness xml:id="wA"><abbr>A</abbr></witness></listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" n="One" domains="#wA">
      <link xml:id="w1.1" target="a.xml#a1p"/>
    </linkGrp>
  </standOff>
</TEI>"##;

/// The slugs of the views the presenter publishes.
pub const PUBLISHED: [&str; 4] = ["v1", "v2", "v3", "v5"];

pub struct CrossLinks {
    pub b: SourceFileId,
    pub c: SourceFileId,
    pub v1: ViewId,
    pub v2: ViewId,
    pub v3: ViewId,
    pub v4: ViewId,
    pub v5: ViewId,
}

/// Loads the three files into `db`, builds the five views and resolves
/// the pointers.
pub fn build(db: &mut IrDb) -> CrossLinks {
    let a = load(db, "a.xml", A);
    let b = load(db, "b.xml", B);
    let c = load(db, "c.xml", C);
    let fixture = db
        .with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let v1 = ensure_view_with_name_in_conn(conn, "v1", "Erste")?;
            let v2 = ensure_view_with_name_in_conn(conn, "v2", "Zweite")?;
            let v3 = ensure_view_with_name_in_conn(conn, "v3", "Dritte")?;
            let v4 = ensure_view_with_name_in_conn(conn, "v4", "Vierte")?;
            let v5 = ensure_view_with_name_in_conn(conn, "v5", "Fünfte")?;
            for view in [v1, v2] {
                view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"container".into())?;
                view_config::set::<String>(tx, view, &ViewConfigKey::ContainerElement, &"div".into())?;
            }
            for view in [v3, v4] {
                view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"none".into())?;
            }
            view_config::set(
                tx,
                v5,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            Ok(CrossLinks { b, c, v1, v2, v3, v4, v5 })
        })
        .expect("views");
    for (view, files) in [
        (fixture.v1, vec![a, b]),
        (fixture.v2, vec![b]),
        (fixture.v3, vec![c]),
        (fixture.v4, vec![b]),
        (fixture.v5, vec![a]),
    ] {
        for (i, file) in files.into_iter().enumerate() {
            db.bind_view_file(view, file, ViewFileKind::Tei, i as i32).expect("bind");
        }
    }
    for view in [fixture.v1, fixture.v2, fixture.v3, fixture.v4] {
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
    }
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        label_units(conn, fixture.v1, &[Some("A eins"), Some("A zwei"), Some("B eins"), None])?;
        label_units(conn, fixture.v2, &[Some("B eins"), Some("B zwei")])
    })
    .expect("labels");
    db.rebuild_after_pointer_config_change().expect("resolve");
    fixture
}

/// The node with `xml_id` in the file `path`.
pub fn node(conn: &Connection, path: &str, xml_id: &str) -> NodeId {
    NodeId(
        conn.query_row(
            "SELECT n.id FROM nodes n JOIN source_files s ON s.id = n.source_file_id \
             WHERE s.original_path = ?1 AND n.xml_id = ?2",
            [path, xml_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|e| panic!("{path}#{xml_id}: {e}")),
    )
}

/// The durable id of the node with `xml_id` in the file `path`.
pub fn durable_id(conn: &Connection, path: &str, xml_id: &str) -> String {
    conn.query_row(
        "SELECT n.durable_id FROM nodes n JOIN source_files s ON s.id = n.source_file_id \
         WHERE s.original_path = ?1 AND n.xml_id = ?2",
        [path, xml_id],
        |r| r.get(0),
    )
    .unwrap_or_else(|e| panic!("{path}#{xml_id}: {e}"))
}

fn load(db: &mut IrDb, path: &str, tei: &str) -> SourceFileId {
    let sf = db
        .register_source_file(&LogicalPath::new(path).unwrap(), path, ViewFileKind::Tei)
        .expect("register");
    db.load_source_file(sf, tei, &ConflictMap::default()).expect("load");
    sf
}

/// Labels the view's units in display order; `None` leaves a unit without
/// a stored label.
pub fn label_units(conn: &Connection, view: ViewId, labels: &[Option<&str>]) -> Result<(), IrError> {
    let units = list_route_map_ordered(conn, view)?;
    assert_eq!(units.len(), labels.len(), "units of view {}", view.0);
    for (unit, label) in units.iter().zip(labels) {
        match label {
            Some(label) => chunk_labels::upsert_label(conn, view, unit.root_node_id, label)?,
            None => {
                conn.execute(
                    "DELETE FROM chunk_labels WHERE view_id = ?1 AND root_node_id = ?2",
                    [view.0, unit.root_node_id.0],
                )?;
            }
        }
    }
    Ok(())
}
