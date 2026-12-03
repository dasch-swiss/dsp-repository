//! Render-time milestone-occurrence queries.
//!
//! The bounded readers return a milestone kind's occurrences in document
//! order, and every `<milestone>` with its `@unit` so the propagation
//! pass can group by per-unit kind (PRD REQ-U6); the seed readers return
//! the last occurrence before a position. Also exercises the `@unit` →
//! kind-token folding used by the stamping pass (AC-11).

use std::path::PathBuf;

use datei_store_build::ir::query::{
    milestone_occurrences_in_range, milestone_seed_before, milestone_unit_seeds_before, milestone_with_unit_in_range,
};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig, SourceFileId};
use datei_store_build::tei::milestone_kind_for_unit;
use rusqlite::Connection;
use tempfile::NamedTempFile;

const FIXTURE: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<pb n="1"/>
<handShift new="#h1"/>
<p>alpha</p>
<pb n="2"/>
<milestone unit="chapter" n="1"/>
<p>beta</p>
<milestone unit="verse" n="3"/>
<p>gamma</p>
<milestone n="loose"/>
<p>delta</p>
</body>
</text>
</TEI>"##;

/// Every occurrence of `element_name` in the file, through the range reader.
fn all_of(
    conn: &Connection,
    sf: SourceFileId,
    element_name: &str,
) -> Vec<(datei_store_build::ir::NodeId, i64, Option<String>)> {
    milestone_occurrences_in_range(conn, sf, element_name, 0, i64::MAX).unwrap()
}

/// Every `<milestone>` of the file with its unit, through the range reader.
fn all_units(
    conn: &Connection,
    sf: SourceFileId,
) -> Vec<(datei_store_build::ir::NodeId, i64, Option<String>, Option<String>)> {
    milestone_with_unit_in_range(conn, sf, 0, i64::MAX).unwrap()
}

fn load() -> (NamedTempFile, PathBuf, SourceFileId) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    (tmp, path, sf)
}

#[test]
fn xml_id_folded_into_occurrences() {
    // The occurrence queries return `nodes.xml_id` so the stamping pass
    // does not need a per-occurrence `fetch_node` to emit
    // `data-ms-{kind}-xml-id`.
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<cb xml:id="c1"/>
<cb/>
<milestone unit="chapter" n="1" xml:id="ch1"/>
</body></text></TEI>"##;
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, fixture, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let cbs = all_of(&conn, sf, "cb");
    assert_eq!(cbs.len(), 2);
    assert_eq!(cbs[0].2, Some("c1".to_string()), "first <cb> has xml:id");
    assert_eq!(cbs[1].2, None, "second <cb> has no xml:id");

    let ms = all_units(&conn, sf);
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].2, Some("chapter".to_string()), "unit");
    assert_eq!(ms[0].3, Some("ch1".to_string()), "xml_id");
}

#[test]
fn milestone_units_grouped_into_per_unit_kinds() {
    let (_tmp, path, sf) = load();
    let conn = Connection::open(&path).unwrap();

    let rows = all_units(&conn, sf);
    assert_eq!(rows.len(), 3, "three <milestone> elements");

    // Ordered by doc_order: chapter, verse, then the unit-less one.
    let kinds: Vec<String> = rows
        .iter()
        .map(|(_, _, unit, _)| milestone_kind_for_unit(unit.as_deref()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            "milestone-chapter".to_string(),
            "milestone-verse".to_string(),
            "milestone".to_string(), // no @unit → folds to the bare kind
        ]
    );

    // Distinct axes: chapter and verse are different kinds.
    assert_ne!(kinds[0], kinds[1]);
}

