//! Phase C §5.1 — Two-stage cross-file pointer resolution.
//!
//! Every cross-file pointer (`path[#frag]`) is matched against BOTH
//! `compute_relative_to_source` (parent dir of source + target,
//! `.`/`..` collapsed, root-escape rejected) and
//! `normalize_root_relative` (target normalised against upload root,
//! `..` rejected). The merger rules are:
//!
//! - Both match SAME `source_files.id` → `resolved_by="rel"`, no alternate.
//! - Both match DIFFERENT files → prefer rel, store root's element- root `node_id` in
//!   `alternate_target_node_id`.
//! - Only one matches → use it (`resolved_by="rel"` or `"root"`).
//! - Neither matches → unresolved (`unresolved_reason="unregistered_path"`).
//!
//! The three new `ref_edges` columns (`resolved_by`,
//! `alternate_target_node_id`, `raw_target`) are exercised on every
//! row.
//!
//! Tests use lightweight in-memory TEI fixtures so each scenario
//! stays self-contained. Source-file `original_path` strings are
//! chosen to reflect realistic directory-upload layouts.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state
//! independently of `IrDb`; lint disabled file-wide.

use std::path::PathBuf;

use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig, SourceFileId};
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

/// Register a TEI source file at the given `original_path` and load
/// `xml`. Returns the new `SourceFileId`. Storage-path is set to the
/// same string as `original_path` because the storage layer is not
/// exercised by these tests.
fn load(db: &mut IrDb, original_path: &str, xml: &str) -> SourceFileId {
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(original_path).unwrap(),
            original_path,
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    sf
}

/// Configure pointer capture for the `target` attribute only so the
/// asserted ref_edges row count is deterministic.
fn capture_target_only(db: &mut IrDb) {
    db.set_pointer_config(&PointerConfig::PositiveList { attributes: vec!["target".to_string()], elements: None })
        .unwrap();
}

/// Helper: fetch every `ref_edges` row originating in `sf_ref`,
/// joined with the new §5.1 columns.
struct EdgeRow {
    target_node_id: Option<i64>,
    target_unresolved: i64,
    unresolved_reason: Option<String>,
    resolved_by: Option<String>,
    alternate_target_node_id: Option<i64>,
    raw_target: Option<String>,
}

fn edge_rows(conn: &Connection, sf_ref: i64) -> Vec<EdgeRow> {
    let mut stmt = conn
        .prepare(
            "SELECT target_node_id, target_unresolved, unresolved_reason, \
             resolved_by, alternate_target_node_id, raw_target \
             FROM ref_edges \
             WHERE source_node_id IN (SELECT id FROM nodes WHERE source_file_id = ?1) \
             ORDER BY position",
        )
        .unwrap();
    let rows = stmt
        .query_map([sf_ref], |r| {
            Ok(EdgeRow {
                target_node_id: r.get(0)?,
                target_unresolved: r.get(1)?,
                unresolved_reason: r.get(2)?,
                resolved_by: r.get(3)?,
                alternate_target_node_id: r.get(4)?,
                raw_target: r.get(5)?,
            })
        })
        .unwrap();
    rows.collect::<Result<Vec<_>, _>>().unwrap()
}

/// Return the `source_file_id` of the node that owns `node_id`.
fn source_file_id_of(conn: &Connection, node_id: i64) -> i64 {
    conn.query_row("SELECT source_file_id FROM nodes WHERE id = ?1", [node_id], |r| r.get(0))
        .unwrap()
}

/// Look up element root (`parent_id IS NULL` element) for a source file.
fn root_node_id(conn: &Connection, sf_id: i64) -> i64 {
    conn.query_row(
        "SELECT id FROM nodes WHERE source_file_id = ?1 AND parent_id IS NULL AND kind = 'element'",
        [sf_id],
        |r| r.get(0),
    )
    .unwrap()
}

/// Minimal TEI body containing a single `<seg target="...">` pointer.
fn referrer(target: &str) -> String {
    format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><seg target="{target}">ptr</seg></body></text></TEI>"##
    )
}

/// Minimal TEI body declaring `xml:id="term1"` so cross-file
/// fragments have something to land on.
const GLOSSARY_XML: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><div xml:id="term1">glossary term</div></body></text></TEI>"##;

// ---------------------------------------------------------------------------
// REQ-3.1 — Both candidates exist: relative wins, alternate=root.
// ---------------------------------------------------------------------------

