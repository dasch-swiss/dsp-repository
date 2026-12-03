//! Phase 3 acceptance gate for the IR-as-single-source-of-truth
//! refactor (`view_files` accessor + `ViewSpec` materializer).
//!
//! Covers the six cases from the plan:
//!
//! 1. Seed a view + bindings + view_config and `materialize` it back to a `ViewSpec` whose fields
//!    equal the seeded values.
//! 2. Deleting the view cascades `view_files` + `view_config`.
//! 3. Attempting to delete a bound `source_files` row returns the FK constraint error (RESTRICT).
//! 4. `assert_unbound` returns `Err(SourceFileBound)` when the file is bound, `Ok(())` otherwise.
//! 5. Ordering preserved: `tei_files` returned in `sort_index` order.
//! 6. ENVIRONMENT: each test opens its own in-memory IR DB.
//!
//! Lives in `tests/` because the public IR surface re-exports the
//! types we need (`ViewSpec`, `ViewFileKind`, `assert_unbound`, …).
//! Reads through `IrDb::with_lifecycle_tx` because `IrDb::conn()`
//! is `pub(crate)` and integration tests live outside the crate
//! (same pattern as `tests/view_config_roundtrip.rs`).

use datei_store_build::config::{
    AttrMode, BehaviourConfig, ChoiceConfig, ChoiceDisplay, ElementConfig, GranularityConfig, GranularityMode,
    LabelGenerator, LabelPart, Target,
};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::{self, ViewFileKind};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_spec, IrDb, IrError, SourceFileId, ViewId};
use rusqlite::params;
use tempfile::NamedTempFile;

// ---------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------

/// Insert a view and return its id.
fn make_view(db: &mut IrDb, label: &str) -> ViewId {
    db.with_lifecycle_tx(|tx| datei_store_build::ir::db::insert_view_in_conn(tx.conn(), label))
        .expect("insert view")
}

/// Insert a `source_files` row directly (the test owns the lifecycle
/// transaction here — the production helpers
/// (`IrDb::register_source_file`) operate outside a lifecycle txn
/// which is fine for production but inconvenient here).
fn insert_source_file(db: &mut IrDb, original_path: &str, hash: Option<&str>) -> SourceFileId {
    db.with_lifecycle_tx(|tx| {
        tx.conn_mut().execute(
            "INSERT INTO source_files (original_path, storage_path, registered, content_hash, category) \
             VALUES (?1, ?2, 1, ?3, 'tei')",
            params![original_path, original_path, hash],
        )?;
        Ok(SourceFileId(tx.conn().last_insert_rowid()))
    })
    .expect("insert source_file")
}

fn count_rows(db: &mut IrDb, sql: &str, view_id: ViewId) -> i64 {
    db.with_lifecycle_tx(|tx| {
        let n: i64 = tx
            .conn()
            .query_row(sql, params![view_id.0], |r| r.get(0))
            .map_err(IrError::from)?;
        Ok(n)
    })
    .expect("count")
}

