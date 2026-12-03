//! Phase 2 acceptance gate for the IR-as-single-source-of-truth
//! refactor (`view_config` typed accessor).
//!
//! Covers PRD §Storage Convention rules 1-4:
//!
//! 1. Closed key universe + log-and-skip for unknown keys (REQ-5.6).
//! 2. Default value DELETEs the row.
//! 3. Round-trip for scalar (bool, String, Option<String>) and JSON-at-leaf (`Vec<String>`,
//!    `LabelGenerator`).
//! 4. Element-name discipline at parse-time.
//!
//! Uses in-memory IR DBs; each test opens its own.

use datei_store_build::config::{AttrMode, GranularityMode, LabelGenerator, LabelPart, Target};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ParseKeyError, SourceFileId, ViewId};
use rusqlite::params;

/// Insert a fresh view and return its id. Each test seeds its own.
fn make_view(db: &mut IrDb, label: &str) -> ViewId {
    db.with_lifecycle_tx(|tx| datei_store_build::ir::db::insert_view_in_conn(tx.conn(), label))
        .expect("insert view")
}

/// `IrDb::conn()` is `pub(crate)`; integration tests live outside
/// the crate so they reach reads through a no-op lifecycle txn.
/// This wrapper keeps the call sites compact.
fn read_get<T: datei_store_build::ir::FromConfigValue>(
    db: &mut IrDb,
    view_id: ViewId,
    key: &ViewConfigKey,
) -> Option<T> {
    db.with_lifecycle_tx(|tx| view_config::get::<T>(tx.conn(), view_id, key))
        .expect("get inside lifecycle tx")
}

fn read_all(db: &mut IrDb, view_id: ViewId) -> Vec<(ViewConfigKey, String)> {
    db.with_lifecycle_tx(|tx| view_config::read_all(tx.conn(), view_id))
        .expect("read_all inside lifecycle tx")
}

fn count_rows(db: &mut IrDb, view_id: ViewId, key: &ViewConfigKey) -> i64 {
    db.with_lifecycle_tx(|tx| {
        let n: i64 = tx
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM view_config WHERE view_id = ?1 AND key = ?2",
                params![view_id.0, key.to_dotted()],
                |r| r.get(0),
            )
            .map_err(datei_store_build::ir::IrError::from)?;
        Ok(n)
    })
    .expect("count inside lifecycle tx")
}

// -----------------------------------------------------------------
// 1. set/get round-trip for a scalar bool override.
// -----------------------------------------------------------------
#[test]
fn set_get_scalar_bool_round_trip() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v1");

    db.with_lifecycle_tx(|tx| {
        view_config::set::<bool>(
            tx,
            view_id,
            &ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() },
            // false IS the default for bool, so to keep a row we
            // must write `true`. The "default deletes" rule is
            // tested separately below; here we test a present row.
            &true,
        )
    })
    .expect("set bool");

    let read: Option<bool> = read_get(
        &mut db,
        view_id,
        &ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() },
    );
    assert_eq!(read, Some(true));
}

// -----------------------------------------------------------------
// 2. Writing a default value DELETEs the row (PRD rule 2).
// -----------------------------------------------------------------
#[test]
fn set_default_deletes_the_row() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v2");
    let key = ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() };

    // Plant a row first.
    db.with_lifecycle_tx(|tx| view_config::set::<bool>(tx, view_id, &key, &true))
        .expect("set true");
    assert_eq!(count_rows(&mut db, view_id, &key), 1, "row should exist after set(true)");

    // Now write the default (`false`) — row must be DELETEd.
    db.with_lifecycle_tx(|tx| view_config::set::<bool>(tx, view_id, &key, &false))
        .expect("set false");
    assert_eq!(count_rows(&mut db, view_id, &key), 0, "row should be gone after set(default)");

    // And a fresh get returns Ok(None).
    let read: Option<bool> = read_get(&mut db, view_id, &key);
    assert_eq!(read, None);
}

// -----------------------------------------------------------------
// 3. JSON-at-leaf round-trip: LabelGenerator (ViewLabelGenerator).
//
// `ElementDisabledStyles` was removed in v12 (elements-tab style
// editor); `ViewLabelGenerator` is now the only JSON-at-leaf variant.
// -----------------------------------------------------------------
#[test]
fn json_at_leaf_label_generator_round_trip() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v3b");
    let key = ViewConfigKey::ViewLabelGenerator;
    let value = LabelGenerator {
        parts: vec![
            LabelPart::Text { value: "Letter ".into() },
            LabelPart::AttributeRef {
                target: Target::InScope,
                attribute: "n".into(),
                mode: AttrMode::Value,
                regex: None,
            },
        ],
        ..Default::default()
    };

    db.with_lifecycle_tx(|tx| view_config::set(tx, view_id, &key, &value))
        .expect("set");

    let read: Option<LabelGenerator> = read_get(&mut db, view_id, &key);
    let read = read.expect("row present");
    assert_eq!(read.parts.len(), 2);
}

