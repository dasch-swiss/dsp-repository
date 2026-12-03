//! REQ-2.x IR round-trip: `project_meta` key/value table.
//!
//! Exercises the public surface that reads and writes the
//! `project_meta` rows owned by `IrDb`:
//!
//! - `IrDb::set_pointer_config` / `IrDb::get_pointer_config` — full round trip across every
//!   `PointerConfig` variant (`None`, `PositiveList { attributes, elements }`, `All`).
//! - Upsert semantics: re-`set_pointer_config` replaces the previously persisted value (the `ON
//!   CONFLICT(key) DO UPDATE` clause).
//! - The `created_at` seed row written by schema bootstrap exists and is non-empty.
//!
//! Why this lives next to the IR-DB tests instead of the
//! pointer-config-driven load tests (`tests/ir_scope_pointer_config.rs`):
//! that file checks the *effect* of a config change on the resolve
//! pipeline. This file checks the *storage* round trip — config in,
//! config out, bit-identical — which is the REQ-7.2 invariant the
//! phase-9 acceptance gate calls out for `project_meta`.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig};
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn fresh_db() -> (IrDb, NamedTempFile) {
    let tmp = NamedTempFile::new().expect("tempfile");
    let db = IrDb::open(tmp.path()).expect("open IR DB");
    (db, tmp)
}

// ----------------------------------------------------------------
// Default state
// ----------------------------------------------------------------

