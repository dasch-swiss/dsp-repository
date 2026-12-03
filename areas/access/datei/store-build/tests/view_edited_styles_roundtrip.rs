//! Round-trip tests for the `view_edited_styles` IR access module
//! (Phase 1 of the Elements-tab style editor plan,
//! `docs/specs/2026-06-23-elements-tab-style-editor-plan.md`).
//!
//! The tests exercise the public CRUD/reorder/bulk surface end-to-end
//! against a real on-disk SQLite DB so the schema, indexes, and CASCADE
//! semantics are all hit.

use datei_store_build::ir::types::ViewId;
use datei_store_build::ir::view_edited_styles::{
    self, bulk_update_bodies, count_for_view, delete, delete_all_for_view, insert, list_for_element, list_for_view,
    max_order_for_element, swap_order, update_body,
};
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::NamedTempFile;

/// Open a fresh IR DB and return both the (consumed) connection and a
/// pre-inserted view id so each test starts from a known state.
fn fresh_view() -> (Connection, ViewId, NamedTempFile) {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    {
        let db = IrDb::open(&path).expect("open");
        db.close().expect("close");
    }
    let conn = Connection::open(&path).expect("reopen");
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    conn.execute("INSERT INTO views(name, label) VALUES('v', 'V')", [])
        .expect("insert view");
    let id: i64 = conn
        .query_row("SELECT id FROM views WHERE name = 'v'", [], |r| r.get(0))
        .unwrap();
    (conn, ViewId(id), tmp)
}

#[test]
fn insert_and_list_round_trip() {
    let (conn, view_id, _tmp) = fresh_view();

    let a = insert(&conn, view_id, "head", "tei-head", 0, "color: red;", None).unwrap();
    let b = insert(
        &conn,
        view_id,
        "head",
        r#"tei-head[data-type="main"]"#,
        1,
        "font-weight: bold;",
        None,
    )
    .unwrap();
    assert_ne!(a, b, "ids must be distinct");

    let all = list_for_view(&conn, view_id).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, a);
    assert_eq!(all[0].element, "head");
    assert_eq!(all[0].selector, "tei-head");
    assert_eq!(all[0].order_idx, 0);
    assert_eq!(all[0].css_body, "color: red;");

    assert_eq!(all[1].id, b);
    assert_eq!(all[1].order_idx, 1);

    let count = count_for_view(&conn, view_id).unwrap();
    assert_eq!(count, 2);
}

#[test]
fn list_for_element_scopes_to_one_element() {
    let (conn, view_id, _tmp) = fresh_view();
    insert(&conn, view_id, "head", "tei-head", 0, "a: 1;", None).unwrap();
    insert(&conn, view_id, "p", "tei-p", 0, "b: 2;", None).unwrap();
    insert(&conn, view_id, "head", "tei-head::before", 1, "c: 3;", None).unwrap();

    let heads = list_for_element(&conn, view_id, "head").unwrap();
    assert_eq!(heads.len(), 2);
    assert!(heads.iter().all(|s| s.element == "head"));
    assert_eq!(heads[0].order_idx, 0);
    assert_eq!(heads[1].order_idx, 1);

    let ps = list_for_element(&conn, view_id, "p").unwrap();
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].element, "p");

    let none = list_for_element(&conn, view_id, "div").unwrap();
    assert!(none.is_empty());
}

#[test]
fn max_order_for_element_returns_minus_one_when_empty() {
    let (conn, view_id, _tmp) = fresh_view();
    assert_eq!(
        max_order_for_element(&conn, view_id, "head").unwrap(),
        -1,
        "empty group must return -1 so caller can use `+ 1` for the first card"
    );
    insert(&conn, view_id, "head", "tei-head", 0, "x: 1;", None).unwrap();
    insert(&conn, view_id, "head", "tei-head[data-type=\"a\"]", 5, "x: 2;", None).unwrap();
    assert_eq!(max_order_for_element(&conn, view_id, "head").unwrap(), 5);
    assert_eq!(max_order_for_element(&conn, view_id, "p").unwrap(), -1);
}

#[test]
fn update_body_replaces_body_only() {
    let (conn, view_id, _tmp) = fresh_view();
    let id = insert(&conn, view_id, "head", "tei-head", 0, "color: red;", None).unwrap();
    update_body(&conn, id, "color: blue;").unwrap();

    let rows = list_for_view(&conn, view_id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].selector, "tei-head", "selector must not change");
    assert_eq!(rows[0].order_idx, 0, "order must not change");
    assert_eq!(rows[0].css_body, "color: blue;");
}

#[test]
fn update_body_on_missing_id_errors() {
    let (conn, _view_id, _tmp) = fresh_view();
    let err = update_body(&conn, 9_999_999, "anything").unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("not found") || msg.to_lowercase().contains("not found"),
        "expected NotFound error, got: {msg}"
    );
}

#[test]
fn swap_order_swaps_two_cards() {
    let (conn, view_id, _tmp) = fresh_view();
    let a = insert(&conn, view_id, "head", "tei-head", 0, "a;", None).unwrap();
    let b = insert(&conn, view_id, "head", "tei-head[data-x=\"y\"]", 1, "b;", None).unwrap();

    swap_order(&conn, a, b).unwrap();

    let rows = list_for_element(&conn, view_id, "head").unwrap();
    assert_eq!(rows.len(), 2);
    // First by order_idx: was b (order 1, now 0).
    assert_eq!(rows[0].id, b);
    assert_eq!(rows[0].order_idx, 0);
    // Second: was a (order 0, now 1).
    assert_eq!(rows[1].id, a);
    assert_eq!(rows[1].order_idx, 1);
}