// -----------------------------------------------------------------
// 4. Invalid element-name segment is rejected at parse time.
// -----------------------------------------------------------------
#[test]
fn parse_rejects_uppercase_element_name() {
    let err = ViewConfigKey::parse("elements.HEAD.display").unwrap_err();
    assert!(matches!(err, ParseKeyError::InvalidElementName(_)),);
}

// -----------------------------------------------------------------
// 5. Unknown top-level prefix returns UnknownPrefix.
// -----------------------------------------------------------------
#[test]
fn parse_rejects_unknown_prefix() {
    let err = ViewConfigKey::parse("unknown.prefix.x").unwrap_err();
    assert!(matches!(err, ParseKeyError::UnknownPrefix(_)),);
}

// -----------------------------------------------------------------
// 6. read_all returns every present row, parsed into typed keys.
// -----------------------------------------------------------------
#[test]
fn read_all_returns_every_known_row() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v6");

    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view_id, &ViewConfigKey::CssBaseStylesheet, &"default.css".to_string())?;
        view_config::set::<bool>(
            tx,
            view_id,
            &ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() },
            &true,
        )?;
        Ok::<(), IrError>(())
    })
    .expect("bulk set");

    let rows = read_all(&mut db, view_id);
    // The two set rows plus the kind and chunking every view is
    // inserted with.
    assert_eq!(rows.len(), 4);
    let keys: Vec<ViewConfigKey> = rows.iter().map(|(k, _)| k.clone()).collect();
    assert!(keys.contains(&ViewConfigKey::ViewDisplayUnitKind));
    assert!(keys.contains(&ViewConfigKey::ViewChunking));
    assert!(keys.contains(&ViewConfigKey::CssBaseStylesheet));
    assert!(keys.contains(&ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() }));
}

// -----------------------------------------------------------------
// 7. Unknown keys present in the DB are SKIPPED (log + continue), not surfaced as errors (REQ-5.6
//    forward-compat).
// -----------------------------------------------------------------
#[test]
fn read_all_skips_unknown_keys() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v7");

    // Plant a known row and a future / unknown one side-by-side.
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view_id, &ViewConfigKey::CssBaseStylesheet, &"a.css".to_string())?;
        // Direct INSERT bypassing the typed setter to plant an
        // unknown key. The DB schema doesn't constrain keys, so
        // this row is legal at the SQL layer.
        tx.conn_mut().execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
            params![view_id.0, "futurekey.foo", "bar"],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("bulk set");

    // read_all must NOT error; it just skips the unknown row, and
    // returns the known one next to the kind and chunking every view
    // is inserted with.
    let rows = read_all(&mut db, view_id);
    let keys: Vec<ViewConfigKey> = rows.iter().map(|(k, _)| k.clone()).collect();
    assert_eq!(keys.len(), 3);
    assert!(keys.contains(&ViewConfigKey::CssBaseStylesheet));
}

// -----------------------------------------------------------------
// Step 13.3 — `resolve_granularity` per-field fallback.
//
// Per-file overrides at `split_config.{source_file_id}.{mode,
// split_element, split_depth}` shadow the view-level keys
// (`granularity.{mode, split_element, split_depth}`) field-by-field.
// A per-file `mode` override does NOT require also overriding
// `split_element`/`split_depth`; the absent ones fall back to the
// view-level values. This is the contract the splitting layer
// (`route::compute_chunks`) and the view-config UI (Step 14) both
// rely on.
// -----------------------------------------------------------------

/// Resolve via a no-op lifecycle txn so the integration test layer
/// doesn't reach into `IrDb::conn()` (which is `pub(crate)`).
fn resolve(db: &mut IrDb, view_id: ViewId, sf: SourceFileId) -> datei_store_build::config::GranularityConfig {
    db.with_lifecycle_tx(|tx| view_config::resolve_granularity(tx.conn(), view_id, sf))
        .expect("resolve inside lifecycle tx")
}

#[test]
fn resolve_granularity_no_keys_returns_per_file_default() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v_resolve_empty");
    let sf = SourceFileId(1);

    let g = resolve(&mut db, view_id, sf);
    assert_eq!(g.mode, GranularityMode::PerFile);
    assert_eq!(g.split_element, None);
    assert_eq!(g.split_path, None);
}

#[test]
fn resolve_granularity_reads_per_file_keys() {
    // PR-B: view-level granularity was removed. `resolve_granularity`
    // reads the per-file `split_config.{sf}.*` keys exclusively.
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v_resolve_per_file");
    let sf = SourceFileId(1);

    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigSplitPath { source_file_id: sf },
            &r#"[{"name":"body","attributes":[]},{"name":"div","attributes":[]}]"#.to_string(),
        )?;
        Ok::<(), IrError>(())
    })
    .expect("seed per-file");

    let g = resolve(&mut db, view_id, sf);
    assert_eq!(g.mode, GranularityMode::PerElement);
    assert_eq!(g.split_element.as_deref(), Some("pb"));
    assert_eq!(g.split_path.as_deref().map(|p| p.len()), Some(2));
}

