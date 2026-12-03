//! Phase 2 of the Elements-tab style editor plan
//! (`docs/specs/2026-06-23-elements-tab-style-editor-plan.md`).
//!
//! Drives the new query helper end-to-end against a real loaded
//! fixture so the SQL, the `view_files` scoping, and the DISTINCT
//! semantics are all exercised against a live IR DB.

use datei_store_build::ir::route::rebuild_route_map_in_conn;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, view_files, IrDb};
use tempfile::NamedTempFile;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p><hi rend="smaller">a</hi></p>
<p><hi rend="smaller" type="x">b</hi></p>
<p><hi rend="italic">c</hi></p>
<p><hi>d</hi></p>
</body></text>
</TEI>"##;

/// Load `FIXTURE` into a fresh IR DB, bind it to a view as `tei`,
/// and return the `(IrDb, ViewId)` pair plus the tempfile guard.
fn fresh_view_with_fixture() -> (IrDb, datei_store_build::ir::ViewId, NamedTempFile) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
    let view_id = db
        .with_lifecycle_tx(|tx| -> Result<_, datei_store_build::ir::IrError> {
            let view_id_ir = ir_db::ensure_view_in_conn(tx.conn(), "view-slug")?;
            let pointer_config = IrDb::get_pointer_config_in_conn(tx.conn())?;
            let sf_id = tx.with_savepoint("load_doc", |conn| {
                let sf_id = ir_db::register_source_file_in_conn(
                    conn,
                    &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
                    "doc.xml",
                    datei_store_build::ir::view_files::ViewFileKind::Tei,
                )?;
                datei_store_build::ir::load::load_in_conn(
                    conn,
                    sf_id,
                    FIXTURE,
                    &pointer_config,
                    &datei_store_build::ir::WhitespaceConfig::default(),
                    &datei_store_build::odd::conflict::ConflictMap::default(),
                )?;
                Ok(sf_id)
            })?;
            view_files::bind_file(tx, view_id_ir, sf_id, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)?;
            rebuild_route_map_in_conn(tx.conn(), view_id_ir)?;
            tx.bump_view_cache_generation(view_id_ir)?;
            Ok(view_id_ir)
        })
        .unwrap();
    (db, view_id, tmp)
}

#[test]
fn returns_distinct_attribute_pairs_for_hi() {
    let (db, view_id, _tmp) = fresh_view_with_fixture();

    let rows = db.list_attributes_for_element_in_view(view_id, "hi").unwrap();

    // Three observed pairs across the four `<hi>` nodes:
    //   rend=smaller (2 nodes → 1 row, DISTINCT)
    //   rend=italic  (1 node)
    //   type=x       (1 node)
    // The fourth `<hi>d</hi>` carries no attributes.
    assert_eq!(
        rows,
        vec![
            ("rend".to_string(), "italic".to_string()),
            ("rend".to_string(), "smaller".to_string()),
            ("type".to_string(), "x".to_string()),
        ],
        "expected DISTINCT (name,value) pairs sorted by (name,value), got: {rows:?}"
    );
}

#[test]
fn returns_empty_for_element_not_present() {
    let (db, view_id, _tmp) = fresh_view_with_fixture();
    let rows = db.list_attributes_for_element_in_view(view_id, "head").unwrap();
    assert!(
        rows.is_empty(),
        "an element absent from the bound TEI files must return an empty Vec, got: {rows:?}"
    );
}

#[test]
fn returns_empty_for_view_with_no_files() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
    let view_id = db
        .with_lifecycle_tx(|tx| -> Result<_, datei_store_build::ir::IrError> {
            let view_id_ir = ir_db::ensure_view_in_conn(tx.conn(), "empty-view")?;
            Ok(view_id_ir)
        })
        .unwrap();

    let rows = db.list_attributes_for_element_in_view(view_id, "hi").unwrap();
    assert!(
        rows.is_empty(),
        "a view with no bound files must return an empty list, got: {rows:?}"
    );
}

