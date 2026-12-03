//! Phase 4 of the ODD-to-CSS priority-preserving translation plan
//! (`docs/specs/2026-06-30-feat-odd-to-css-priority-preserving-translation-plan.md`).
//!
//! Load-time stamping of `datei-no-{attr}` marker classes into the
//! `node_marker_classes` side table.
//!
//! Each test:
//!
//! 1. Builds an in-memory `ProcessingModel` whose `attrs_referenced` map (DD-2) drives marker
//!    eligibility.
//! 2. Runs `IrDb::load_source_file` against a TEI fragment.
//! 3. Inspects the persisted `node_marker_classes` rows via a raw `rusqlite::Connection::open`
//!    (consistent with the rest of the integration test suite — see `tests/ir_cross_file.rs:12`).
//!
//! Covers acceptance criteria from plan lines 701-726:
//!
//! - Bare-rule fallback path → markers on no-`@rend` elements.
//! - No conflicts → `node_marker_classes` empty.
//! - Reload with a different conflict map → markers cleared via CASCADE on `nodes` DELETE in
//!   `src/ir/load.rs:115`.
//! - Mixed-case element regression (`<persName>` vs. lowercased key).

use std::path::PathBuf;

use datei_store_build::core::{Behaviour, ElementSpec, Model, OutputRendition, ProcessingModel, SpecMode};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build::odd::classify_models;
use datei_store_build::odd::conflict::ConflictMap;
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

/// Two-model ODD for `<hi>`: a `@rend='bold'` predicate first, then an
/// unconditional fallback. The conflict analyser flags the bare model
/// with `MarkerClasses(["datei-no-rend"])` and records `attrs_referenced
/// = {"hi": {"rend"}}` (DD-2), making `<hi>` elements that do NOT carry
/// `@rend` eligible for the `datei-no-rend` marker.
fn bare_fallback_model() -> ProcessingModel {
    let mut model = ProcessingModel::new("hi-with-bare-fallback".to_string());
    model.element_specs.insert(
        "hi".to_string(),
        ElementSpec {
            ident: "hi".to_string(),
            mode: SpecMode::Change,
            models: vec![
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: Some("@rend='bold'".to_string()),
                    output_renditions: vec![OutputRendition { css: "font-weight: bold;".to_string(), scope: None }],
                    ..Default::default()
                },
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: None,
                    output_renditions: vec![OutputRendition { css: "font-style: italic;".to_string(), scope: None }],
                    ..Default::default()
                },
            ],
        },
    );
    model
}

/// Single-model ODD that references no attribute predicates — every
/// elementSpec's `attrs_referenced` set is empty so no markers are
/// eligible regardless of source XML attributes.
fn conflict_free_model() -> ProcessingModel {
    let mut model = ProcessingModel::new("no-conflicts".to_string());
    model.element_specs.insert(
        "p".to_string(),
        ElementSpec {
            ident: "p".to_string(),
            mode: SpecMode::Change,
            models: vec![Model {
                behaviour: Behaviour::Block,
                predicate: None,
                output_renditions: vec![OutputRendition { css: "display: block;".to_string(), scope: None }],
                ..Default::default()
            }],
        },
    );
    model
}

/// elementSpec ident in lowercase (`persname`) but the XML element name
/// is mixed case (`<persName>`). The element-name lookup in load must
/// lowercase the XML name before consulting `attrs_referenced` (B7).
fn mixed_case_persname_model() -> ProcessingModel {
    let mut model = ProcessingModel::new("persname-bare-fallback".to_string());
    model.element_specs.insert(
        "persname".to_string(),
        ElementSpec {
            ident: "persname".to_string(),
            mode: SpecMode::Change,
            models: vec![
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: Some("@type='author'".to_string()),
                    output_renditions: vec![OutputRendition { css: "font-weight: bold;".to_string(), scope: None }],
                    ..Default::default()
                },
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: None,
                    output_renditions: vec![OutputRendition { css: "font-style: italic;".to_string(), scope: None }],
                    ..Default::default()
                },
            ],
        },
    );
    model
}

/// Return rows `(element_name, [marker_class])` for the source file,
/// sorted by node `doc_order_start` then `class_name`. Joins through
/// `nodes` to filter on `source_file_id` and surface the element name
/// next to each marker.
fn read_markers(conn: &Connection, sf_id: i64) -> Vec<(String, String)> {
    let mut stmt = conn
        .prepare(
            "SELECT n.element_name, m.class_name \
             FROM node_marker_classes m \
             JOIN nodes n ON n.id = m.node_id \
             WHERE n.source_file_id = ?1 \
             ORDER BY n.doc_order, m.class_name",
        )
        .unwrap();
    let rows = stmt
        .query_map([sf_id], |row| {
            let elem: Option<String> = row.get(0)?;
            let class: String = row.get(1)?;
            Ok((elem.unwrap_or_default(), class))
        })
        .unwrap();
    rows.map(|r| r.unwrap()).collect()
}

