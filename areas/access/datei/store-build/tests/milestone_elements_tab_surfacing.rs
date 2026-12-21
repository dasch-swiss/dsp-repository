//! Surfacing of propagated element attributes: milestone attributes
//! (`docs/src/datei/milestones.md`).
//!
//! `list_attributes_for_element_in_view` (the option source
//! for building variant selectors) must offer `ms-{kind}-{attr}` options for
//! every propagating milestone kind, so a user can build
//! `[data-ms-{kind}-{attr}="…"]` CSS variant selectors. `none` kinds are
//! excluded; `some` restricts to the enabled attributes.

use datei_store_build::ir::view_config::{self as ir_view_config, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig, ViewId};
use tempfile::NamedTempFile;

fn seed() -> (NamedTempFile, IrDb, ViewId) {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<cb xml:id="d007b"/>
<handShift new="#h2"/>
<pb n="6" facs="#f6"/>
<milestone unit="chapter" n="1"/>
<p>content</p>
<ptr target="#t"/>
</body></text></TEI>"##;
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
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
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    (tmp, db, view)
}

fn set_mode(db: &mut IrDb, view: ViewId, kind: &str, mode: &str) {
    let kind = kind.to_string();
    let mode = mode.to_string();
    db.with_lifecycle_tx(|tx| {
        ir_view_config::set::<String>(tx, view, &ViewConfigKey::MilestonePropMode { kind }, &mode)
    })
    .unwrap();
}

fn set_attrs(db: &mut IrDb, view: ViewId, kind: &str, attrs: &[&str]) {
    let kind = kind.to_string();
    let json = serde_json::to_string(&attrs.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
    db.with_lifecycle_tx(|tx| {
        ir_view_config::set::<String>(tx, view, &ViewConfigKey::MilestonePropAttrs { kind }, &json)
    })
    .unwrap();
}

fn attr_names(db: &IrDb, view: ViewId, element: &str) -> Vec<String> {
    db.list_attributes_for_element_in_view(view, element)
        .unwrap()
        .into_iter()
        .map(|(n, _v)| n)
        .collect()
}

// Kinds set to `all` surface their attrs as ms-* options on any
// element (here `p`). A kind left at the default (`none`, e.g. `ptr`) is
// NOT surfaced.
#[test]
fn ac9_ms_options_surfaced_for_propagating_kinds() {
    let (_tmp, mut db, view) = seed();
    // Opt these kinds into propagation (default is now `none`).
    for k in ["cb", "handshift", "pb", "milestone-chapter"] {
        set_mode(&mut db, view, k, "all");
    }
    // `ptr` intentionally left at the default `none`.
    let names = attr_names(&db, view, "p");

    // cb → xml:id ; handShift → new ; pb → n, facs ; milestone[chapter] → n
    assert!(names.iter().any(|n| n == "ms-cb-xml-id"), "cb xml:id: {names:?}");
    assert!(names.iter().any(|n| n == "ms-handshift-new"), "handShift new");
    assert!(names.iter().any(|n| n == "ms-pb-n"), "pb n");
    assert!(names.iter().any(|n| n == "ms-pb-facs"), "pb facs");
    assert!(
        names.iter().any(|n| n == "ms-milestone-chapter-n"),
        "per-unit milestone: {names:?}"
    );

    // ptr defaults to `none` (linking milestone) → no ms-ptr-* option.
    assert!(
        !names.iter().any(|n| n.starts_with("ms-ptr-")),
        "linking milestone ptr not surfaced: {names:?}"
    );
}

// `none` mode removes a kind's options; `some` restricts to enabled attrs.
#[test]
fn none_excluded_and_some_restricts() {
    let (_tmp, mut db, view) = seed();
    set_mode(&mut db, view, "handshift", "none");
    set_mode(&mut db, view, "pb", "some");
    set_attrs(&mut db, view, "pb", &["n"]);

    let names = attr_names(&db, view, "p");

    assert!(
        !names.iter().any(|n| n.starts_with("ms-handshift-")),
        "handShift set to none → no options: {names:?}"
    );
    assert!(names.iter().any(|n| n == "ms-pb-n"), "pb n still offered");
    assert!(
        !names.iter().any(|n| n == "ms-pb-facs"),
        "pb some/only-n → facs not offered: {names:?}"
    );
}

// Invariant: milestones themselves never carry `data-ms-*` at render,
// so the picker must not advertise `ms-*` variants on milestone
// elements — regardless of any propagation/carry-in setting.
#[test]
fn ms_options_not_offered_on_milestone_elements() {
    let (_tmp, mut db, view) = seed();
    for k in ["cb", "handshift", "pb", "milestone-chapter", "ptr"] {
        set_mode(&mut db, view, k, "all");
    }
    for element in ["pb", "cb", "handShift", "milestone", "ptr"] {
        let names = attr_names(&db, view, element);
        assert!(
            !names.iter().any(|n| n.starts_with("ms-")),
            "milestone <{element}>: no ms-* options should be offered: {names:?}"
        );
    }
    // Non-milestone element still gets ms-* options — this test isolates
    // the milestone-side suppression from the general surfacing feature.
    let p_names = attr_names(&db, view, "p");
    assert!(
        p_names.iter().any(|n| n.starts_with("ms-")),
        "non-milestone <p> still gets ms-* options: {p_names:?}"
    );
}