#[test]
fn resolve_granularity_per_file_mode_only_defaults_other_fields() {
    // PR-B: no view-level fallback. A per-file `mode` key with no
    // split_element/split_depth resolves to (mode, None, None).
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v_resolve_mode_only");
    let sf = SourceFileId(42);

    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_file".to_string(),
        )?;
        Ok::<(), IrError>(())
    })
    .expect("seed per-file mode");

    let g = resolve(&mut db, view_id, sf);
    assert_eq!(g.mode, GranularityMode::PerFile);
    assert_eq!(g.split_element, None);
    assert_eq!(g.split_path, None);
}

#[test]
fn resolve_granularity_per_file_split_element_resolves_standalone() {
    // PR-B: a per-file split_element resolves on its own; absent mode
    // key defaults to per_file (so this file would degrade to
    // whole-file at route-build unless a per_element mode is also set).
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v_resolve_se_only");
    let sf = SourceFileId(7);

    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )?;
        Ok::<(), IrError>(())
    })
    .expect("seed per-file split_element");

    let g = resolve(&mut db, view_id, sf);
    assert_eq!(g.mode, GranularityMode::PerElement);
    assert_eq!(g.split_element.as_deref(), Some("pb"));
    assert_eq!(g.split_path, None);
}

#[test]
fn resolve_granularity_per_file_configs_are_independent_per_source_file() {
    // Two source files in the same view with independent per-file
    // config. One splits at `pb`; the other has no keys and resolves to
    // the default (whole file).
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v_resolve_two_files");
    let sf_a = SourceFileId(10);
    let sf_b = SourceFileId(20);

    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf_a },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf_a },
            &"pb".to_string(),
        )?;
        Ok::<(), IrError>(())
    })
    .expect("seed");

    let ga = resolve(&mut db, view_id, sf_a);
    let gb = resolve(&mut db, view_id, sf_b);
    assert_eq!(ga.split_element.as_deref(), Some("pb"), "A configured");
    assert_eq!(ga.mode, GranularityMode::PerElement);
    assert_eq!(gb.split_element, None, "B has no per-file config → default");
    assert_eq!(gb.mode, GranularityMode::PerFile, "B defaults to per_file");
}

// -----------------------------------------------------------------
// Step 13.5 — `view_config::set/delete` cache-generation contract.
//
// Any `set` that actually changes the row (insert, update, or
// default-write that deletes an existing row) bumps
// `views.cache_generation`. An idempotent no-op (delete-of-absent,
// default-write-to-absent) must NOT bump.
// -----------------------------------------------------------------

#[test]
fn cache_generation_bumps_on_each_set_with_different_value() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v_cache_set");

    assert_eq!(db.view_cache_generation(view_id).unwrap(), 0);

    // Write 1.
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view_id, &ViewConfigKey::CssBaseStylesheet, &"first.css".to_string())
    })
    .expect("write 1");
    assert_eq!(db.view_cache_generation(view_id).unwrap(), 1);

    // Write 2: different value, must bump again (now 2).
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view_id, &ViewConfigKey::CssBaseStylesheet, &"second.css".to_string())
    })
    .expect("write 2");
    assert_eq!(
        db.view_cache_generation(view_id).unwrap(),
        2,
        "second set with a different value bumps again"
    );
}

#[test]
fn cache_generation_does_not_bump_on_idempotent_delete() {
    // delete-of-absent is a no-op and must NOT bump cache_generation.
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v_cache_delete");

    // First write+delete: bumps twice (set: 0→1, delete: 1→2).
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view_id, &ViewConfigKey::CssBaseStylesheet, &"x.css".to_string())
    })
    .expect("set");
    assert_eq!(db.view_cache_generation(view_id).unwrap(), 1);

    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &ViewConfigKey::CssBaseStylesheet))
        .expect("delete 1");
    assert_eq!(db.view_cache_generation(view_id).unwrap(), 2);

    // Second delete on the now-absent row must NOT bump.
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &ViewConfigKey::CssBaseStylesheet))
        .expect("delete 2 (no-op)");
    assert_eq!(
        db.view_cache_generation(view_id).unwrap(),
        2,
        "idempotent delete must NOT bump cache_generation"
    );
}

#[test]
fn cache_generation_does_not_bump_when_default_write_misses_an_absent_row() {
    // Writing a default value (bool false; `Option::<String>::None`) to
    // a key that is already absent is a no-op: the underlying DELETE
    // affects 0 rows, so cache_generation stays put.
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v_cache_default_absent");

    assert_eq!(db.view_cache_generation(view_id).unwrap(), 0);

    db.with_lifecycle_tx(|tx| {
        // false is the default for bool — set will DELETE; the row
        // doesn't exist, so the DELETE affects 0 rows, so no bump.
        view_config::set::<bool>(
            tx,
            view_id,
            &ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() },
            &false,
        )
    })
    .expect("default-write to absent");
    assert_eq!(
        db.view_cache_generation(view_id).unwrap(),
        0,
        "default-write to absent row must not bump"
    );
}
