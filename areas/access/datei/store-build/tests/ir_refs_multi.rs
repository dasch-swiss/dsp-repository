//! Multi-attribute pointer resolution.
//!
//! With `pointer_config_json="all"`, every TEI
//! `data.pointer` attribute (target/corresp/hand/facs/change/sameAs/
//! source/spanTo/synch/next/prev/ref/resp/who/wit/new/old) tokenises
//! on whitespace into one `pending_pointers` row per token, and one
//! `ref_edges` row per token after `resolve_references`. Long
//! whitespace-separated lists must preserve their order via `position`.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`.

use std::path::PathBuf;

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig};
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

#[test]
fn all_data_pointer_attributes_produce_ref_edges() {
    // Targets must exist so most tokens resolve; we leave a couple
    // fragment-only refs unresolved on purpose.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<anchor xml:id="a"/>
<anchor xml:id="b"/>
<persName xml:id="p1"/>
<seg target="#a #b" corresp="#p1" hand="#a" facs="#a" change="#b"
     sameAs="#p1" source="#a" spanTo="#b" synch="#a" next="#b" prev="#a"
     ref="#p1" resp="#a" who="#p1" wit="#b" new="#a" old="#b">x</seg>
<seg target="#missing"/>
</body></text>
</TEI>"##;

    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("ref.xml").unwrap(),
            "ref.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let stats = db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // First seg has 17 attrs; `target="#a #b"` tokenises to two rows,
    // so seg #1 contributes 18 ref_edges rows. Second seg's
    // `target="#missing"` adds one more (unresolved). Total: 19.
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM ref_edges", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 19, "one ref_edges row per token");

    let attr_names: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT attr_name FROM ref_edges \
                 WHERE source_node_id = (SELECT id FROM nodes WHERE element_name='seg' \
                   ORDER BY doc_order LIMIT 1) \
                 ORDER BY attr_name",
            )
            .unwrap();
        stmt.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(attr_names.len(), 17, "17 distinct pointer attr_names");

    // Stats: 18 resolved on seg #1, 1 unresolved on seg #2.
    assert_eq!(stats.resolved, 18, "stats.resolved");
    assert_eq!(stats.unresolved, 1, "stats.unresolved");
    assert_eq!(stats.unresolved_no_xml_id, 1, "stats.unresolved_no_xml_id");
}

#[test]
fn whitespace_separated_target_list_preserves_position() {
    // A 33-token target list (REQ-3.6 multi-target) — assert one row
    // per token with ascending `position` and the original token
    // (where unresolved) preserved verbatim.
    let mut tokens = Vec::with_capacity(33);
    let mut anchors = String::new();
    for i in 0..33 {
        tokens.push(format!("#a{i}"));
        anchors.push_str(&format!("<anchor xml:id=\"a{i}\"/>"));
    }
    let target_value = tokens.join(" ");
    let xml = format!(
        "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\"><text><body>{anchors}<substJoin target=\"{target_value}\"/></body></text></TEI>"
    );

    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("sj.xml").unwrap(),
            "sj.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, &xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let stats = db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    assert_eq!(stats.resolved, 33);
    assert_eq!(stats.unresolved, 0);

    // 33 ref_edges rows on the substJoin, positions 0..32.
    let positions: Vec<i64> = {
        let mut stmt = conn
            .prepare(
                "SELECT position FROM ref_edges \
                 WHERE source_node_id = (SELECT id FROM nodes WHERE element_name='substJoin') \
                 ORDER BY position",
            )
            .unwrap();
        stmt.query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(positions, (0..33).collect::<Vec<_>>());
}

#[test]
fn pointer_config_none_writes_zero_edges() {
    // Explicit "none" mode — even with @target the resolver has
    // nothing to do because load skipped pointer capture.
    // (Since v18 the default is a positive_list over pointer attrs,
    // so we must set None explicitly here.)
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><anchor xml:id="a"/><seg target="#a"/></body></text></TEI>"##;
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("n.xml").unwrap(),
            "n.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let stats = db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM ref_edges", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
    assert_eq!(stats.resolved, 0);
    assert_eq!(stats.unresolved, 0);
}

#[test]
fn positive_list_filters_to_only_listed_attrs() {
    // pointer_config = positive_list with ["target"] — `corresp` is
    // present but should NOT be tokenised at load, so resolve
    // produces no row for it.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><anchor xml:id="a"/><seg target="#a" corresp="#a"/></body></text></TEI>"##;
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::PositiveList { attributes: vec!["target".to_string()], elements: None })
        .unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("pl.xml").unwrap(),
            "pl.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows: Vec<String> = {
        let mut stmt = conn.prepare("SELECT attr_name FROM ref_edges ORDER BY attr_name").unwrap();
        stmt.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(rows, vec!["target".to_string()]);
}