// ---------------------------------------------------------------
// 1. Seed + materialize round-trip across every covered key family.
// ---------------------------------------------------------------
#[test]
fn materialize_round_trips_full_view_spec() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "Letters of A.");

    // Three TEI files (out of insertion order), one ODD, one CSS.
    // `original_path` is the file's logical path, relative to the
    // edition's root.
    let tei_a = insert_source_file(&mut db, "tei/a.xml", Some("hash-a"));
    let tei_b = insert_source_file(&mut db, "tei/b.xml", Some("hash-b"));
    let tei_c = insert_source_file(&mut db, "tei/c.xml", Some("hash-c"));
    let odd_one = insert_source_file(&mut db, "odd/schema.odd", None);
    let css_one = insert_source_file(&mut db, "css/style.css", None);

    db.with_lifecycle_tx(|tx| {
        // Bind in *non-sort* order to verify ordering is by
        // `sort_index`, not insertion order.
        view_files::bind_file(tx, view_id, tei_c, ViewFileKind::Tei, 2)?;
        view_files::bind_file(tx, view_id, tei_a, ViewFileKind::Tei, 0)?;
        view_files::bind_file(tx, view_id, tei_b, ViewFileKind::Tei, 1)?;
        view_files::bind_file(tx, view_id, odd_one, ViewFileKind::Odd, 0)?;
        view_files::bind_file(tx, view_id, css_one, ViewFileKind::Css, 0)?;

        // CSS selection.
        view_config::set::<String>(tx, view_id, &ViewConfigKey::CssBaseStylesheet, &"dasch.css".to_string())?;
        // Granularity is per-file only (PR-B removed view-level
        // granularity). See the per-file split config for `b.xml` below.

        // Per-file split config for `b.xml`.
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigMode { source_file_id: tei_b },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: tei_b },
            &"div".to_string(),
        )?;

        // Behaviour override for `persName.levels = true`.
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::BehaviourField { element: "persname".into(), field: "levels".into() },
            &"true".to_string(),
        )?;

        // Choice: default_display = first.
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::ChoiceField { field: "default_display".into() },
            &"first".to_string(),
        )?;

        // Font.
        view_config::set::<String>(
            tx,
            view_id,
            &ViewConfigKey::FontField { field: "default".into() },
            &"junicode".to_string(),
        )?;

        // Per-element overrides.
        view_config::set::<bool>(
            tx,
            view_id,
            &ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() },
            &true,
        )?;
        // Label generator (JSON-at-leaf).
        let lg = LabelGenerator {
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
        view_config::set::<LabelGenerator>(tx, view_id, &ViewConfigKey::ViewLabelGenerator, &lg)?;

        Ok::<(), IrError>(())
    })
    .expect("seed everything");

    // Materialize.
    let spec = db
        .with_lifecycle_tx(|tx| view_spec::materialize(tx.conn(), view_id))
        .expect("materialize");

    // ----- Top-level identity -----
    assert_eq!(spec.view_id, view_id);
    assert_eq!(spec.label, "Letters of A.");

    // ----- File bindings (covers case 5: ordering preserved) -----
    let tei_paths: Vec<&str> = spec.tei_files.iter().map(|r| r.original_path.as_str()).collect();
    assert_eq!(
        tei_paths,
        vec!["tei/a.xml", "tei/b.xml", "tei/c.xml"],
        "tei_files must be in sort_index order"
    );
    assert_eq!(spec.tei_files[0].source_file_id, tei_a);
    assert_eq!(spec.tei_files[0].content_hash.as_deref(), Some("hash-a"));
    assert_eq!(spec.odd_files.len(), 1);
    assert_eq!(spec.odd_files[0].source_file_id, odd_one);
    assert_eq!(spec.css_files.len(), 1);
    assert_eq!(spec.css_files[0].source_file_id, css_one);

    // ----- CSS selection -----
    assert_eq!(spec.css.base_stylesheet.as_deref(), Some("dasch.css"));

    // ----- Granularity (per-file only; view-level removed in PR-B) -----
    let s = spec.split_configs.get(&tei_b).expect("b.xml split config");
    assert_eq!(s.mode, GranularityMode::PerElement);
    assert_eq!(s.split_element.as_deref(), Some("div"));

    // ----- Behaviour -----
    let b = spec.behaviours.get("persname").expect("persname behaviour");
    assert!(b.levels);

    // ----- Choice -----
    assert_eq!(spec.choice.default_display, ChoiceDisplay::First);

    // ----- Per-element -----
    let head = spec.elements.get("head").expect("head element");
    assert!(head.display);

    // ----- Label generator -----
    let lg = spec.label_generator.as_ref().expect("label generator");
    assert_eq!(lg.parts.len(), 2);
}