#[test]
fn bare_fallback_stamps_marker_on_no_attr_node() {
    // <hi> with @rend='bold' → no marker.
    // <hi> without @rend → datei-no-rend marker.
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p><hi rend="bold">bold one</hi> and <hi>plain one</hi></p>
</body></text></TEI>"#;

    let cm = classify_models(&bare_fallback_model());
    // Sanity: the analyser must record `rend` for `hi`.
    assert_eq!(
        cm.attrs_referenced.get("hi").map(|s| s.contains("rend")),
        Some(true),
        "premise violated: analyser should record rend on hi"
    );

    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &cm).unwrap();
    db.close().unwrap();

    let conn = Connection::open(&path).unwrap();
    let rows = read_markers(&conn, sf.0);
    // Exactly one marker, on the second <hi>.
    assert_eq!(
        rows,
        vec![("hi".to_string(), "datei-no-rend".to_string())],
        "expected exactly one datei-no-rend marker on the bare <hi>, got: {rows:?}"
    );
}

#[test]
fn no_conflict_map_writes_no_markers() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p>one</p>
<p>two</p>
</body></text></TEI>"#;

    let cm = classify_models(&conflict_free_model());
    // Sanity: the analyser's attrs_referenced for `p` is the empty set.
    assert_eq!(
        cm.attrs_referenced.get("p").map(|s| s.len()),
        Some(0),
        "premise violated: conflict-free model should have empty attrs for p"
    );

    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &cm).unwrap();
    db.close().unwrap();

    let conn = Connection::open(&path).unwrap();
    let rows = read_markers(&conn, sf.0);
    assert!(rows.is_empty(), "conflict-free ODD must not write any markers, got: {rows:?}");

    // Also assert the table itself is empty for this source file
    // (the JOIN above would catch this, but be explicit).
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM node_marker_classes m \
             JOIN nodes n ON n.id = m.node_id \
             WHERE n.source_file_id = ?1",
            [sf.0],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn reload_clears_stale_markers_via_cascade() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p><hi>plain</hi></p>
</body></text></TEI>"#;

    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();

    // First load with bare-rule fallback → marker present.
    let cm_with = classify_models(&bare_fallback_model());
    db.load_source_file(sf, xml, &cm_with).unwrap();

    {
        // Verify the marker landed.
        let conn = Connection::open(&path).unwrap();
        let rows = read_markers(&conn, sf.0);
        assert_eq!(
            rows,
            vec![("hi".to_string(), "datei-no-rend".to_string())],
            "first load should stamp datei-no-rend; got: {rows:?}"
        );
    }

    // Reload with an ODD that has no attribute-referencing models
    // → CASCADE on `nodes` DELETE wipes the stale marker.
    let cm_without = classify_models(&conflict_free_model());
    db.load_source_file(sf, xml, &cm_without).unwrap();
    db.close().unwrap();

    let conn = Connection::open(&path).unwrap();
    let rows = read_markers(&conn, sf.0);
    assert!(
        rows.is_empty(),
        "reload with empty attrs_referenced must clear stale markers, got: {rows:?}"
    );
}

#[test]
fn mixed_case_element_name_resolves_via_lowercased_lookup() {
    // <persName> WITHOUT @type → datei-no-type marker via lowercased lookup.
    // <persName type="author"> → no marker.
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p><persName type="author">A. Author</persName> and <persName>B. Plain</persName></p>
</body></text></TEI>"#;

    let cm = classify_models(&mixed_case_persname_model());
    // Sanity: the analyser keys on lowercased `persname`.
    assert!(
        cm.attrs_referenced.contains_key("persname"),
        "premise violated: analyser key should be lowercased persname"
    );
    assert!(
        !cm.attrs_referenced.contains_key("persName"),
        "premise violated: analyser must NOT key on the mixed-case name"
    );

    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &cm).unwrap();
    db.close().unwrap();

    let conn = Connection::open(&path).unwrap();
    let rows = read_markers(&conn, sf.0);
    assert_eq!(
        rows,
        vec![("persName".to_string(), "datei-no-type".to_string())],
        "expected one datei-no-type marker on bare <persName>; got: {rows:?}"
    );
}

/// Documents the marker-write savepoint contract (plan acceptance bullet
/// 2): markers and node rows live in the same transaction. We exercise
/// this by triggering a *failed* load on a malformed XML body after a
/// successful one — the malformed reload must leave the markers from
/// the prior successful load untouched (no partial state).
///
/// `load_in_conn` itself does not open a savepoint; the public
/// `IrDb::load_source_file` wraps the call in
/// `tx.with_savepoint("load_doc", …)` (see `tests/list_attributes_for_element.rs:35`
/// for the canonical name). A failure inside the closure rolls back the
/// savepoint, leaving the DB at its pre-call state.
#[test]
fn marker_write_atomic_with_nodes() {
    let good_xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p><hi>bare</hi></p>
</body></text></TEI>"#;
    let bad_xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p><hi>unterminated"#;

    let cm = classify_models(&bare_fallback_model());

    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, good_xml, &cm).unwrap();

    // Failed load: must not leave partial state.
    let result = db.load_source_file(sf, bad_xml, &cm);
    assert!(result.is_err(), "malformed XML should fail load");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows = read_markers(&conn, sf.0);
    // Either: the savepoint rolled back to good_xml (1 marker), or
    // (less likely) it rolled back to pre-good (0 markers). What MUST
    // NOT happen is that we end up with stale rows from a partial run.
    // The shape of `rows` after rollback should match the good_xml
    // state exactly.
    assert_eq!(
        rows,
        vec![("hi".to_string(), "datei-no-rend".to_string())],
        "after a failed reload the DB must reflect the prior good load, got: {rows:?}"
    );

    // Belt-and-braces guard so the test does not silently use an
    // un-exported alias for ConflictMap.
    let _: &ConflictMap = &cm;
}
