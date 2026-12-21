//! Behavioural test: the four CSS layers (`default`, `dasch`, `extracted`, `merged`)
//! round-trip through `output_assets` and survive an IR DB close+reopen.
//! The `processed` row is the served CSS, keyed by slug
//! (`views/{slug}/css/processed`).
//!
//! The test covers:
//! - Upsert under `with_lifecycle_tx` (the path the pipeline takes at `process_unit` time).
//! - Reopen-and-read returns identical bytes (no in-process state).
//! - `etag` is populated and stable across reads (no recomputation on GET).
//! - `view_id` FK is set so a future view-delete cascades.

use datei_store_build::ir::output::{view_css_asset_name, OutputAsset};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, IrDb};
use tempfile::NamedTempFile;

/// Helper: upsert one layer; mimics the lifecycle hook's `with_lifecycle_tx`
/// closure body.
fn upsert_layer(db: &mut IrDb, view_rowid: i64, view_slug: &str, layer: &str, bytes: &[u8]) {
    use datei_store_build::ir::output::upsert_output_asset_in_conn;
    db.with_lifecycle_tx(|tx| {
        upsert_output_asset_in_conn(
            tx.conn(),
            &view_css_asset_name(view_slug, layer),
            Some(view_rowid),
            bytes,
            "text/css",
        )
    })
    .expect("upsert under lifecycle tx");
}

#[test]
fn css_round_trips_through_db_and_survives_restart() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let view_slug = "letters";

    // First lifecycle: create the view, load, regenerate CSS.
    {
        let mut db = IrDb::open(&path).unwrap();
        let view_rowid = db
            .with_lifecycle_tx(|tx| {
                let v = ir_db::ensure_view_in_conn(tx.conn(), view_slug)?;
                Ok(v.0)
            })
            .unwrap();
        upsert_layer(&mut db, view_rowid, view_slug, "default", b"tei-body { font: 1rem; }");
        upsert_layer(&mut db, view_rowid, view_slug, "dasch", b"tei-body { color: navy; }");
        upsert_layer(&mut db, view_rowid, view_slug, "extracted", b"tei-head { font-weight: bold; }");
        upsert_layer(
            &mut db,
            view_rowid,
            view_slug,
            "processed",
            b"tei-body { font: 1rem; color: navy; }\ntei-head { font-weight: bold; }",
        );
    }

    // Reopen — simulates a writable handle restarting.
    let db = IrDb::open(&path).unwrap();
    let processed: OutputAsset = db
        .read_output_asset(&view_css_asset_name(view_slug, "processed"))
        .unwrap()
        .expect("processed row exists after restart");
    assert_eq!(processed.content_type, "text/css");
    assert_eq!(
        processed.bytes,
        b"tei-body { font: 1rem; color: navy; }\ntei-head { font-weight: bold; }"
    );
    // etag is populated, 16 hex chars (sha256 prefix).
    assert_eq!(processed.etag.len(), 16);
    assert!(processed.etag.chars().all(|c| c.is_ascii_hexdigit()));

    // The view_id FK is wired so a view-delete cascades.
    assert!(processed.view_id.is_some());

    // The other three layers are also readable.
    for layer in ["default", "dasch", "extracted"] {
        let row = db.read_output_asset(&view_css_asset_name(view_slug, layer)).unwrap();
        assert!(row.is_some(), "{layer} layer missing");
    }
}

#[test]
fn read_returns_none_for_unknown_asset() {
    let tmp = NamedTempFile::new().unwrap();
    let db = IrDb::open(tmp.path()).unwrap();
    let asset = db.read_output_asset("views/no-such-view/css/processed").unwrap();
    assert!(asset.is_none());
}

#[test]
fn upsert_is_idempotent_and_updates_bytes() {
    let tmp = NamedTempFile::new().unwrap();
    let view_slug = "v1";
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view_rowid = db
        .with_lifecycle_tx(|tx| {
            let v = ir_db::ensure_view_in_conn(tx.conn(), view_slug)?;
            Ok(v.0)
        })
        .unwrap();

    upsert_layer(&mut db, view_rowid, view_slug, "processed", b"v1-bytes");
    let first = db
        .read_output_asset(&view_css_asset_name(view_slug, "processed"))
        .unwrap()
        .unwrap();
    assert_eq!(first.bytes, b"v1-bytes");
    let first_etag = first.etag.clone();

    // Re-upsert with the same bytes — etag must be stable.
    upsert_layer(&mut db, view_rowid, view_slug, "processed", b"v1-bytes");
    let same = db
        .read_output_asset(&view_css_asset_name(view_slug, "processed"))
        .unwrap()
        .unwrap();
    assert_eq!(same.etag, first_etag, "etag stable across identical re-upsert");

    // Re-upsert with different bytes — etag must change.
    upsert_layer(&mut db, view_rowid, view_slug, "processed", b"v2-bytes");
    let updated = db
        .read_output_asset(&view_css_asset_name(view_slug, "processed"))
        .unwrap()
        .unwrap();
    assert_eq!(updated.bytes, b"v2-bytes");
    assert_ne!(updated.etag, first_etag, "etag changes on different bytes");
}