// ---------------------------------------------------------------
// 2. Deleting the view cascades view_files + view_config.
// ---------------------------------------------------------------
#[test]
fn delete_view_cascades_view_files_and_view_config() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v");
    let sf = insert_source_file(&mut db, "files/tei/x.xml", None);

    db.with_lifecycle_tx(|tx| {
        view_files::bind_file(tx, view_id, sf, ViewFileKind::Tei, 0)?;
        view_config::set::<String>(tx, view_id, &ViewConfigKey::CssBaseStylesheet, &"d.css".to_string())?;
        Ok::<(), IrError>(())
    })
    .expect("seed");

    assert_eq!(
        count_rows(&mut db, "SELECT COUNT(*) FROM view_files WHERE view_id = ?1", view_id,),
        1,
    );
    // The stylesheet row plus the kind and chunking every view is
    // inserted with.
    assert_eq!(
        count_rows(&mut db, "SELECT COUNT(*) FROM view_config WHERE view_id = ?1", view_id,),
        3,
    );

    // Cascade.
    db.with_lifecycle_tx(|tx| {
        tx.conn_mut().execute("DELETE FROM views WHERE id = ?1", params![view_id.0])?;
        Ok::<(), IrError>(())
    })
    .expect("delete view");

    assert_eq!(
        count_rows(&mut db, "SELECT COUNT(*) FROM view_files WHERE view_id = ?1", view_id,),
        0,
        "view_files should cascade-delete",
    );
    assert_eq!(
        count_rows(&mut db, "SELECT COUNT(*) FROM view_config WHERE view_id = ?1", view_id,),
        0,
        "view_config should cascade-delete",
    );

    // The source_files row is untouched (RESTRICT only protects
    // it; cascade goes the other direction).
    let sf_count = db
        .with_lifecycle_tx(|tx| {
            let n: i64 = tx
                .conn()
                .query_row("SELECT COUNT(*) FROM source_files WHERE id = ?1", params![sf.0], |r| r.get(0))
                .map_err(IrError::from)?;
            Ok(n)
        })
        .expect("count source_files");
    assert_eq!(sf_count, 1, "source_files row should survive view delete");
}

// ---------------------------------------------------------------
// 3. Attempting to delete a bound source_files row → FK RESTRICT.
// ---------------------------------------------------------------
#[test]
fn delete_bound_source_file_is_rejected_by_fk_restrict() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v");
    let sf = insert_source_file(&mut db, "files/tei/y.xml", None);

    db.with_lifecycle_tx(|tx| view_files::bind_file(tx, view_id, sf, ViewFileKind::Tei, 0))
        .expect("bind");

    let result = db.with_lifecycle_tx(|tx| {
        tx.conn_mut()
            .execute("DELETE FROM source_files WHERE id = ?1", params![sf.0])
            .map_err(IrError::from)?;
        Ok::<(), IrError>(())
    });

    let err = result.expect_err("FK RESTRICT must reject");
    let msg = format!("{err}");
    assert!(
        msg.contains("FOREIGN KEY") || msg.contains("constraint"),
        "expected FK error, got: {msg}",
    );
}

// ---------------------------------------------------------------
// 4. assert_unbound: Err(SourceFileBound) when bound, Ok(()) otherwise.
// ---------------------------------------------------------------
#[test]
fn assert_unbound_returns_typed_error_when_bound() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "v");
    let sf = insert_source_file(&mut db, "files/tei/z.xml", None);

    // Initially unbound → Ok.
    db.with_lifecycle_tx(|tx| view_files::assert_unbound(tx.conn(), sf))
        .expect("unbound source file should pass");

    // Bind, then assert_unbound must fail.
    db.with_lifecycle_tx(|tx| view_files::bind_file(tx, view_id, sf, ViewFileKind::Tei, 0))
        .expect("bind");

    let result = db.with_lifecycle_tx(|tx| view_files::assert_unbound(tx.conn(), sf));
    let err = result.expect_err("assert_unbound must reject bound file");
    assert!(
        matches!(
            err,
            IrError::SourceFileBound {
                source_file_id,
                binding_count: 1,
            } if source_file_id == sf.0
        ),
        "wrong error variant: {err:?}",
    );

    // Unbind, then it passes again.
    db.with_lifecycle_tx(|tx| view_files::unbind_file(tx, view_id, sf, ViewFileKind::Tei).map(|_| ()))
        .expect("unbind");
    db.with_lifecycle_tx(|tx| view_files::assert_unbound(tx.conn(), sf))
        .expect("unbound after unbind");
}