#[test]
fn swap_order_self_is_noop() {
    let (conn, view_id, _tmp) = fresh_view();
    let id = insert(&conn, view_id, "head", "tei-head", 0, "x;", None).unwrap();
    swap_order(&conn, id, id).unwrap();
    let rows = list_for_view(&conn, view_id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].order_idx, 0);
}

#[test]
fn delete_removes_single_row() {
    let (conn, view_id, _tmp) = fresh_view();
    let a = insert(&conn, view_id, "head", "tei-head", 0, "a;", None).unwrap();
    let b = insert(&conn, view_id, "head", "tei-head::before", 1, "b;", None).unwrap();

    delete(&conn, a).unwrap();
    let rows = list_for_view(&conn, view_id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, b);

    // Deleting a row that no longer exists is a no-op.
    delete(&conn, a).unwrap();
}

#[test]
fn delete_all_for_view_clears_only_that_view() {
    let (conn, view_a, _tmp) = fresh_view();
    insert(&conn, view_a, "head", "tei-head", 0, "x;", None).unwrap();
    insert(&conn, view_a, "p", "tei-p", 0, "y;", None).unwrap();

    // Second view shares the DB and must be unaffected.
    conn.execute("INSERT INTO views(name, label) VALUES('w', 'W')", []).unwrap();
    let view_b_id: i64 = conn
        .query_row("SELECT id FROM views WHERE name = 'w'", [], |r| r.get(0))
        .unwrap();
    let view_b = ViewId(view_b_id);
    insert(&conn, view_b, "head", "tei-head", 0, "z;", None).unwrap();

    delete_all_for_view(&conn, view_a).unwrap();

    assert_eq!(count_for_view(&conn, view_a).unwrap(), 0);
    assert_eq!(count_for_view(&conn, view_b).unwrap(), 1);
}

#[test]
fn cascade_delete_on_view_drop_clears_styles() {
    let (conn, view_id, _tmp) = fresh_view();
    insert(&conn, view_id, "head", "tei-head", 0, "x;", None).unwrap();
    insert(&conn, view_id, "p", "tei-p", 0, "y;", None).unwrap();
    assert_eq!(count_for_view(&conn, view_id).unwrap(), 2);

    conn.execute("DELETE FROM views WHERE id = ?1", [view_id.0]).unwrap();
    // CASCADE clears the per-view edited-styles rows.
    assert_eq!(count_for_view(&conn, view_id).unwrap(), 0);
}

#[test]
fn bulk_update_bodies_applies_all() {
    let (conn, view_id, _tmp) = fresh_view();
    let a = insert(&conn, view_id, "head", "tei-head", 0, "a-1;", None).unwrap();
    let b = insert(&conn, view_id, "head", "tei-head::before", 1, "b-1;", None).unwrap();
    let c = insert(&conn, view_id, "p", "tei-p", 0, "c-1;", None).unwrap();

    bulk_update_bodies(
        &conn,
        &[
            (a, "a-2;".to_string()),
            (b, "b-2;".to_string()),
            (c, "c-2;".to_string()),
        ],
    )
    .unwrap();

    let rows = list_for_view(&conn, view_id).unwrap();
    let mut by_id = std::collections::HashMap::new();
    for r in rows {
        by_id.insert(r.id, r.css_body);
    }
    assert_eq!(by_id.get(&a).unwrap(), "a-2;");
    assert_eq!(by_id.get(&b).unwrap(), "b-2;");
    assert_eq!(by_id.get(&c).unwrap(), "c-2;");
}

#[test]
fn bulk_update_bodies_empty_is_noop() {
    let (conn, view_id, _tmp) = fresh_view();
    insert(&conn, view_id, "head", "tei-head", 0, "x;", None).unwrap();
    bulk_update_bodies(&conn, &[]).unwrap();
    let rows = list_for_view(&conn, view_id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].css_body, "x;");
}

#[test]
fn bulk_update_bodies_rolls_back_on_missing_id() {
    let (conn, view_id, _tmp) = fresh_view();
    let a = insert(&conn, view_id, "head", "tei-head", 0, "a-1;", None).unwrap();
    let b = insert(&conn, view_id, "head", "tei-head::before", 1, "b-1;", None).unwrap();

    // Mix a valid update with a bogus id; the SAVEPOINT must roll
    // back so neither row's body changes.
    let err = bulk_update_bodies(
        &conn,
        &[
            (a, "a-2;".to_string()),
            (9_999_999, "boom;".to_string()),
            (b, "b-2;".to_string()),
        ],
    )
    .unwrap_err();
    let msg = err.to_string().to_lowercase();
    assert!(msg.contains("not found"), "expected NotFound, got: {msg}");

    let rows = list_for_view(&conn, view_id).unwrap();
    let mut by_id = std::collections::HashMap::new();
    for r in rows {
        by_id.insert(r.id, r.css_body);
    }
    assert_eq!(by_id.get(&a).unwrap(), "a-1;", "must roll back partial update");
    assert_eq!(by_id.get(&b).unwrap(), "b-1;");
}

/// Sanity gate: the module is re-exported from `datei_store_build::ir`.
#[test]
fn module_is_exposed_from_ir_root() {
    let _ = view_edited_styles::list_for_view;
    let _: Option<datei_store_build::ir::EditedStyle> = None;
}
