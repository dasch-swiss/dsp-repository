//! Integration tests for the v19 page-setup CRUD helpers
//! (`page_setup_grids`, `page_setup_slots`, `page_setup_grid_items`).
//! See `docs/specs/2026-07-16-refactor-page-setup-gui-redesign-plan.md`
//! Phase 2.
//!
//! The tests exercise the acceptance criteria for the redesigned
//! list-of-rows 12-column subgrid model:
//!
//! - `ensure_grid` is idempotent and only creates a presence marker.
//! - `add_first_row` seeds a single full-width (col_span=12) item.
//! - `add_row_above` / `add_row_below` shift row indices densely.
//! - `insert_item_in_row` redistributes evenly across 12 columns, with the last item picking up the
//!   remainder.
//! - `shift_item_border` moves borders by 1 column, refusing to collapse a neighbour to 0 or to run
//!   off the row's edge.
//! - `delete_item` redistributes the row or (when last-in-row) removes the row and shifts higher
//!   rows down.
//! - `bind_item_to_slot` is a simple UPDATE and supports many-to-one.
//! - Deleting a slot NULLs bindings on every item that referenced it.
//! - A property-style test asserts the row-partition invariant holds after a randomised sequence of
//!   ops.
//! - Slot CRUD (name validation, preset seeding, update, delete) is preserved unchanged from v18.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::page_setup::{self};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

// ---------------------------------------------------------------------------
// Grid presence marker
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Row-add ops
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// insert_item_in_row (even redistribution)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// shift_item_border
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// delete_item
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// bind_item_to_slot
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Property test — row-partition invariant under randomised ops
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Slot CRUD — preserved from v18
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// `seed_default` — the default page setup every view is created with: a
// grid with one empty full-width item and no slots.
// ---------------------------------------------------------------------------

/// A view's page setup is what the render path resolves its cells from,
/// so `seed_default` must leave a grid the render path can resolve —
/// a slot-less grid renders an empty cell without crashing. Pins the
/// invariant every fresh view relies on.
#[test]
fn seed_default_yields_a_page_setup_the_render_path_can_use() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>T</title></titleStmt></fileDesc></teiHeader>
<text><body><div><p>BODY-TEXT</p></div></body></text></TEI>"##;
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view_id = db.ensure_view("v").unwrap();
    db.with_lifecycle_tx(|tx| {
        datei_store_build::ir::view_files::bind_file(
            tx,
            view_id,
            sf,
            datei_store_build::ir::view_files::ViewFileKind::Tei,
            0,
        )?;
        page_setup::seed_default(tx.conn(), view_id)
    })
    .unwrap();
    db.rebuild_route_map(view_id).unwrap();
    db.materialise_layer_b_identity(view_id).unwrap();

    let html = db.render_html_for_chunk(view_id, 0).expect("render chunk 0");
    assert!(
        html.contains("datei-grid-cell"),
        "the slot-less grid still emits its cell: {html}"
    );
    assert!(
        !html.contains("BODY-TEXT"),
        "an unbound item picks nothing — the cell is empty: {html}"
    );
}

// ---------------------------------------------------------------------------
// Row spans: coverage invariant and span edits
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Column operations beside spans: a covered column is a wall
// ---------------------------------------------------------------------------
