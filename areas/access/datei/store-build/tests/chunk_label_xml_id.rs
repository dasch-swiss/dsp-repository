//! A chunk label generator reads `xml:id` like any other attribute.
//!
//! `xml:id` is stored on the `nodes` row, not in `attributes`, so the
//! label pass has to add it — both for the chunk's split root (the
//! in-scope node) and for the milestones inside a chunk.

use datei_store_build::ir::materialise::materialise_chunk_labels_in_conn;
use datei_store_build::ir::route::rebuild_route_map_in_conn;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, view_spec, IrDb};
use tempfile::TempDir;

const WITNESS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<div xml:id="buch-1"><pb xml:id="w001r"/><l>Gahmuret der helt</l><pb xml:id="w001v"/><l>sin leben was geltet</l></div>
<div xml:id="buch-2"><pb xml:id="w002r"/><l>Herzeloyde sprach</l></div>
</body></text></TEI>"#;

/// The view's labels in chunk order, split per `split_element` and
/// labelled by `generator`.
fn labels(split_element: &str, generator: &str) -> Vec<String> {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&path).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w.xml").unwrap(),
            "w.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, WITNESS, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("W").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    let generator: datei_store_build::config::LabelGenerator =
        serde_json::from_str(generator).expect("generator parses");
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
            &split_element.to_string(),
        )?;
        view_config::set(tx, view, &ViewConfigKey::ViewLabelGenerator, &generator)?;
        rebuild_route_map_in_conn(tx.conn(), view)?;
        let spec = view_spec::materialize(tx.conn(), view)?;
        materialise_chunk_labels_in_conn(tx.conn(), &spec)?;
        let by_root = chunk_labels::read_for_view(tx.conn(), view)?;
        let mut roots: Vec<_> = by_root.into_iter().collect();
        roots.sort();
        Ok(roots.into_iter().map(|(_, label)| label).collect())
    })
    .expect("labels")
}

/// The first chunk opens before the first `<div>`; the second is rooted
/// at `<div xml:id="buch-2">`.
#[test]
fn the_split_root_s_xml_id_labels_its_chunk() {
    let got = labels(
        "div",
        r#"{"parts":[{"type":"attribute_ref","target":{"type":"in_scope"},"attribute":"xml:id","regex":{"type":"sub","pattern":"^buch-(.+)$","replacement":"Buch $1"}}]}"#,
    );
    assert_eq!(got[1], "Buch 2");
}

#[test]
fn a_milestone_s_xml_id_labels_the_chunk_holding_it() {
    let got = labels(
        "div",
        r#"{"parts":[{"type":"attribute_ref","target":{"type":"element_by_occurrence","name":"pb","occurrence":{"type":"first"}},"attribute":"xml:id"}]}"#,
    );
    assert_eq!(got, ["w001r", "w002r"]);
}
