//! REQ-7.1 IR round-trip: `view_files` join table accessor.
//!
//! Exercises the public surface of `src/ir/view_files.rs`:
//!
//! - `bind_file` — upsert a `(view_id, source_file_id, kind)` row.
//! - `unbind_file` — idempotent delete of a single binding.
//! - `list_bindings` — read every binding for a view, sorted.
//! - `assert_unbound` — REQ-5.5 cascade-check helper.
//! - `view_ids_bound_to_filename` — used by file-upload / file-delete hooks to invalidate
//!   downstream view caches.
//!
//! Each test opens a fresh tempfile-backed IR DB, drives the helpers
//! under `with_lifecycle_tx`, and asserts the resulting row set. Reads
//! that need a plain `&Connection` go through a no-op
//! `with_lifecycle_tx` whose closure just runs the read — the crate's
//! `pub(crate)` access on `IrDb::conn` is by design (read pool lives
//! in `ReadOnlyPool`); tests use the lifecycle wrapper just like
//! production code.

use datei_store_build::ir::view_files::{
    assert_unbound, bind_file, list_bindings, unbind_file, view_ids_bound_to_filename, ViewFileBinding, ViewFileKind,
};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, IrDb, IrError, SourceFileId, ViewId};
use tempfile::NamedTempFile;

fn fresh_db() -> IrDb {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    // Keep the file alive past the test; tempfile cleans up on drop
    // and we want the DB to survive the helper return.
    std::mem::forget(tmp);
    IrDb::open(&path).expect("open fresh IrDb")
}

// ----------------------------------------------------------------
// bind_file / list_bindings round-trip
// ----------------------------------------------------------------

#[test]
fn bind_file_inserts_row_visible_via_list_bindings() {
    let mut db = fresh_db();
    let (view_id, sf_id, bindings) = db
        .with_lifecycle_tx(|tx| -> Result<(ViewId, SourceFileId, Vec<ViewFileBinding>), IrError> {
            let view_id = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
            let sf_id = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
                "files/tei/letters.xml",
                ViewFileKind::Tei,
            )?;
            bind_file(tx, view_id, sf_id, ViewFileKind::Tei, 0)?;
            let bindings = list_bindings(tx.conn(), view_id)?;
            Ok((view_id, sf_id, bindings))
        })
        .expect("bind round-trip tx");
    let _ = view_id;

    assert_eq!(bindings.len(), 1);
    assert_eq!(
        bindings[0],
        ViewFileBinding {
            source_file_id: sf_id,
            kind: ViewFileKind::Tei,
            sort_index: 0,
        }
    );
}

#[test]
fn bind_file_upsert_updates_sort_index() {
    // Re-binding the same (view, file, kind) triple is an upsert that
    // overwrites `sort_index`.
    let mut db = fresh_db();
    let bindings = db
        .with_lifecycle_tx(|tx| -> Result<Vec<ViewFileBinding>, IrError> {
            let view_id = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
            let sf_id = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
                "files/tei/letters.xml",
                ViewFileKind::Tei,
            )?;
            bind_file(tx, view_id, sf_id, ViewFileKind::Tei, 0)?;
            bind_file(tx, view_id, sf_id, ViewFileKind::Tei, 5)?;
            list_bindings(tx.conn(), view_id)
        })
        .unwrap();

    assert_eq!(bindings.len(), 1, "upsert must not produce a duplicate row");
    assert_eq!(bindings[0].sort_index, 5);
}