#[test]
fn both_strategies_match_different_files_prefer_relative() {
    // intro.xml at "chapters/intro.xml" → its parent dir is "chapters/".
    // Pointer target "glossary.xml" matches:
    //   rel  → "chapters/glossary.xml"
    //   root → "glossary.xml"
    // Both registered as separate files. Result: chosen=rel,
    // alternate_target_node_id=root.element_root.
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf_rel = load(&mut db, "chapters/glossary.xml", GLOSSARY_XML);
    let sf_root = load(&mut db, "glossary.xml", GLOSSARY_XML);
    let sf_ref = load(&mut db, "chapters/intro.xml", &referrer("glossary.xml#term1"));

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    let target = row.target_node_id.expect("resolved → target_node_id set");
    assert_eq!(
        source_file_id_of(&conn, target),
        sf_rel.0,
        "chosen target lives in the relative-to-source candidate"
    );
    assert_eq!(row.resolved_by.as_deref(), Some("rel"));
    let alt = row.alternate_target_node_id.expect("alternate set when both candidates differ");
    assert_eq!(
        source_file_id_of(&conn, alt),
        sf_root.0,
        "alternate carries the root-relative candidate's element root"
    );
    assert_eq!(alt, root_node_id(&conn, sf_root.0));
    assert_eq!(row.raw_target.as_deref(), Some("glossary.xml"));
}

// ---------------------------------------------------------------------------
// REQ-3.2 — Only root-relative candidate exists: resolved_by="root",
//            alternate=None.
// ---------------------------------------------------------------------------

#[test]
fn only_root_candidate_exists_resolves_via_root() {
    // intro.xml at "chapters/intro.xml". Target "shared/glossary.xml":
    //   rel  → "chapters/shared/glossary.xml"  (not registered)
    //   root → "shared/glossary.xml"           (registered)
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf_root = load(&mut db, "shared/glossary.xml", GLOSSARY_XML);
    let sf_ref = load(&mut db, "chapters/intro.xml", &referrer("shared/glossary.xml#term1"));

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    let target = row.target_node_id.unwrap();
    assert_eq!(source_file_id_of(&conn, target), sf_root.0);
    assert_eq!(row.resolved_by.as_deref(), Some("root"));
    assert!(
        row.alternate_target_node_id.is_none(),
        "no alternate when only one strategy matched"
    );
    assert_eq!(row.raw_target.as_deref(), Some("shared/glossary.xml"));
}

// ---------------------------------------------------------------------------
// REQ-3.2b — Only relative candidate exists: resolved_by="rel",
//             alternate=None.
// ---------------------------------------------------------------------------

#[test]
fn only_relative_candidate_exists_resolves_via_relative() {
    // intro.xml at "chapters/intro.xml". Target "refs/people.xml":
    //   rel  → "chapters/refs/people.xml"  (registered)
    //   root → "refs/people.xml"            (NOT registered)
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf_rel = load(&mut db, "chapters/refs/people.xml", GLOSSARY_XML);
    let sf_ref = load(&mut db, "chapters/intro.xml", &referrer("refs/people.xml#term1"));

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    let target = row.target_node_id.unwrap();
    assert_eq!(source_file_id_of(&conn, target), sf_rel.0);
    assert_eq!(row.resolved_by.as_deref(), Some("rel"));
    assert!(row.alternate_target_node_id.is_none());
    assert_eq!(row.raw_target.as_deref(), Some("refs/people.xml"));
}

// ---------------------------------------------------------------------------
// REQ-3.3 — Both strategies match the SAME file: no alternate.
// ---------------------------------------------------------------------------

#[test]
fn both_strategies_match_same_file_no_alternate() {
    // Source at root (intro.xml, no parent dir segments). Target
    // "glossary.xml":
    //   rel  → "glossary.xml"   (registered as the only candidate)
    //   root → "glossary.xml"   (same)
    // Both strategies land on the same source_files row → resolved_by
    // is "rel" (relative still wins ties), alternate stays None.
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf_target = load(&mut db, "glossary.xml", GLOSSARY_XML);
    let sf_ref = load(&mut db, "intro.xml", &referrer("glossary.xml#term1"));

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    let target = row.target_node_id.unwrap();
    assert_eq!(source_file_id_of(&conn, target), sf_target.0);
    assert_eq!(row.resolved_by.as_deref(), Some("rel"));
    assert!(
        row.alternate_target_node_id.is_none(),
        "no alternate when both strategies pick the same file"
    );
}

// ---------------------------------------------------------------------------
// REQ-3.4 — Neither candidate exists → unresolved with reason
//             `unregistered_path` (raw_target still recorded).
// ---------------------------------------------------------------------------

