//! `output_assets` accessors.
//!
//! Generated CSS (and, in the future, other build-time output) lives
//! in the per-project IR DB, so it survives a restart and is scoped to
//! the project that owns it.
//!
//! The `name` convention is slash-delimited and content-typed:
//!
//! ```text
//! views/{view_slug}/css/{layer}   — layer ∈ {default, dasch, extracted, processed}
//! ```
//!
//! The "served" CSS — what a view's stylesheet route serves — is always the
//! `processed` layer. The other three are kept so the lifecycle hook can
//! recompose the processed layer cheaply when only one input changed.
//!
//! ## Why `_in_conn` variants
//!
//! CSS upserts run inside the existing `IrDb::with_lifecycle_tx`
//! transaction. Lifecycle hooks already hold a `&Connection` from
//! the open TX, so we expose `upsert_output_asset_in_conn(conn, …)`
//! for them and a `IrDb::read_output_asset(name)` convenience that
//! opens a short-lived implicit TX for HTTP GETs.
//!
//! ## ETag
//!
//! `etag` is a 16-hex-char prefix of `sha256(bytes)`. Strong, stable,
//! recomputed only on write. Readers cache against `etag`, not
//! `updated_at` (which changes on every upsert even when `bytes`
//! didn't).
//!
//! The etag is computed once at write time so GET handlers don't pay
//! the hash on every request. Cache validators (`If-None-Match`)
//! compare directly against the stored `etag`.

use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::error::IrError;

/// One row from `output_assets`. `view_id` is exposed for callers
/// that need to verify a view binding (none currently — admin
/// reads happen by `name`, but the field is here so `read_*`
/// closes the row shape).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputAsset {
    pub name: String,
    pub view_id: Option<i64>,
    pub bytes: Vec<u8>,
    pub content_type: String,
    pub etag: String,
    pub updated_at: String,
}

/// Compute the canonical strong-ETag for the asset's `bytes`.
///
/// 16 hex characters of `sha256(bytes)` — long enough to make a
/// collision astronomically unlikely for the universe of CSS blobs
/// in any single project, short enough to fit comfortably in the
/// HTTP `ETag` header.
pub fn compute_etag(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    // 8 bytes → 16 hex chars.
    hex_lower(&digest[..8])
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

/// Read an asset by `name`. Returns `Ok(None)` if the row doesn't
/// exist (the handler maps this to a 404 with body
/// `"asset not generated yet"`).
///
/// Materialises `bytes` into a `Vec<u8>` rather than streaming
/// (`rusqlite::blob::Blob`): CSS blobs are ≤ ~500 KB, streaming
/// requires a held statement + held tx + lifetime juggling at every
/// call site, and the observable benefit is zero at that size.
pub fn read_output_asset_in_conn(conn: &Connection, name: &str) -> Result<Option<OutputAsset>, IrError> {
    let row = conn
        .query_row(
            "SELECT name, view_id, bytes, content_type, etag, updated_at \
             FROM output_assets WHERE name = ?1",
            params![name],
            |r| {
                Ok(OutputAsset {
                    name: r.get(0)?,
                    view_id: r.get(1)?,
                    bytes: r.get(2)?,
                    content_type: r.get(3)?,
                    etag: r.get(4)?,
                    updated_at: r.get(5)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// Build the canonical asset name for a view's CSS layer.
///
/// Layer must be one of `default`, `dasch`, `extracted`, `processed`.
/// The `views/{slug}/...` prefix is reserved so future per-view
/// asset kinds (e.g. `views/{slug}/html`) compose without a schema
/// change.
pub fn view_css_asset_name(view_slug: &str, layer: &str) -> String {
    format!("views/{view_slug}/css/{layer}")
}
