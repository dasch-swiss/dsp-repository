//! `observed_descendant_elements` — the candidate set for a DaTEI-table
//! node part's `exclude` control: element names observed as descendants of
//! a given element in the view's bound TEI files.
//!
//! Exercises the SQL end-to-end against a live loaded IR DB: the
//! inclusive `[doc_order, subtree_end]` containment (incl. the boundary),
//! self-exclusion by doc_order, a nested same-name element appearing in its
//! own descendant list, `view_files.kind='tei'` scoping, DISTINCT, and
//! alphabetical order.

use datei_store_build::ir::route::rebuild_route_map_in_conn;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, view_files, IrDb};
use tempfile::NamedTempFile;

// `<div>` nests `<div>` (X-in-X); a `<hi>` sits as the very last thing in
// the outer div's subtree (boundary at subtree_end); a `<note>` lives
// outside any div (must not appear under div).
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<div type="book">
  <head>Book</head>
  <div type="chapter"><ab>v1</ab><ab>v2 <hi>x</hi></ab></div>
</div>
<note>standalone</note>
</body></text>
</TEI>"##;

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

/// Descendants of `<div>` (any occurrence): the inner `div` (X-in-X),
/// `head`, `ab`, and the boundary `hi`. NOT `note` (outside any div), and
/// NOT `div`'s ancestors. `div` appears because a nested `<div>` is a real
/// descendant — self-exclusion is by doc_order, not by name.
#[test]
fn descendants_of_div_include_nested_div_and_boundary_hi() {
    let (db, view_id, _tmp) = fresh_view_with_fixture();
    let got = db.observed_descendant_elements(view_id, "div").unwrap();
    assert_eq!(
        got,
        vec![
            "ab".to_string(),
            "div".to_string(),
            "head".to_string(),
            "hi".to_string(),
        ],
        "descendants of div, alphabetical, incl. nested div and the \
         subtree_end-boundary hi; excl. the outside-any-div note: {got:?}"
    );
}

/// `<ab>` has a `<hi>` descendant only in the second `<ab>`; DISTINCT
/// collapses the two `<ab>` occurrences to one candidate list.
#[test]
fn descendants_of_ab_are_just_hi() {
    let (db, view_id, _tmp) = fresh_view_with_fixture();
    let got = db.observed_descendant_elements(view_id, "ab").unwrap();
    assert_eq!(got, vec!["hi".to_string()], "got: {got:?}");
}

/// A leaf element has no descendants.
#[test]
fn a_leaf_element_has_no_descendants() {
    let (db, view_id, _tmp) = fresh_view_with_fixture();
    let got = db.observed_descendant_elements(view_id, "hi").unwrap();
    assert!(got.is_empty(), "hi is a leaf: {got:?}");
}

/// An element absent from the bound files returns empty, not an error.
#[test]
fn an_absent_element_returns_empty() {
    let (db, view_id, _tmp) = fresh_view_with_fixture();
    let got = db.observed_descendant_elements(view_id, "quotation").unwrap();
    assert!(got.is_empty(), "absent element: {got:?}");
}

/// Case-insensitive element name resolution (callers pass lowercased slugs;
/// the DOM preserves original casing).
#[test]
fn element_name_is_matched_case_insensitively() {
    let (db, view_id, _tmp) = fresh_view_with_fixture();
    let lower = db.observed_descendant_elements(view_id, "div").unwrap();
    let upper = db.observed_descendant_elements(view_id, "DIV").unwrap();
    assert_eq!(lower, upper, "case must not change the result");
}

/// The descendant self-join must seek `idx_nodes_source_doc_order`, never
/// build an automatic index and range-scan (that plan is O(N²) and hangs
/// the request on a large corpus). Two guards:
///
/// 1. **Source guard** — the production query in `query.rs` carries the `INDEXED BY
///    idx_nodes_source_doc_order` clause. This is what catches the actual regression (someone drops
///    the clause); it does not depend on corpus scale, which the small fixture cannot supply.
/// 2. **Plan guard** — the join shape *can* seek that index (it exists and the range predicate is
///    compatible), asserted on the `d` row of the plan specifically — not a blanket scan that an
///    unrelated automatic index could trip.
#[test]
fn the_descendant_join_seeks_the_range_index() {
    // (1) The production query keeps the forcing clause.
    let src = datei_core_testing::engine_source::read("src/ir/query.rs");
    let at = src.find("fn observed_descendant_elements(").expect("the query fn must exist");
    let body = &src[at..(at + 2000).min(src.len())];
    assert!(
        body.contains("JOIN nodes d INDEXED BY idx_nodes_source_doc_order"),
        "the descendant join must force idx_nodes_source_doc_order, or a \
         large corpus hits the O(N²) automatic-index plan:\n{body}"
    );

    // (2) The join shape actually seeks that index — pinned on the `d` row.
    let (mut db, view_id, _tmp) = fresh_view_with_fixture();
    let d_row: Option<String> = db
        .with_lifecycle_tx(|tx| -> Result<_, datei_store_build::ir::IrError> {
            let mut stmt = tx.conn().prepare(
                "EXPLAIN QUERY PLAN \
                 SELECT DISTINCT d.element_name \
                 FROM nodes x \
                 JOIN view_files vf ON vf.source_file_id = x.source_file_id \
                 JOIN nodes d INDEXED BY idx_nodes_source_doc_order \
                     ON d.source_file_id = x.source_file_id \
                    AND d.doc_order > x.doc_order \
                    AND d.doc_order <= x.subtree_end \
                 WHERE vf.view_id = ? AND vf.kind = 'tei' \
                   AND x.kind = 'element' AND x.element_name = 'div' \
                   AND d.kind = 'element' AND d.element_name IS NOT NULL \
                 ORDER BY d.element_name",
            )?;
            let rows: Vec<String> = stmt
                .query_map([view_id.0], |r| r.get::<_, String>(3))?
                .collect::<Result<_, _>>()?;
            // The row for the `d` table, whichever position the planner puts it.
            Ok(rows.into_iter().find(|r| r.contains(" d ") || r.ends_with(" d")))
        })
        .unwrap();
    let d_row = d_row.expect("the plan must have a step for the `d` join");
    assert!(
        d_row.contains("idx_nodes_source_doc_order") && !d_row.contains("AUTOMATIC"),
        "the descendant `d` join must seek idx_nodes_source_doc_order, not \
         an automatic index:\n{d_row}"
    );
}
