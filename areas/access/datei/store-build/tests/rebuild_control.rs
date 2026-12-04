//! The Rebuild's `Control`: a cancellation asked before each step and between the units of work
//! inside it, and the test seam that fails a step's writes.

use std::cell::Cell;
use std::collections::HashMap;

use datei_store_build::ir::config_doc::ConfigDoc;
use datei_store_build::ir::search_index::BuildProgress;
use datei_store_build::ir::IrDb;
use datei_store_build::rebuild::{rebuild_with, Control, RebuildError, RebuildProgress, RebuildStep, StepFailure};
use datei_store_build_testing::{config_toml, fixture};

/// The fixture's `main` view, published with a table prepared per chunk, so the navigation has
/// units to prepare.
fn fixture_with_navigation() -> (datei_store_build::files::ProjectFiles, ConfigDoc) {
    let (files, _) = fixture();
    let table = r#"
[[views.config]]
key = "view.published"
value = "true"

[[views.tables]]
name = "paragraphs"
files = { all = true }
restrict_to_current_chunk = true
condition = "true"

[[views.tables.rows]]
name = "paragraph"
picker_element = "p"
condition = "true"

[[views.tables.rows.cells]]
condition = "true"
value_json = '[{"type":"node"}]'

[[views]]
name = "driven"
"#;
    let toml = config_toml().replacen("\n[[views]]\nname = \"driven\"\n", table, 1);
    assert_ne!(toml, config_toml(), "the table is inserted into the `main` view");
    (files, ConfigDoc::parse(&toml).expect("the configuration parses"))
}

/// Rebuilds the fixture in memory, cancelled once `cancelled` has been asked `after` times.
fn cancelled_after(after: usize) -> (Result<(), RebuildError>, Vec<RebuildStep>, IrDb) {
    let (files, doc) = fixture();
    let mut db = IrDb::open_in_memory().unwrap();
    let asked = Cell::new(0);
    let cancelled = || {
        asked.set(asked.get() + 1);
        asked.get() > after
    };
    let mut started = Vec::new();
    let control = Control { cancelled: Some(&cancelled), ..Control::default() };
    let progress = |p| {
        if let RebuildProgress::StepStarted(step) = p {
            started.push(step);
        }
    };
    let result = rebuild_with(&mut db, &files, &doc, progress, &control).map(|_| ());
    (result, started, db)
}

fn source_files(db: &IrDb) -> i64 {
    count(db, "source_files")
}