#[test]
fn list_bindings_sorted_by_kind_then_sort_index() {
    let mut db = fresh_db();
    let bindings = db
        .with_lifecycle_tx(|tx| -> Result<Vec<ViewFileBinding>, IrError> {
            let view_id = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
            let tei_a = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
                "files/tei/a.xml",
                ViewFileKind::Tei,
            )?;
            let tei_b = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("b.xml").unwrap(),
                "files/tei/b.xml",
                ViewFileKind::Tei,
            )?;
            let odd = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("schema.odd").unwrap(),
                "files/odd/schema.odd",
                ViewFileKind::Odd,
            )?;
            let css = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("style.css").unwrap(),
                "files/css/style.css",
                ViewFileKind::Css,
            )?;
            // Insert in scrambled order; list_bindings sorts.
            bind_file(tx, view_id, css, ViewFileKind::Css, 0)?;
            bind_file(tx, view_id, tei_b, ViewFileKind::Tei, 1)?;
            bind_file(tx, view_id, tei_a, ViewFileKind::Tei, 0)?;
            bind_file(tx, view_id, odd, ViewFileKind::Odd, 0)?;
            list_bindings(tx.conn(), view_id)
        })
        .unwrap();

    let kinds: Vec<ViewFileKind> = bindings.iter().map(|b| b.kind).collect();
    // CHECK constraint ordering: ASCII order on the `kind` column is
    // css < odd < tei.
    assert_eq!(
        kinds,
        vec![
            ViewFileKind::Css,
            ViewFileKind::Odd,
            ViewFileKind::Tei,
            ViewFileKind::Tei,
        ]
    );
    // Within tei rows, sort_index ascending.
    let tei_sort_indices: Vec<i32> = bindings
        .iter()
        .filter(|b| b.kind == ViewFileKind::Tei)
        .map(|b| b.sort_index)
        .collect();
    assert_eq!(tei_sort_indices, vec![0, 1]);
}

// ----------------------------------------------------------------
// unbind_file
// ----------------------------------------------------------------

#[test]
fn unbind_file_removes_existing_row() {
    let mut db = fresh_db();
    let (removed, remaining) = db
        .with_lifecycle_tx(|tx| -> Result<(bool, Vec<ViewFileBinding>), IrError> {
            let view_id = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
            let sf_id = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
                "files/tei/letters.xml",
                ViewFileKind::Tei,
            )?;
            bind_file(tx, view_id, sf_id, ViewFileKind::Tei, 0)?;
            let removed = unbind_file(tx, view_id, sf_id, ViewFileKind::Tei)?;
            Ok((removed, list_bindings(tx.conn(), view_id)?))
        })
        .unwrap();
    assert!(removed, "unbind must report the row was removed");
    assert!(remaining.is_empty(), "unbind leaves no rows behind");
}

#[test]
fn unbind_file_is_idempotent() {
    let mut db = fresh_db();
    let removed = db
        .with_lifecycle_tx(|tx| -> Result<bool, IrError> {
            let view_id = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
            let sf_id = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
                "files/tei/letters.xml",
                ViewFileKind::Tei,
            )?;
            // Never bound — unbind must succeed with `false`, not error.
            unbind_file(tx, view_id, sf_id, ViewFileKind::Tei)
        })
        .unwrap();
    assert!(!removed, "unbind of never-bound row returns Ok(false)");
}

// ----------------------------------------------------------------
// assert_unbound
// ----------------------------------------------------------------

#[test]
fn assert_unbound_fires_for_bound_file() {
    let mut db = fresh_db();
    let result = db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let view_id = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
        let sf_id = ir_db::register_source_file_in_conn(
            tx.conn(),
            &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
            "files/tei/letters.xml",
            ViewFileKind::Tei,
        )?;
        bind_file(tx, view_id, sf_id, ViewFileKind::Tei, 0)?;
        // Same tx: assert_unbound sees the just-inserted binding.
        assert_unbound(tx.conn(), sf_id)
    });
    match result {
        Err(IrError::SourceFileBound { source_file_id, binding_count }) => {
            assert!(source_file_id > 0);
            assert_eq!(binding_count, 1);
        }
        other => panic!("expected SourceFileBound, got {other:?}"),
    }
}

#[test]
fn assert_unbound_allows_never_bound_file() {
    let mut db = fresh_db();
    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let sf_id = ir_db::register_source_file_in_conn(
            tx.conn(),
            &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
            "files/tei/letters.xml",
            ViewFileKind::Tei,
        )?;
        assert_unbound(tx.conn(), sf_id)
    })
    .expect("never-bound file passes assert_unbound");
}

#[test]
fn assert_unbound_allows_file_after_full_unbind() {
    let mut db = fresh_db();
    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let view_id = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
        let sf_id = ir_db::register_source_file_in_conn(
            tx.conn(),
            &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
            "files/tei/letters.xml",
            ViewFileKind::Tei,
        )?;
        bind_file(tx, view_id, sf_id, ViewFileKind::Tei, 0)?;
        unbind_file(tx, view_id, sf_id, ViewFileKind::Tei)?;
        assert_unbound(tx.conn(), sf_id)
    })
    .expect("file with no remaining bindings passes assert_unbound");
}

// ----------------------------------------------------------------
// view_ids_bound_to_filename
// ----------------------------------------------------------------

