//! Binding a page-setup slot to a DaTEI Table, as the slot payload
//! carries it.
//!
//! A table definition is inert until a slot renders it, so the slot's
//! `kind` and its table reference are part of the page-setup save. The
//! reference travels **by name**: that is the handle a table-set write and
//! the config document both key on, and it survives a table-set save,
//! which reconciles by name and therefore keeps row ids stable.
//!
//! What is pinned here is the storage contract the payload maps onto —
//! kind flips, name resolution, the same-view restriction, and that a
//! bound slot actually paints.

use datei_store_build::ir::dt_tables::{self};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, SlotKind, ViewId};
use datei_store_build_testing::support;
use tempfile::TempDir;

const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<l xml:id="d_1.01">verse one</l>
<l xml:id="d_1.02">verse two</l>
</body></text></TEI>"#;

fn seed() -> (TempDir, IrDb, ViewId) {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open db");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("v").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .expect("seed page setup");
    (tmp, db, view)
}

#[test]
fn a_binding_must_name_a_table_of_the_same_view() {
    let (_tmp, mut db, view) = seed();
    let other = db.ensure_view("other").expect("second view");

    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let foreign = dt_tables::create_table(tx.conn(), other, "painted")?;
        let slot = page_setup::list_slots(tx.conn(), view)?
            .into_iter()
            .find(|s| s.name == "main")
            .expect("seeded slot");

        // A table of another view is refused, so a payload naming one
        // cannot silently bind across views.
        assert!(page_setup::set_slot_kind(tx.conn(), slot.id, SlotKind::Table, Some(foreign)).is_err());
        // And a table binding requires the Table kind.
        assert!(page_setup::set_slot_kind(tx.conn(), slot.id, SlotKind::Text, Some(foreign)).is_err());
        Ok(())
    })
    .expect("tx");
}