#[test]
fn fresh_db_default_pointer_config_is_positive_list_of_pointer_attrs() {
    // Schema bootstrap (v18) seeds `project_meta.pointer_config_json`
    // with a positive list over the four TEI pointer attributes that
    // the page-setup slot model's `filter_refs_*` flags rely on
    // (`target`, `ref`, `from`, `to`). Read-without-prior-write must
    // therefore succeed and return that PositiveList variant.
    let (db, _tmp) = fresh_db();
    let cfg = db.get_pointer_config().expect("read default pointer config");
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

// ----------------------------------------------------------------
// Round trip per variant
// ----------------------------------------------------------------

#[test]
fn round_trip_pointer_config_none() {
    let (mut db, _tmp) = fresh_db();
    let cfg = PointerConfig::None;
    db.set_pointer_config(&cfg).expect("write");
    let read = db.get_pointer_config().expect("read");
    assert_eq!(read, cfg);
}

#[test]
fn round_trip_pointer_config_all() {
    let (mut db, _tmp) = fresh_db();
    let cfg = PointerConfig::All;
    db.set_pointer_config(&cfg).expect("write");
    let read = db.get_pointer_config().expect("read");
    assert_eq!(read, cfg);
}

#[test]
fn round_trip_pointer_config_positive_list_attributes_only() {
    // Elements filter omitted → captures the listed attributes on
    // *every* element. The `None` here is significant: the
    // serializer must `skip_serializing_if = "Option::is_none"` so
    // the JSON wire form is `{"mode":"positive_list","attributes":[…]}`
    // with no `"elements"` key; the deserializer must read it back as
    // `elements: None`.
    let (mut db, _tmp) = fresh_db();
    let cfg = PointerConfig::PositiveList {
        attributes: vec!["target".to_string(), "corresp".to_string()],
        elements: None,
    };
    db.set_pointer_config(&cfg).expect("write");
    let read = db.get_pointer_config().expect("read");
    assert_eq!(read, cfg);
}

#[test]
fn round_trip_pointer_config_positive_list_with_elements_filter() {
    let (mut db, _tmp) = fresh_db();
    let cfg = PointerConfig::PositiveList {
        attributes: vec!["target".to_string()],
        elements: Some(vec!["ref".to_string(), "ptr".to_string()]),
    };
    db.set_pointer_config(&cfg).expect("write");
    let read = db.get_pointer_config().expect("read");
    assert_eq!(read, cfg);
}

#[test]
fn round_trip_pointer_config_positive_list_empty_attributes() {
    // Edge case: empty attribute list is a valid (degenerate)
    // PositiveList. The persisted JSON must accept it and the read
    // path must reconstruct the same empty Vec.
    let (mut db, _tmp) = fresh_db();
    let cfg = PointerConfig::PositiveList { attributes: vec![], elements: None };
    db.set_pointer_config(&cfg).expect("write");
    let read = db.get_pointer_config().expect("read");
    assert_eq!(read, cfg);
}

// ----------------------------------------------------------------
// Upsert semantics
// ----------------------------------------------------------------

#[test]
fn set_pointer_config_replaces_previous_value() {
    // Two writes against the same `project_meta.key='pointer_config_json'`
    // row must leave only the *second* value visible — the ON CONFLICT
    // DO UPDATE clause. If the row were duplicated the read path would
    // either error (UNIQUE PRIMARY KEY) or return a stale value.
    let (mut db, _tmp) = fresh_db();

    db.set_pointer_config(&PointerConfig::All).expect("first write");
    let after_first = db.get_pointer_config().expect("read 1");
    assert_eq!(after_first, PointerConfig::All);

    let second = PointerConfig::PositiveList { attributes: vec!["hand".to_string()], elements: None };
    db.set_pointer_config(&second).expect("second write");
    let after_second = db.get_pointer_config().expect("read 2");
    assert_eq!(after_second, second);
}

#[test]
fn pointer_config_row_remains_unique_after_repeated_writes() {
    // Each write of `project_meta.pointer_config_json` is upsert,
    // never insert-duplicate. Inspect the raw row count to confirm
    // the ON CONFLICT clause holds across many writes.
    let (mut db, tmp) = fresh_db();
    for i in 0..5 {
        let cfg = PointerConfig::PositiveList { attributes: vec![format!("attr{i}")], elements: None };
        db.set_pointer_config(&cfg).expect("write");
    }
    // Close so we can peek through a raw connection.
    db.close().expect("close");

    let conn = Connection::open(tmp.path()).expect("raw inspect");
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM project_meta WHERE key='pointer_config_json'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(n, 1, "upsert must keep pointer_config_json row unique");
}

// ----------------------------------------------------------------
// Bootstrap seed
// ----------------------------------------------------------------

#[test]
fn created_at_seed_is_non_empty_string() {
    // `created_at` is seeded by the schema bootstrap and never
    // updated. There is no typed accessor by design (it's only used
    // for forensics), so we peek through a raw connection — same
    // pattern as `tests/ir_db_open.rs`.
    let (db, tmp) = fresh_db();
    db.close().expect("close");
    let conn = Connection::open(tmp.path()).expect("raw inspect");
    let created_at: String = conn
        .query_row("SELECT value FROM project_meta WHERE key='created_at'", [], |r| r.get(0))
        .expect("created_at row exists");
    assert!(!created_at.is_empty(), "created_at seed must be non-empty");
}

// ----------------------------------------------------------------
// Persistence across close/reopen
// ----------------------------------------------------------------

#[test]
fn pointer_config_survives_close_and_reopen() {
    // The whole point of writing to `project_meta` is that the value
    // outlives the live IrDb handle. Round-trip across an explicit
    // close/reopen confirms the JSON blob is durable.
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    let cfg = PointerConfig::PositiveList {
        attributes: vec!["ref".to_string()],
        elements: Some(vec!["seg".to_string()]),
    };

    {
        let mut db = IrDb::open(&path).expect("open 1");
        db.set_pointer_config(&cfg).expect("write");
        db.close().expect("close 1");
    }

    let db = IrDb::open(&path).expect("reopen");
    let read = db.get_pointer_config().expect("read after reopen");
    assert_eq!(read, cfg);
    db.close().expect("close 2");
}

// ----------------------------------------------------------------
// Publisher heading-levels flag
// ----------------------------------------------------------------

#[test]
fn publisher_levels_default_to_enabled_when_row_absent() {
    // No migration: a DB that predates the flag has no
    // `publisher_levels_enabled` row and must keep the prior
    // behaviour (levels on).
    let (db, _tmp) = fresh_db();
    assert!(
        db.get_publisher_levels_enabled().expect("read default"),
        "absent flag must default to enabled"
    );
}

#[test]
fn publisher_levels_flag_round_trips_both_ways() {
    let (mut db, _tmp) = fresh_db();

    db.set_publisher_levels_enabled(false).expect("disable");
    assert!(!db.get_publisher_levels_enabled().expect("read false"));

    // Idempotent upsert: flipping back to enabled overwrites the row.
    db.set_publisher_levels_enabled(true).expect("re-enable");
    assert!(db.get_publisher_levels_enabled().expect("read true"));
}

#[test]
fn publisher_levels_flag_survives_close_and_reopen() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    {
        let mut db = IrDb::open(&path).expect("open 1");
        db.set_publisher_levels_enabled(false).expect("write");
        db.close().expect("close 1");
    }

    let db = IrDb::open(&path).expect("reopen");
    assert!(
        !db.get_publisher_levels_enabled().expect("read after reopen"),
        "disabled flag must be durable across close/reopen"
    );
    db.close().expect("close 2");
}
