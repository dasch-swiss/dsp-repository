//! Phase 2 acceptance gate — page-setup slot model
//! (`docs/specs/2026-07-13-page-setup-slot-model-plan.md`).
//!
//! The IR default `PointerConfig` was narrowed from `None` to
//! `PositiveList { attributes: [target, ref, from, to], elements: None }`.
//! The four attributes are exactly the ones the slot model's
//! `filter_refs_*` flags rely on; nothing else needs to be captured
//! at load time.
//!
//! This test asserts the end-to-end effect of that change: load
//! under the default config over a canonical fixture with pointer-
//! bearing attributes from BOTH the narrowed set (target/ref/from/to)
//! and the wider `data.pointer` set (corresp/hand) produces
//! `ref_edges` rows ONLY for the four narrowed attributes.
//!
//! We intentionally do NOT call `set_pointer_config` — the whole
//! point is to verify what a freshly opened DB does out of the box.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig};
use rusqlite::Connection;
use tempfile::NamedTempFile;

#[test]
fn default_pointer_config_is_positive_list_of_four_attrs() {
    // Belt-and-braces: the Rust-side `PointerConfig::default()` must
    // agree with the SQL-side seeded row (see
    // `tests/project_metadata_roundtrip.
    // rs::fresh_db_default_pointer_config_is_positive_list_of_pointer_attrs`
    // for the storage-round-trip counterpart).
    let cfg = PointerConfig::default();
    assert_eq!(
        cfg,
        PointerConfig::PositiveList {
            attributes: vec![
                "target".to_string(),
                "ref".to_string(),
                "from".to_string(),
                "to".to_string(),
            ],
            elements: None,
        }
    );
}

#[test]
fn fresh_db_captures_only_the_four_narrowed_attributes() {
    // Canonical fixture: two in-file anchors and one element that
    // carries every attribute we care about — the four narrowed ones
    // (`target`, `ref`, `from`, `to`) plus two that used to be in
    // `PointerConfig::All` but are no longer captured by default
    // (`corresp`, `hand`). All values point at `#a` or `#b` so the
    // resolver can produce an edge if the config lets it.
    //
    // TEI note: `<seg>` doesn't ordinarily carry `from`/`to`
    // together — those are `<span>`-family attributes. The fixture
    // is deliberately synthetic to exercise the config path, not to
    // be TEI-valid.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<anchor xml:id="a"/>
<anchor xml:id="b"/>
<seg target="#a" ref="#a" from="#a" to="#b" corresp="#a" hand="#b">x</seg>
</body></text></TEI>"##;

    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();

    // No set_pointer_config — we're testing the fresh-db default.
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("p.xml").unwrap(),
            "p.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();
    db.close().unwrap();

    // Peek at `ref_edges` through a raw connection. Group by
    // `attr_name` so the failure message is legible when the
    // set drifts.
    let conn = Connection::open(&path).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT attr_name, COUNT(*) \
             FROM ref_edges \
             GROUP BY attr_name \
             ORDER BY attr_name",
        )
        .unwrap();
    let rows: Vec<(String, i64)> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();

    // Alphabetical by attribute name: from, ref, target, to.
    // `#b` for `to` still resolves to the second anchor; every other
    // attribute points at `#a`. Six edges total (four rows here, but
    // `to` also has one edge — the four attrs from the narrowed
    // set each produce exactly one edge). `corresp` and `hand` MUST
    // NOT appear.
    assert_eq!(
        rows,
        vec![
            ("from".to_string(), 1),
            ("ref".to_string(), 1),
            ("target".to_string(), 1),
            ("to".to_string(), 1),
        ],
        "default pointer_config must produce ref_edges only for target/ref/from/to; got {rows:?}"
    );
}