#[test]
fn view_ids_bound_to_filename_returns_distinct_sorted_ids() {
    let mut db = fresh_db();
    let (ids, v1, v2) = db
        .with_lifecycle_tx(|tx| -> Result<(Vec<i64>, ViewId, ViewId), IrError> {
            let v1 = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
            let v2 = ir_db::ensure_view_with_name_in_conn(tx.conn(), "notes", "Notes")?;
            let v3 = ir_db::ensure_view_with_name_in_conn(tx.conn(), "other", "Other")?;
            let letters = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
                "files/tei/letters.xml",
                ViewFileKind::Tei,
            )?;
            let unrelated = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("preface.xml").unwrap(),
                "files/tei/preface.xml",
                ViewFileKind::Tei,
            )?;
            // letters.xml is bound by v1 and v2; preface.xml only by v3.
            bind_file(tx, v1, letters, ViewFileKind::Tei, 0)?;
            bind_file(tx, v2, letters, ViewFileKind::Tei, 0)?;
            bind_file(tx, v3, unrelated, ViewFileKind::Tei, 0)?;
            let ids = view_ids_bound_to_filename(tx.conn(), "letters.xml")?;
            Ok((ids, v1, v2))
        })
        .unwrap();
    assert_eq!(ids, vec![v1.0, v2.0]);
}

#[test]
fn view_ids_bound_to_filename_collapses_kinds_to_distinct_view_ids() {
    let mut db = fresh_db();
    let (ids, view) = db
        .with_lifecycle_tx(|tx| -> Result<(Vec<i64>, ViewId), IrError> {
            let view = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
            let sf = ir_db::register_source_file_in_conn(
                tx.conn(),
                &datei_store_build::files::LogicalPath::new("letters.xml").unwrap(),
                "files/tei/letters.xml",
                ViewFileKind::Tei,
            )?;
            bind_file(tx, view, sf, ViewFileKind::Tei, 0)?;
            // The same file as a CSS binding would never happen in
            // practice, but the SQL DISTINCT must still collapse to
            // one row by view_id.
            bind_file(tx, view, sf, ViewFileKind::Css, 0)?;
            let ids = view_ids_bound_to_filename(tx.conn(), "letters.xml")?;
            Ok((ids, view))
        })
        .unwrap();
    assert_eq!(ids, vec![view.0]);
}

#[test]
fn view_ids_bound_to_filename_empty_for_unknown_file() {
    let mut db = fresh_db();
    let ids = db
        .with_lifecycle_tx(|tx| -> Result<Vec<i64>, IrError> {
            view_ids_bound_to_filename(tx.conn(), "does-not-exist.xml")
        })
        .unwrap();
    assert!(ids.is_empty(), "unknown filename returns empty Vec, not an error");
}

// ----------------------------------------------------------------
// ViewFileKind round-trip via SQL
// ----------------------------------------------------------------

#[test]
fn all_view_file_kinds_round_trip_through_bind_and_list() {
    let mut db = fresh_db();
    let bindings = db
        .with_lifecycle_tx(|tx| -> Result<Vec<ViewFileBinding>, IrError> {
            let view_id = ir_db::ensure_view_with_name_in_conn(tx.conn(), "briefe", "Briefe")?;
            for (idx, (name, path)) in [
                ("a.xml", "files/tei/a.xml"),
                ("schema.odd", "files/odd/schema.odd"),
                ("style.css", "files/css/style.css"),
            ]
            .iter()
            .enumerate()
            {
                let kind = match idx {
                    0 => ViewFileKind::Tei,
                    1 => ViewFileKind::Odd,
                    2 => ViewFileKind::Css,
                    _ => unreachable!(),
                };
                let sf = ir_db::register_source_file_in_conn(
                    tx.conn(),
                    &datei_store_build::files::LogicalPath::new(name).unwrap(),
                    path,
                    kind,
                )?;
                bind_file(tx, view_id, sf, kind, 0)?;
            }
            list_bindings(tx.conn(), view_id)
        })
        .unwrap();

    let kinds: Vec<ViewFileKind> = bindings.iter().map(|b| b.kind).collect();
    // ASCII order on the SQL `kind` column: css, odd, tei.
    assert_eq!(kinds, vec![ViewFileKind::Css, ViewFileKind::Odd, ViewFileKind::Tei]);
}