#[test]
fn ignores_non_tei_view_files() {
    // Bind the SAME fixture to two views: view A as `tei`, view B as
    // `odd`. Only A must surface attributes — the kind='tei' filter
    // in the helper guards against scraping ODD/CSS files.
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();

    let (view_a, view_b) = db
        .with_lifecycle_tx(|tx| -> Result<_, datei_store_build::ir::IrError> {
            let view_a = ir_db::ensure_view_in_conn(tx.conn(), "view-a")?;
            let view_b = ir_db::ensure_view_in_conn(tx.conn(), "view-b")?;

            let pointer_config = IrDb::get_pointer_config_in_conn(tx.conn())?;
            let sf_id = tx.with_savepoint("load_doc", |conn| {
                // Note: we register the file as a TEI source file so
                // `load_in_conn` will accept it. The discriminator
                // tested here is the `view_files.kind` column, not the
                // `source_files.category`.
                let sf_id = ir_db::register_source_file_in_conn(
                    conn,
                    &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
                    "doc.xml",
                    datei_store_build::ir::view_files::ViewFileKind::Tei,
                )?;
                datei_store_build::ir::load::load_in_conn(
                    conn,
                    sf_id,
                    FIXTURE,
                    &pointer_config,
                    &datei_store_build::ir::WhitespaceConfig::default(),
                    &datei_store_build::odd::conflict::ConflictMap::default(),
                )?;
                Ok(sf_id)
            })?;

            view_files::bind_file(tx, view_a, sf_id, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)?;
            view_files::bind_file(tx, view_b, sf_id, datei_store_build::ir::view_files::ViewFileKind::Odd, 0)?;
            rebuild_route_map_in_conn(tx.conn(), view_a)?;
            rebuild_route_map_in_conn(tx.conn(), view_b)?;
            tx.bump_view_cache_generation(view_a)?;
            tx.bump_view_cache_generation(view_b)?;
            Ok((view_a, view_b))
        })
        .unwrap();

    let rows_a = db.list_attributes_for_element_in_view(view_a, "hi").unwrap();
    assert!(
        !rows_a.is_empty(),
        "view A (kind=tei) must surface attributes from the bound file"
    );

    let rows_b = db.list_attributes_for_element_in_view(view_b, "hi").unwrap();
    assert!(
        rows_b.is_empty(),
        "view B (kind=odd only) must not surface attributes — \
         kind='tei' filter prevents ODD/CSS files from leaking, got: {rows_b:?}"
    );
}

/// Mixed-case element names (e.g. `<persName>`) and the root `<TEI>`
/// are stored verbatim in `nodes.element_name` to preserve the XML
/// DOM. The Elements tab queries by the lowercase CSS-pipeline form
/// (`persname`, `tei`). The query must match case-insensitively so
/// the add-variant attribute picker is populated for mixed-case
/// elements.
#[test]
fn case_insensitive_match_for_mixed_case_element() {
    const MIXED: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p>Hello <persName type="real" role="speaker">Alice</persName>.</p>
<p>Reply from <persName type="real">Bob</persName>.</p>
</body></text>
</TEI>"##;

    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
    let view_id = db
        .with_lifecycle_tx(|tx| -> Result<_, datei_store_build::ir::IrError> {
            let view_id_ir = ir_db::ensure_view_in_conn(tx.conn(), "mixed-case-view")?;
            let pointer_config = IrDb::get_pointer_config_in_conn(tx.conn())?;
            let sf_id = tx.with_savepoint("load_doc", |conn| {
                let sf_id = ir_db::register_source_file_in_conn(
                    conn,
                    &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
                    "doc.xml",
                    datei_store_build::ir::view_files::ViewFileKind::Tei,
                )?;
                datei_store_build::ir::load::load_in_conn(
                    conn,
                    sf_id,
                    MIXED,
                    &pointer_config,
                    &datei_store_build::ir::WhitespaceConfig::default(),
                    &datei_store_build::odd::conflict::ConflictMap::default(),
                )?;
                Ok(sf_id)
            })?;
            view_files::bind_file(tx, view_id_ir, sf_id, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)?;
            rebuild_route_map_in_conn(tx.conn(), view_id_ir)?;
            tx.bump_view_cache_generation(view_id_ir)?;
            Ok(view_id_ir)
        })
        .unwrap();

    // Lowercase slug → must still find the mixed-case `persName`.
    let rows_lower = db.list_attributes_for_element_in_view(view_id, "persname").unwrap();
    assert!(
        !rows_lower.is_empty(),
        "lowercase slug `persname` must find the mixed-case `<persName>` nodes; \
         got: {rows_lower:?}"
    );
    assert!(rows_lower.iter().any(|(n, v)| n == "type" && v == "real"));
    assert!(
        rows_lower.iter().any(|(n, v)| n == "role" && v == "speaker"),
        "expected role=speaker pair; got: {rows_lower:?}"
    );

    // IR-case slug → must return the same set (case-insensitive).
    let rows_orig = db.list_attributes_for_element_in_view(view_id, "persName").unwrap();
    assert_eq!(
        rows_orig, rows_lower,
        "IR-case and lowercase queries must return identical results"
    );

    // Uppercase variant of root element.
    let rows_tei_lower = db.list_attributes_for_element_in_view(view_id, "tei").unwrap();
    let rows_tei_upper = db.list_attributes_for_element_in_view(view_id, "TEI").unwrap();
    assert_eq!(
        rows_tei_lower, rows_tei_upper,
        "case-insensitive query must apply to the root element too"
    );
}