// ---------------------------------------------------------------
// 5. Empty view materializes to defaults (no rows → spec defaults).
// ---------------------------------------------------------------
#[test]
fn materialize_empty_view_returns_defaults() {
    let mut db = IrDb::open_in_memory().expect("open ir");
    let view_id = make_view(&mut db, "fresh");

    let spec = db
        .with_lifecycle_tx(|tx| view_spec::materialize(tx.conn(), view_id))
        .expect("materialize empty");

    assert_eq!(spec.label, "fresh");
    assert!(spec.tei_files.is_empty());
    assert!(spec.odd_files.is_empty());
    assert!(spec.css_files.is_empty());
    assert!(spec.css.base_stylesheet.is_none());
    // Default granularity = PerFile.
    assert_eq!(spec.granularity.mode, GranularityMode::PerFile);
    assert!(spec.split_configs.is_empty());
    assert!(spec.behaviours.is_empty());
    assert_eq!(spec.choice.default_display, ChoiceConfig::default().default_display,);
    assert!(spec.elements.is_empty());
    assert!(spec.label_generator.is_none());
    // Make sure the unused defaults don't get reported as errors.
    let _ = (
        GranularityConfig::default(),
        BehaviourConfig { element: "x".into(), levels: false },
        ElementConfig::default(),
    );
}

// ---------------------------------------------------------------
// 6. materialize on missing view returns NotFound.
// ---------------------------------------------------------------
#[test]
fn materialize_missing_view_is_not_found() {
    let mut db = IrDb::open_in_memory().expect("open ir");

    let result = db.with_lifecycle_tx(|tx| view_spec::materialize(tx.conn(), ViewId(999_999)));
    let err = result.expect_err("must error on missing view");
    assert!(matches!(err, IrError::NotFound(_)), "wrong variant: {err:?}");
}

// ---------------------------------------------------------------
// 7. Per-file split_config overrides survive a DB close + reopen.
//
// This is the regression gate for the user-reported issue that
// motivated this refactor: per-file granularity overrides written
// via `view_config::set` for `SplitConfigMode` / `SplitConfigSplitElement`
// MUST be readable after the DB process restarts.
//
// Plan §Step 13.4: "write a `SplitConfigMode` and
// `SplitConfigSplitElement` for some `source_file_id` via
// `view_config::set`, drop the connection, reopen the DB, call
// `materialize` again, assert the override is still in
// `ViewSpec.split_configs`."
//
// We use a real on-disk DB (`IrDb::open(&path)`) — `open_in_memory`
// would be wiped on close.
// ---------------------------------------------------------------
#[test]
fn per_file_split_config_survives_restart() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    // --- Phase 1: write the override and close. ---
    let (view_id, sf_id) = {
        let mut db = IrDb::open(&path).expect("open ir (phase 1)");
        let view_id = make_view(&mut db, "Letters of A.");
        let sf_id = insert_source_file(&mut db, "files/tei/a.xml", Some("hash-a"));

        db.with_lifecycle_tx(|tx| {
            view_files::bind_file(tx, view_id, sf_id, ViewFileKind::Tei, 0)?;

            // Per-file override: per_element + split on <pb/>.
            view_config::set::<String>(
                tx,
                view_id,
                &ViewConfigKey::SplitConfigMode { source_file_id: sf_id },
                &"per_element".to_string(),
            )?;
            view_config::set::<String>(
                tx,
                view_id,
                &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf_id },
                &"pb".to_string(),
            )?;
            view_config::set::<String>(
                tx,
                view_id,
                &ViewConfigKey::SplitConfigSplitPath { source_file_id: sf_id },
                &r#"[{"name":"body","attributes":[]},{"name":"div","attributes":[]}]"#.to_string(),
            )?;
            Ok::<(), IrError>(())
        })
        .expect("seed override");

        db.close().expect("close ir (phase 1)");
        (view_id, sf_id)
    };

    // --- Phase 2: reopen and materialize; override must survive. ---
    let mut db = IrDb::open(&path).expect("open ir (phase 2)");
    let spec = db
        .with_lifecycle_tx(|tx| view_spec::materialize(tx.conn(), view_id))
        .expect("materialize after restart");

    let s = spec.split_configs.get(&sf_id).expect("per-file override must survive restart");
    assert_eq!(s.mode, GranularityMode::PerElement, "mode override must survive restart");
    assert_eq!(
        s.split_element.as_deref(),
        Some("pb"),
        "split_element override must survive restart"
    );
    assert_eq!(
        s.split_path.as_deref().map(|p| p.len()),
        Some(2),
        "split_path override must survive restart"
    );
    assert_eq!(
        s.split_path.as_ref().and_then(|p| p.last()).map(|seg| seg.name.as_str()),
        Some("div"),
        "the path's leaf segment must survive restart"
    );
}