#[test]
fn neither_strategy_matches_unresolved_with_raw_target() {
    // intro.xml at root. Target "missing.xml":
    //   rel  → "missing.xml"   (NOT registered)
    //   root → "missing.xml"   (NOT registered)
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf_ref = load(&mut db, "intro.xml", &referrer("missing.xml#term1"));

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 1);
    assert_eq!(row.target_node_id, None);
    assert_eq!(row.unresolved_reason.as_deref(), Some("unregistered_path"));
    assert!(row.resolved_by.is_none());
    assert!(row.alternate_target_node_id.is_none());
    assert_eq!(row.raw_target.as_deref(), Some("missing.xml"));
}

// ---------------------------------------------------------------------------
// REQ-3.5a — `../escape.xml` from root-level source: rel rejects (would
//             escape root) and root rejects (`..` is never permitted) →
//             unresolved.
// ---------------------------------------------------------------------------

#[test]
fn dot_dot_escape_from_root_level_is_unresolved() {
    // intro.xml at the upload root → parent dir is "". Target
    // "../escape.xml":
    //   rel  → fails (cannot pop past root)
    //   root → fails (".." rejected)
    // Even with "escape.xml" registered, the pointer must NOT match.
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let _sf_escape = load(&mut db, "escape.xml", GLOSSARY_XML);
    let sf_ref = load(&mut db, "intro.xml", &referrer("../escape.xml#term1"));

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 1);
    assert_eq!(row.unresolved_reason.as_deref(), Some("unregistered_path"));
    assert_eq!(row.raw_target.as_deref(), Some("../escape.xml"));
}

// ---------------------------------------------------------------------------
// REQ-3.5b — Backslashes in pointer normalised to forward slashes.
// ---------------------------------------------------------------------------

#[test]
fn backslash_separator_normalised_to_forward_slash() {
    // Target "refs\\people.xml" must normalise to "refs/people.xml"
    // in both rel and root strategies and resolve.
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf_target = load(&mut db, "chapters/refs/people.xml", GLOSSARY_XML);
    // Use Rust escape so the on-the-wire attribute really is a single
    // backslash.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><seg target="refs\people.xml#term1">ptr</seg></body></text></TEI>"##;
    let sf_ref = load(&mut db, "chapters/intro.xml", xml);

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    assert_eq!(source_file_id_of(&conn, row.target_node_id.unwrap()), sf_target.0);
    assert_eq!(row.resolved_by.as_deref(), Some("rel"));
    // raw_target carries the pre-normalisation string.
    assert_eq!(row.raw_target.as_deref(), Some("refs\\people.xml"));
}

// ---------------------------------------------------------------------------
// REQ-3.5c — `.` segments collapsed.
// ---------------------------------------------------------------------------

#[test]
fn dot_segments_collapsed_in_both_strategies() {
    // Target "./refs/./people.xml" should normalise to "refs/people.xml"
    // for both rel-to-source (joined with "chapters/") and root-relative.
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf_target = load(&mut db, "chapters/refs/people.xml", GLOSSARY_XML);
    let sf_ref = load(&mut db, "chapters/intro.xml", &referrer("./refs/./people.xml#term1"));

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    assert_eq!(source_file_id_of(&conn, row.target_node_id.unwrap()), sf_target.0);
    assert_eq!(row.resolved_by.as_deref(), Some("rel"));
}

// ---------------------------------------------------------------------------
// REQ-3.6 — ref_edges row stores resolved_by, raw_target, and (when
//             applicable) alternate_target_node_id.
//
// Already exercised in `both_strategies_match_different_files_prefer_relative`,
// but kept as a focused regression in case future refactors collapse
// classification branches.
// ---------------------------------------------------------------------------

