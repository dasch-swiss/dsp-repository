//! The Rebuild's `Control`: a cancellation asked before each step and before each file a step
//! reads, and the test seam that fails a step's writes.

use std::cell::Cell;

use datei_store_build::ir::IrDb;
use datei_store_build::rebuild::{rebuild_with, Control, RebuildError, RebuildProgress, RebuildStep, StepFailure};
use datei_store_build_testing::fixture;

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
    db.conn()
        .query_row("SELECT COUNT(*) FROM source_files", [], |r| r.get(0))
        .unwrap()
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
    // The first check enters the step, the next two precede the first two files.
    let (result, started, db) = cancelled_after(3);
    assert!(
        matches!(result, Err(RebuildError::Cancelled { step: RebuildStep::LoadEditions })),
        "{result:?}"
    );
    assert_eq!(started, [RebuildStep::LoadEditions]);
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
