//! DaTEI Table definition storage (`src/ir/dt_tables.rs`) and the slot
//! kind/table binding (`page_setup::set_slot_kind`).
//!
//! Covers the Phase-1 storage invariants of the DaTEI Table plan:
//! - a saved definition reads back identically ("wire = storage");
//! - name/class-token uniqueness is enforced for tables (per view) and rows (per table);
//! - deleting a table cascades its rows/cells away and SET-NULLs any slot binding (the slot
//!   survives and renders an empty cell later);
//! - a table binding requires slot kind `table` and a same-view table;
//! - deleting a view cascades its tables away.

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, SlotKind, ViewId};
use tempfile::TempDir;

fn fresh_db(tmp: &TempDir) -> IrDb {
    IrDb::open(&tmp.path().join("t.tei-ir.sqlite")).expect("open fresh db")
}

fn make_view(db: &mut IrDb, name: &str) -> ViewId {
    db.with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), name, name))
        .expect("create view")
}

/// The definition the round-trip cases save and expect back.
fn sample_def() -> DtTableDef {
    DtTableDef {
        name: "verses".into(),
        containment_path: Some("TEI > text > body".into()),
        file_ids_json: None,
        restrict_to_current_chunk: true,
        condition: "true".into(),
        style_json: Some(r#"{"css":"margin-top: 1em;"}"#.into()),
        rows: vec![
            DtRowDef {
                name: "pagebreak".into(),
                picker_element: "pb".into(),
                filter_json: None,
                condition: "true".into(),
                style_json: None,
                level: None,
                cells: vec![DtCellDef {
                    condition: "true".into(),
                    value_json: Some(r#"[{"type":"text","value":"--- Blatt "}]"#.into()),
                    style_json: None,
                }],
            },
            DtRowDef {
                name: "verse".into(),
                picker_element: "l".into(),
                filter_json: Some(r#"[{"attr":"xml:id","op":"matches","value":"^d_\\d+\\.\\d+$"}]"#.into()),
                condition: "true".into(),
                style_json: None,
                level: None,
                cells: vec![
                    DtCellDef {
                        condition: "true".into(),
                        value_json: Some(r#"[{"type":"node"}]"#.into()),
                        style_json: None,
                    },
                    DtCellDef {
                        condition: r#"matches(node.id, "\\.30$")"#.into(),
                        value_json: None,
                        style_json: Some(r#"{"css":"border-bottom: 1px solid;"}"#.into()),
                    },
                ],
            },
        ],
    }
}

#[test]
fn a_row_level_round_trips_through_save_and_load() {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = fresh_db(&tmp);
    let view = make_view(&mut db, "reading");

    db.with_lifecycle_tx(|tx| {
        let id = dt_tables::create_table(tx.conn(), view, "verses")?;
        let mut saved = sample_def();
        saved.rows[0].level = Some(1);
        saved.rows[1].level = Some(3);
        dt_tables::save_definition(tx.conn(), id, &saved)?;
        let read = dt_tables::get_definition(tx.conn(), id)?.expect("definition");
        assert_eq!(read, saved);
        assert_eq!(read.rows[1].level, Some(3));
        Ok(())
    })
    .expect("tx");
}

#[test]
fn create_defaults_and_definition_roundtrip() {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = fresh_db(&tmp);
    let view = make_view(&mut db, "reading");

    db.with_lifecycle_tx(|tx| {
        let id = dt_tables::create_table(tx.conn(), view, "verses")?;

        // A fresh table carries the storage defaults and no rows.
        let def = dt_tables::get_definition(tx.conn(), id)?.expect("definition");
        assert_eq!(def.name, "verses");
        assert_eq!(def.containment_path, None);
        assert_eq!(def.file_ids_json, None);
        assert!(def.restrict_to_current_chunk);
        assert_eq!(def.condition, "true");
        assert_eq!(def.style_json, None);
        assert!(def.rows.is_empty());

        // Wire = storage: a full definition reads back identically.
        let saved = sample_def();
        dt_tables::save_definition(tx.conn(), id, &saved)?;
        let read = dt_tables::get_definition(tx.conn(), id)?.expect("definition");
        assert_eq!(read, saved);

        // Saving again replaces wholesale (no accumulation).
        dt_tables::save_definition(tx.conn(), id, &saved)?;
        let read = dt_tables::get_definition(tx.conn(), id)?.expect("definition");
        assert_eq!(read.rows.len(), 2);
        Ok(())
    })
    .expect("tx");
}

#[test]
fn names_follow_the_rule_and_are_unique() {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = fresh_db(&tmp);
    let view = make_view(&mut db, "reading");

    db.with_lifecycle_tx(|tx| {
        let id = dt_tables::create_table(tx.conn(), view, "verses")?;

        // A duplicate table name is rejected on create…
        assert!(dt_tables::create_table(tx.conn(), view, "verses").is_err());
        // …and on rename via save_definition.
        let _other = dt_tables::create_table(tx.conn(), view, "apparatus")?;
        let mut def = sample_def();
        def.name = "apparatus".into();
        assert!(dt_tables::save_definition(tx.conn(), id, &def).is_err());

        // A name outside the rule is refused on create and on rename.
        assert!(dt_tables::create_table(tx.conn(), view, "verses").is_err());
        def.name = "appa_ratus".into();
        assert!(dt_tables::save_definition(tx.conn(), id, &def).is_err());

        // Row names follow the rule, and are unique within one definition.
        def.name = "verses".into();
        def.rows[0].name = "Page Break".into();
        assert!(dt_tables::save_definition(tx.conn(), id, &def).is_err());
        def.rows[0].name = "page-break".into();
        def.rows[1].name = "page-break".into();
        assert!(dt_tables::save_definition(tx.conn(), id, &def).is_err());
        Ok(())
    })
    .expect("tx");
}

#[test]
fn slot_binding_and_delete_cascades() {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = fresh_db(&tmp);
    let view = make_view(&mut db, "reading");
    let other_view = make_view(&mut db, "apparatus");

    db.with_lifecycle_tx(|tx| {
        let table = dt_tables::create_table(tx.conn(), view, "verses")?;
        dt_tables::save_definition(tx.conn(), table, &sample_def())?;

        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "painted",
            SlotKind::Text,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;

        // A fresh slot is a Text slot with no table.
        let s = page_setup::get_slot(tx.conn(), slot)?.expect("slot");
        assert_eq!(s.kind, SlotKind::Text);
        assert_eq!(s.dt_table_id, None);

        // A table binding requires kind `table`…
        assert!(page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Text, Some(table)).is_err());
        // …and a same-view table.
        let foreign = dt_tables::create_table(tx.conn(), other_view, "verses")?;
        assert!(page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(foreign)).is_err());

        page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
        let s = page_setup::get_slot(tx.conn(), slot)?.expect("slot");
        assert_eq!(s.kind, SlotKind::Table);
        assert_eq!(s.dt_table_id, Some(table));

        // Deleting the table SET-NULLs the binding; the slot survives.
        dt_tables::delete_table(tx.conn(), table)?;
        assert!(dt_tables::get_definition(tx.conn(), table)?.is_none());
        let s = page_setup::get_slot(tx.conn(), slot)?.expect("slot");
        assert_eq!(s.kind, SlotKind::Table);
        assert_eq!(s.dt_table_id, None);

        // Rows/cells cascaded away with the table.
        let orphans: i64 = tx.conn().query_row("SELECT COUNT(*) FROM dt_rows", [], |r| r.get(0))?;
        assert_eq!(orphans, 0, "dt_rows must cascade with their table");

        // Deleting a view cascades its tables away.
        tx.conn().execute("DELETE FROM views WHERE id = ?1", [other_view.0])?;
        assert!(dt_tables::list_tables(tx.conn(), other_view)?.is_empty());
        Ok(())
    })
    .expect("tx");
}

/// A chunk restriction narrows the table to the chunk's own source file
/// (`dt_scope::resolve_scope`). A view with no chunking has one unit
/// spanning every file, so there is no such chunk and the table would resolve to
/// an empty scope and paint nothing — silently, which is the failure
/// class this refusal exists to prevent.
///
/// Enforced at `save_definition`, the single low-level write, so the
/// Tables tab save and the config-doc restore are both covered.
#[test]
fn a_chunk_restriction_is_refused_where_units_span_all_files() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let tmp = TempDir::new().expect("tempdir");
    let mut db = fresh_db(&tmp);
    let view = make_view(&mut db, "vergl");

    db.with_lifecycle_tx(|tx| view_config::set(tx, view, &ViewConfigKey::ViewChunking, &"none".to_string()))
        .expect("set the chunking");

    let restricted = |name: &str| DtTableDef {
        name: name.to_string(),
        containment_path: None,
        file_ids_json: None,
        restrict_to_current_chunk: true,
        condition: "true".into(),
        style_json: None,
        rows: Vec::new(),
    };

    let refused = db.with_lifecycle_tx(|tx| {
        let id = dt_tables::create_table(tx.conn(), view, "verses")?;
        dt_tables::save_definition(tx.conn(), id, &restricted("verses"))
    });
    let err = refused.expect_err("a restricted table must be refused on this view kind");
    assert!(
        format!("{err}").contains("units span all files"),
        "the error must name why, not just fail: {err}"
    );

    // The same definition is fine once the restriction is dropped —
    // proving the refusal is about the flag, not the table.
    db.with_lifecycle_tx(|tx| {
        let id = dt_tables::create_table(tx.conn(), view, "apparatus")?;
        dt_tables::save_definition(
            tx.conn(),
            id,
            &DtTableDef { restrict_to_current_chunk: false, ..restricted("apparatus") },
        )
    })
    .expect("an unrestricted table saves on the same view");

    // And a `file_based` view still accepts the restriction.
    let seq = make_view(&mut db, "reading");
    db.with_lifecycle_tx(|tx| {
        let id = dt_tables::create_table(tx.conn(), seq, "verses")?;
        dt_tables::save_definition(tx.conn(), id, &restricted("verses"))
    })
    .expect("a file-based view has a chunk to restrict to");
}