#[test]
fn ref_edges_persists_all_three_phase_c_columns() {
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let _sf_rel = load(&mut db, "chapters/glossary.xml", GLOSSARY_XML);
    let sf_root = load(&mut db, "glossary.xml", GLOSSARY_XML);
    let sf_ref = load(&mut db, "chapters/intro.xml", &referrer("glossary.xml#term1"));

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // SELECT the three new columns explicitly to assert they exist on
    // the row (not just on the schema).
    let (resolved_by, alt, raw_target): (Option<String>, Option<i64>, Option<String>) = conn
        .query_row(
            "SELECT resolved_by, alternate_target_node_id, raw_target FROM ref_edges \
             WHERE source_node_id IN (SELECT id FROM nodes WHERE source_file_id = ?1)",
            [sf_ref.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();

    assert_eq!(resolved_by.as_deref(), Some("rel"));
    assert_eq!(
        alt,
        Some(root_node_id(&conn, sf_root.0)),
        "alternate carries the runner-up root id"
    );
    assert_eq!(raw_target.as_deref(), Some("glossary.xml"));
}

// ---------------------------------------------------------------------------
// Fragment-only — `#term1` inside a file resolves to that file's
//                   xml:id (no cross-file path attempted, no §5.1
//                   columns set).
// ---------------------------------------------------------------------------

#[test]
fn fragment_only_pointer_resolves_within_same_file_no_phase_c_columns() {
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
  <div xml:id="term1">target</div>
  <seg target="#term1">ptr</seg>
</body></text></TEI>"##;

    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf = load(&mut db, "intro.xml", xml);

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // Filter to the seg's edge (the div has no `target` attr).
    let rows = edge_rows(&conn, sf.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    let target = row.target_node_id.unwrap();
    assert_eq!(source_file_id_of(&conn, target), sf.0);
    // Same-file fragments must NOT set the §5.1 diagnostic columns.
    assert!(row.resolved_by.is_none(), "resolved_by must be NULL for same-file fragments");
    assert!(row.alternate_target_node_id.is_none());
    assert!(
        row.raw_target.is_none(),
        "raw_target must be NULL for same-file fragments (no path part)"
    );
}

// ---------------------------------------------------------------------------
// Pointer to self — `intro.xml#term1` from `intro.xml`: cross-file
//                     branch runs, finds the file via either strategy,
//                     and resolves to the local xml:id.
// ---------------------------------------------------------------------------

#[test]
fn pointer_to_self_resolves_through_cross_file_branch() {
    // intro.xml is registered at the upload root; the pointer names
    // its own filename. Both rel and root strategies normalise to
    // "intro.xml" → match the same source_files.id → resolved_by=rel,
    // no alternate. Target node is the local `term1`.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
  <div xml:id="term1">target</div>
  <seg target="intro.xml#term1">ptr</seg>
</body></text></TEI>"##;

    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf = load(&mut db, "intro.xml", xml);

    db.resolve_references().unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let rows = edge_rows(&conn, sf.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    assert_eq!(source_file_id_of(&conn, row.target_node_id.unwrap()), sf.0);
    assert_eq!(row.resolved_by.as_deref(), Some("rel"));
    assert!(row.alternate_target_node_id.is_none());
    assert_eq!(row.raw_target.as_deref(), Some("intro.xml"));
}

// ---------------------------------------------------------------------------
// External URL targets — `http(s)://`, `mailto:`, `ftp://`. We have no
// authority over these, so they are recorded with target_unresolved = 0
// (kept out of the unresolved-refs diagnostics) and never resolved.
// Regression: a bare `https://…` used to be mislabelled `unknown_prefix`
// (the prefix regex matched `https` as a scheme ident).
// ---------------------------------------------------------------------------

#[test]
fn bare_https_target_is_external_not_unresolved() {
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let url = "https://creativecommons.org/licenses/by-nc-sa/4.0/deed.de";
    let sf_ref = load(&mut db, "intro.xml", &referrer(url));

    let stats = db.resolve_references().unwrap();
    // Counted as external, not resolved and not unresolved.
    assert_eq!(stats.external, 1);
    assert_eq!(stats.unresolved, 0);
    assert_eq!(stats.resolved, 0);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0, "external URL is not unresolved");
    assert_eq!(row.target_node_id, None, "no target node for an external URL");
    assert!(row.unresolved_reason.is_none(), "external URL has no unresolved reason");
}

#[test]
fn http_mailto_ftp_targets_are_all_external() {
    for url in [
        "http://example.org/page",
        "mailto:editor@example.org",
        "ftp://ftp.example.org/file.xml",
    ] {
        let (_tmp, path, mut db) = fresh_db();
        capture_target_only(&mut db);
        let sf_ref = load(&mut db, "intro.xml", &referrer(url));

        let stats = db.resolve_references().unwrap();
        assert_eq!(stats.external, 1, "{url} should classify as external");
        assert_eq!(stats.unresolved, 0, "{url} must not be unresolved");

        db.close().unwrap();
        let conn = Connection::open(&path).unwrap();
        let rows = edge_rows(&conn, sf_ref.0);
        assert_eq!(rows[0].target_unresolved, 0, "{url} target_unresolved");
    }
}

// ---------------------------------------------------------------------------
// Bare-token `xml:id` fallback (step 5). Some TEI exports write a bare
// generated id in `@target` where the spec wants `#id`. After BOTH path
// strategies fail, the token is looked up as an `xml:id` in the same
// file, recording `resolved_by = "xml_id"`.
// ---------------------------------------------------------------------------

#[test]
fn bare_token_matching_same_file_xml_id_resolves_via_xml_id() {
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    // The real-world shape: `<ptr target="comment.doku…"/>` earlier in the
    // file, `<note xml:id="comment.doku…">` further down.
    let id = "comment.doku.35.902.011.01.NR0004";
    let xml = format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<seg target="{id}">ptr</seg>
<note xml:id="{id}">Papierverlust durch Aufreissen des Siegels.</note>
</body></text></TEI>"##
    );
    let sf = load(&mut db, "letters/BNR0011.xml", &xml);

    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.resolved, 1);
    assert_eq!(stats.unresolved, 0);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows = edge_rows(&conn, sf.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_unresolved, 0);
    assert_eq!(row.resolved_by.as_deref(), Some("xml_id"));
    assert!(row.unresolved_reason.is_none());
    assert_eq!(row.raw_target.as_deref(), Some(id));
    // Landed on the note in the same file, not the element root.
    let tgt = row.target_node_id.unwrap();
    assert_eq!(source_file_id_of(&conn, tgt), sf.0);
    assert_ne!(tgt, root_node_id(&conn, sf.0), "resolved to the note node");
}

#[test]
fn real_path_wins_over_colliding_same_file_xml_id() {
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    // A registered file named `intro.xml` AND a same-file `xml:id="intro.xml"`.
    // Path resolution must win — the fallback only runs after paths fail.
    let referrer_xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<seg target="intro.xml">ptr</seg>
<note xml:id="intro.xml">decoy</note>
</body></text></TEI>"##;
    let sf_intro = load(
        &mut db,
        "intro.xml",
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>target file</p></body></text></TEI>"##,
    );
    let sf_ref = load(&mut db, "ref.xml", referrer_xml);

    db.resolve_references().unwrap();

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_ne!(
        row.resolved_by.as_deref(),
        Some("xml_id"),
        "a real path must win over the id fallback"
    );
    assert_eq!(
        source_file_id_of(&conn, row.target_node_id.unwrap()),
        sf_intro.0,
        "resolved to the intro.xml FILE, not the same-file decoy id"
    );
}

#[test]
fn bare_token_matching_no_path_and_no_xml_id_stays_unresolved() {
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    let sf = load(&mut db, "a.xml", &referrer("nothing.matches.this"));

    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.unresolved, 1);
    assert_eq!(stats.resolved, 0);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows = edge_rows(&conn, sf.0);
    assert_eq!(
        rows[0].unresolved_reason.as_deref(),
        Some("unregistered_path"),
        "fallback must not mask a genuinely broken pointer"
    );
}