fn count(db: &IrDb, table: &str) -> i64 {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// How often each step asks `cancelled` in a full rebuild of the fixture, its entry included.
fn checks_per_step() -> HashMap<RebuildStep, usize> {
    let (files, doc) = fixture_with_navigation();
    let mut db = IrDb::open_in_memory().unwrap();
    let current = Cell::new(None);
    let checks = std::cell::RefCell::new(HashMap::new());
    let counting = || {
        *checks.borrow_mut().entry(current.get().unwrap()).or_insert(0) += 1;
        false
    };
    let control = Control { cancelled: Some(&counting), ..Control::default() };
    let progress = |p| {
        if let RebuildProgress::StepStarted(step) = p {
            current.set(Some(step));
        }
    };
    rebuild_with(&mut db, &files, &doc, progress, &control).expect("the fixture rebuilds");
    checks.into_inner()
}

/// Rebuilds the fixture in memory, cancelled at the `nth` check `step` asks, its entry being the
/// first.
fn cancelled_inside(step: RebuildStep, nth: usize) -> (Result<(), RebuildError>, IrDb) {
    let (files, doc) = fixture_with_navigation();
    let mut db = IrDb::open_in_memory().unwrap();
    let current = Cell::new(None);
    let asked = Cell::new(0);
    let cancelled = || {
        if current.get() != Some(step) {
            return false;
        }
        asked.set(asked.get() + 1);
        asked.get() == nth
    };
    let control = Control { cancelled: Some(&cancelled), ..Control::default() };
    let progress = |p| {
        if let RebuildProgress::StepStarted(step) = p {
            current.set(Some(step));
        }
    };
    let result = rebuild_with(&mut db, &files, &doc, progress, &control).map(|_| ());
    (result, db)
}

#[test]
fn the_long_steps_are_asked_inside_their_work() {
    let checks = checks_per_step();
    // One check enters the step and one precedes each of the six edition, ODD and CSS files; the
    // walk of each of the three editions asks too.
    assert_eq!(checks[&RebuildStep::LoadEditions], 1 + 6 + 3, "{checks:?}");
    for step in [
        RebuildStep::ComputeDerived,
        RebuildStep::BuildIndexes,
        RebuildStep::PrepareNavigation,
    ] {
        assert!(checks[&step] > 2, "{step}: {checks:?}");
    }
}

#[test]
fn a_rebuild_cancelled_inside_the_derived_state_rolls_back_steps_one_to_four() {
    let step = RebuildStep::ComputeDerived;
    for nth in [2, checks_per_step()[&step]] {
        let (result, db) = cancelled_inside(step, nth);
        assert!(
            matches!(result, Err(RebuildError::Cancelled { step: s }) if s == step),
            "{nth}: {result:?}"
        );
        assert_eq!(source_files(&db), 0, "{nth}: the steps' transaction is rolled back");
        assert_eq!(count(&db, "route_map"), 0, "{nth}");
    }
}

/// The search index's tables, each with its row count.
fn search_tables(db: &IrDb) -> Vec<(&'static str, i64)> {
    [
        "search_index_meta",
        "search_segments",
        "search_rows",
        "search_vocab",
        "search_norm_vocab",
        "search_fst",
    ]
    .into_iter()
    .map(|table| (table, count(db, table)))
    .collect()
}

#[test]
fn a_rebuild_cancelled_inside_the_search_index_after_its_files_rolls_their_rows_back() {
    let (files, doc) = fixture_with_navigation();
    let mut db = IrDb::open_in_memory().unwrap();
    let indexed_files = Cell::new(0);
    let cancelled = || indexed_files.get() > 0;
    let control = Control { cancelled: Some(&cancelled), ..Control::default() };
    let progress = |p| {
        if let RebuildProgress::Search(BuildProgress::FilesDone { done, .. }) = p {
            indexed_files.set(done);
        }
    };
    let result = rebuild_with(&mut db, &files, &doc, progress, &control).map(|_| ());
    assert!(
        matches!(result, Err(RebuildError::Cancelled { step: RebuildStep::BuildIndexes })),
        "{result:?}"
    );
    assert!(indexed_files.get() > 0, "cancelled at the first check after files were indexed");
    assert!(
        search_tables(&db).iter().all(|(_, rows)| *rows == 0),
        "{:?}",
        search_tables(&db)
    );
    assert!(source_files(&db) > 0, "steps one to four committed");

    let (files, doc) = fixture_with_navigation();
    let mut built = IrDb::open_in_memory().unwrap();
    rebuild_with(&mut built, &files, &doc, |_| {}, &Control::default()).expect("the fixture rebuilds");
    assert!(count(&built, "search_segments") > 0, "the files write rows");
}

#[test]
fn a_rebuild_cancelled_at_any_check_of_the_indexes_keeps_no_half_built_index() {
    let step = RebuildStep::BuildIndexes;
    for nth in 2..=checks_per_step()[&step] {
        let (result, db) = cancelled_inside(step, nth);
        assert!(
            matches!(result, Err(RebuildError::Cancelled { step: s }) if s == step),
            "{nth}: {result:?}"
        );
        let search = search_tables(&db);
        if count(&db, "search_index_meta") == 0 {
            assert!(search.iter().all(|(_, rows)| *rows == 0), "{nth}: {search:?}");
        }
        assert_eq!(count(&db, "field_meta"), 0, "{nth}");
        assert_eq!(count(&db, "field_values"), 0, "{nth}");
    }
}

#[test]
fn a_rebuild_cancelled_inside_the_fields_keeps_the_search_index_and_writes_no_fields() {
    let step = RebuildStep::BuildIndexes;
    // The step's last check is in the fields' last view.
    let (result, db) = cancelled_inside(step, checks_per_step()[&step]);
    assert!(
        matches!(result, Err(RebuildError::Cancelled { step: s }) if s == step),
        "{result:?}"
    );
    assert_eq!(count(&db, "search_index_meta"), 1);
    assert_eq!(count(&db, "field_meta"), 0);
    assert_eq!(count(&db, "field_values"), 0);
}

#[test]
fn a_rebuild_cancelled_inside_the_navigation_prepares_none() {
    let step = RebuildStep::PrepareNavigation;
    for nth in [2, checks_per_step()[&step]] {
        let (result, db) = cancelled_inside(step, nth);
        assert!(
            matches!(result, Err(RebuildError::Cancelled { step: s }) if s == step),
            "{nth}: {result:?}"
        );
        assert_eq!(count(&db, "nav_prepared_meta"), 0, "{nth}");
        assert_eq!(count(&db, "nav_prepared_tables"), 0, "{nth}");
    }
}

#[test]
fn a_rebuild_cancelled_before_it_starts_writes_nothing() {
    let (result, started, db) = cancelled_after(0);
    assert!(
        matches!(result, Err(RebuildError::Cancelled { step: RebuildStep::LoadEditions })),
        "{result:?}"
    );
    assert_eq!(started, [RebuildStep::LoadEditions]);
    assert_eq!(source_files(&db), 0);
}

#[test]
fn a_rebuild_cancelled_between_two_files_stops_within_the_step() {
    // The first check enters the step, the second precedes the first file and the third its walk,
    // the fourth precedes the second file.
    let (result, started, db) = cancelled_after(4);
    assert!(
        matches!(result, Err(RebuildError::Cancelled { step: RebuildStep::LoadEditions })),
        "{result:?}"
    );
    assert_eq!(started, [RebuildStep::LoadEditions]);
    assert_eq!(source_files(&db), 0, "the step's transaction is rolled back");
}

#[test]
fn a_rebuild_cancelled_inside_an_edition_is_cancelled_not_a_failed_edition() {
    // Asked once only: the third check of the step is the first edition's walk.
    let (result, db) = cancelled_inside(RebuildStep::LoadEditions, 3);
    assert!(
        matches!(result, Err(RebuildError::Cancelled { step: RebuildStep::LoadEditions })),
        "{result:?}"
    );
    assert_eq!(source_files(&db), 0, "the step's transaction is rolled back");
}

#[test]
fn every_step_is_asked_and_a_late_cancellation_stops_the_last() {
    let (files, doc) = fixture();
    let asked = Cell::new(0);
    let counting = || {
        asked.set(asked.get() + 1);
        false
    };
    let mut db = IrDb::open_in_memory().unwrap();
    let control = Control { cancelled: Some(&counting), ..Control::default() };
    rebuild_with(&mut db, &files, &doc, |_| {}, &control).expect("the fixture rebuilds");
    let checks = asked.get();
    assert!(checks > RebuildStep::ALL.len(), "the files are asked about too: {checks}");

    let (result, started, _) = cancelled_after(checks - 1);
    assert!(
        matches!(result, Err(RebuildError::Cancelled { step: RebuildStep::PrepareNavigation })),
        "{result:?}"
    );
    assert_eq!(started, RebuildStep::ALL);
}

#[test]
fn an_injected_write_failure_fails_its_step_with_the_databases_error() {
    for at in [RebuildStep::ApplyConfiguration, RebuildStep::BuildIndexes] {
        let (files, doc) = fixture();
        let mut db = IrDb::open_in_memory().unwrap();
        let control = Control { fail_writes_at: Some(at), ..Control::default() };
        let result = rebuild_with(&mut db, &files, &doc, |_| {}, &control);
        match result {
            Err(RebuildError::Step { step, cause }) => {
                assert_eq!(step, at);
                assert!(matches!(*cause, StepFailure::Ir(_)), "{cause:?}");
                assert!(cause.to_string().contains("readonly"), "{cause}");
            }
            other => panic!("{at}: {other:?}"),
        }
    }
}