#[test]
fn seed_is_the_last_occurrence_strictly_before_the_position() {
    let (_tmp, path, sf) = load();
    let conn = Connection::open(&path).unwrap();
    let pbs = all_of(&conn, sf, "pb");

    let seed = milestone_seed_before(&conn, sf, "pb", pbs[1].1 + 1).unwrap();
    assert_eq!(seed.map(|(id, d, _)| (id, d)), Some((pbs[1].0, pbs[1].1)));

    // An occurrence AT the position is not the seed: the earlier one is.
    let seed = milestone_seed_before(&conn, sf, "pb", pbs[1].1).unwrap();
    assert_eq!(seed.map(|(id, _, _)| id), Some(pbs[0].0));

    // Nothing precedes the first occurrence.
    assert!(milestone_seed_before(&conn, sf, "pb", pbs[0].1).unwrap().is_none());
    // An absent element has no seed.
    assert!(milestone_seed_before(&conn, sf, "cb", i64::MAX).unwrap().is_none());
}

#[test]
fn range_is_half_open() {
    let (_tmp, path, sf) = load();
    let conn = Connection::open(&path).unwrap();
    let pbs = all_of(&conn, sf, "pb");

    let both = milestone_occurrences_in_range(&conn, sf, "pb", pbs[0].1, pbs[1].1 + 1).unwrap();
    assert_eq!(both, pbs, "the end occurrence is inside `to_excl = end + 1`");

    let first = milestone_occurrences_in_range(&conn, sf, "pb", pbs[0].1, pbs[1].1).unwrap();
    assert_eq!(first, vec![pbs[0].clone()], "`to_excl` itself is excluded");

    let second = milestone_occurrences_in_range(&conn, sf, "pb", pbs[0].1 + 1, pbs[1].1 + 1).unwrap();
    assert_eq!(second, vec![pbs[1].clone()]);

    let empty = milestone_occurrences_in_range(&conn, sf, "pb", pbs[0].1 + 1, pbs[1].1).unwrap();
    assert!(empty.is_empty());
}

#[test]
fn generic_milestone_range_carries_units() {
    let (_tmp, path, sf) = load();
    let conn = Connection::open(&path).unwrap();
    let all = all_units(&conn, sf);
    assert_eq!(all.len(), 3);

    let full = milestone_with_unit_in_range(&conn, sf, all[0].1, all[2].1 + 1).unwrap();
    assert_eq!(full, all, "the range returns every milestone with unit");
    let units: Vec<Option<String>> = full.iter().map(|r| r.2.clone()).collect();
    assert_eq!(units, vec![Some("chapter".to_string()), Some("verse".to_string()), None]);

    let middle = milestone_with_unit_in_range(&conn, sf, all[0].1 + 1, all[2].1).unwrap();
    assert_eq!(middle, vec![all[1].clone()]);
}

#[test]
fn unit_seeds_are_one_row_per_unit_last_before_the_position() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<milestone unit="chapter" n="1" xml:id="c1"/>
<milestone unit="verse" n="1"/>
<milestone n="a"/>
<milestone unit="verse" n="2" xml:id="v2"/>
<milestone n="b" xml:id="b"/>
<milestone unit="chapter" n="2"/>
</body></text></TEI>"##;
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, fixture, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let all = all_units(&conn, sf);
    assert_eq!(all.len(), 6);

    // Before the last chapter: chapter 1, verse 2 and the unit-less "b".
    let seeds = milestone_unit_seeds_before(&conn, sf, all[5].1).unwrap();
    assert_eq!(
        seeds,
        vec![all[0].clone(), all[3].clone(), all[4].clone()],
        "one row per unit, doc_order ascending"
    );
    assert_eq!(seeds[1].2.as_deref(), Some("verse"));
    assert_eq!(seeds[1].3.as_deref(), Some("v2"));
    assert_eq!(seeds[2].2, None);

    // A position AT an occurrence excludes it: the seed falls back.
    let seeds = milestone_unit_seeds_before(&conn, sf, all[4].1).unwrap();
    assert_eq!(seeds, vec![all[0].clone(), all[2].clone(), all[3].clone()],);

    // Nothing precedes the first milestone.
    assert!(milestone_unit_seeds_before(&conn, sf, all[0].1).unwrap().is_empty());
}
