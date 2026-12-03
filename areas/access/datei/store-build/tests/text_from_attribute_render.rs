//! A view's `text.from_attribute` rules reach the HTML of every printer
//! (text slot, table slot, file-driven cell), before the whitespace rules,
//! and leave chunk labels on the source text.

use datei_store_build::config::{LabelGenerator, LabelPart, Occurrence, Target};
use datei_store_build::ir::materialise::materialise_chunk_labels_in_conn;
use datei_store_build::ir::route::{list_route_map_for_conn, rebuild_route_map_in_conn};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, view_spec, IrDb};
use rusqlite::Connection;
use tempfile::TempDir;

const TEXT_RULES: &str = r#"[{"element":"w","attribute":"norm"}]"#;
#[test]
fn a_chunk_label_is_the_source_text() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><pb n="1"/><div><head><w norm="Normal">Quelle</w></head></div></body></text></TEI>"#;
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&path).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("V").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| {
        for (key, value) in [
            (format!("split_config.{}.mode", sf.0), "per_element"),
            (format!("split_config.{}.split_element", sf.0), "pb"),
        ] {
            tx.conn().execute(
                "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                rusqlite::params![view.0, key, value],
            )?;
        }
        view_config::set(
            tx,
            view,
            &ViewConfigKey::ViewLabelGenerator,
            &LabelGenerator {
                parts: vec![LabelPart::ElementText {
                    target: Target::ElementByOccurrence { name: "head".into(), occurrence: Occurrence::First },
                    regex: None,
                }],
                ..Default::default()
            },
        )?;
        view_config::set::<String>(tx, view, &ViewConfigKey::WhitespaceRules, &r#"[{"after":"tei-w"}]"#.to_string())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::TextFromAttribute, &TEXT_RULES.to_string())
    })
    .expect("configure");
    drop(db);

    let mut conn = Connection::open(&path).unwrap();
    let tx = conn.transaction().unwrap();
    rebuild_route_map_in_conn(&tx, view).unwrap();
    chunk_labels::wipe_for_view(&tx, view).unwrap();
    let spec = view_spec::materialize(&tx, view).unwrap();
    materialise_chunk_labels_in_conn(&tx, &spec).unwrap();
    tx.commit().unwrap();
    let stored = chunk_labels::read_for_view(&conn, view).unwrap();
    let labels: Vec<String> = list_route_map_for_conn(&conn, view)
        .unwrap()
        .iter()
        .map(|c| stored[&c.root_node_id.0].clone())
        .collect();
    assert_eq!(labels, vec!["Quelle".to_string()]);
}
