//! `prefixDef` expansion.
//!
//! The resolver expands `ident:rest` tokens via
//! `prefix_defs(source_file_id, ident, match_pattern, replacement_pattern)`.
//! Failure modes:
//!
//! - `unknown_prefix`     — no `prefix_defs` row for (file, ident)
//! - `prefix_no_match`    — row exists but `rest` does not match `match_pattern`
//! - `deregistered`       — prefix expands to a path whose source_file is no longer registered
//! - `unregistered_path`  — prefix expands to a path that was never registered
//!
//! URL vs prefix ordering: a genuine external URL (`http(s)://`,
//! `mailto:`, `ftp://`) is classified as an external link *before* prefix
//! expansion (see `resolve.rs` step 0), so `https://…` is not misread as a
//! `prefix:rest` token. A bare `foo:bar` (no `//`) is not URL-shaped, so it
//! still goes through prefix logic and — with no `foo` prefix — becomes
//! `unknown_prefix`.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`.

use std::path::PathBuf;

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig};
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

#[test]
fn unknown_prefix_records_unknown_prefix_reason() {
    // No prefixDef for `xyz` — token classifies as unknown_prefix.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><seg target="xyz:foo"/></body></text></TEI>"##;
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("u.xml").unwrap(),
            "u.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.resolved, 0);
    assert_eq!(stats.unresolved, 1);
    assert_eq!(stats.unresolved_unknown_prefix, 1);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let (reason, ext): (Option<String>, Option<String>) = conn
        .query_row("SELECT unresolved_reason, target_external_path FROM ref_edges", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(reason.as_deref(), Some("unknown_prefix"));
    assert_eq!(ext.as_deref(), Some("xyz:foo"));
}

#[test]
fn prefix_match_pattern_mismatch_records_prefix_no_match() {
    // prefixDef matchPattern requires digits-only, but the token has
    // letters → prefix_no_match.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><encodingDesc><listPrefixDef>
<prefixDef ident="num" matchPattern="([0-9]+)" replacementPattern="n.xml#$1"/>
</listPrefixDef></encodingDesc></teiHeader>
<text><body><seg target="num:abc"/></body></text></TEI>"##;
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("p.xml").unwrap(),
            "p.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.resolved, 0);
    assert_eq!(stats.unresolved, 1);
    assert_eq!(stats.unresolved_prefix_no_match, 1);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let (reason, ext): (Option<String>, Option<String>) = conn
        .query_row("SELECT unresolved_reason, target_external_path FROM ref_edges", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(reason.as_deref(), Some("prefix_no_match"));
    assert_eq!(ext.as_deref(), Some("num:abc"));
}

#[test]
fn prefix_target_file_not_registered_records_unregistered_path() {
    // prefix expands to namen.xml#p0331 but namen.xml was never
    // registered → unregistered_path on the expanded path.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><encodingDesc><listPrefixDef>
<prefixDef ident="regp" matchPattern="([a-z0-9]+)" replacementPattern="namen.xml#$1"/>
</listPrefixDef></encodingDesc></teiHeader>
<text><body><seg target="regp:p0331"/></body></text></TEI>"##;
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("r.xml").unwrap(),
            "r.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.resolved, 0);
    assert_eq!(stats.unresolved, 1);
    assert_eq!(stats.unresolved_unregistered_path, 1);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let (reason, ext): (Option<String>, Option<String>) = conn
        .query_row("SELECT unresolved_reason, target_external_path FROM ref_edges", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(reason.as_deref(), Some("unregistered_path"));
    // Plan §5: target_external_path stores the original token, not the
    // post-expansion form.
    assert_eq!(ext.as_deref(), Some("regp:p0331"));
}

#[test]
fn colon_token_without_slashes_is_unknown_prefix_url_is_external() {
    // A genuine URL (`scheme://…`, `mailto:`) is classified as an external
    // link BEFORE prefix expansion — we have no authority over external
    // targets, so it is recorded with target_unresolved = 0 and never
    // listed as unresolved. A bare `ident:rest` token (no `//`) is still a
    // prefix candidate first: with no prefix_defs row it stays
    // `unknown_prefix`. So the two tokens below diverge — the URL is
    // external, `weird:thing` is unresolved.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><seg target="http://example.com/file"/><seg target="weird:thing"/></body></text></TEI>"##;
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("c.xml").unwrap(),
            "c.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.resolved, 0);
    assert_eq!(stats.external, 1, "the http:// URL is an external link");
    assert_eq!(stats.unresolved, 1, "only weird:thing is unresolved");
    assert_eq!(stats.unresolved_unknown_prefix, 1);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // The URL edge: target_unresolved = 0, reason NULL, URL preserved.
    let (url_unresolved, url_reason): (i64, Option<String>) = conn
        .query_row(
            "SELECT target_unresolved, unresolved_reason FROM ref_edges \
             WHERE target_external_path = 'http://example.com/file'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(url_unresolved, 0, "URL edge is not unresolved");
    assert!(url_reason.is_none(), "URL edge has no unresolved reason");

    // The bare colon token stays unknown_prefix + unresolved.
    let (wt_unresolved, wt_reason): (i64, Option<String>) = conn
        .query_row(
            "SELECT target_unresolved, unresolved_reason FROM ref_edges \
             WHERE target_external_path = 'weird:thing'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(wt_unresolved, 1);
    assert_eq!(wt_reason.as_deref(), Some("unknown_prefix"));
}