#[test]
fn xml_id_in_another_file_does_not_satisfy_the_bare_token_fallback() {
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    // The id exists, but in a DIFFERENT file. A bare token carries no
    // file component, so the fallback is same-file only.
    load(
        &mut db,
        "other.xml",
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><note xml:id="elsewhere.id">in another file</note></body></text></TEI>"##,
    );
    let sf_ref = load(&mut db, "a.xml", &referrer("elsewhere.id"));

    db.resolve_references().unwrap();

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows = edge_rows(&conn, sf_ref.0);
    assert_eq!(rows[0].target_unresolved, 1, "cross-file id must NOT match");
    assert_eq!(rows[0].unresolved_reason.as_deref(), Some("unregistered_path"));
}

#[test]
fn token_with_fragment_does_not_use_the_xml_id_fallback() {
    let (_tmp, path, mut db) = fresh_db();
    capture_target_only(&mut db);

    // `missing.xml#frag` names a file explicitly. Even though an
    // `xml:id="missing.xml"` exists in the same file, a fragment-bearing
    // token must stay a cross-file pointer.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<seg target="missing.xml#frag">ptr</seg>
<note xml:id="missing.xml">decoy</note>
</body></text></TEI>"##;
    let sf = load(&mut db, "a.xml", xml);

    db.resolve_references().unwrap();

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows = edge_rows(&conn, sf.0);
    assert_eq!(rows[0].target_unresolved, 1);
    assert_eq!(rows[0].unresolved_reason.as_deref(), Some("unregistered_path"));
}
