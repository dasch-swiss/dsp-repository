//! Element names are requested case-insensitively but matched on their
//! stored spelling.
//!
//! The IR preserves the source casing (`<persName>`, `<catRef>`) while
//! lowercase slugs taken from URLs may be passed, so a request
//! for `persname` has to find `persName` nodes. The spelling is
//! resolved first and each query compares with `=`, which is what lets
//! `idx_nodes_source_element_name` serve the lookup.
//!
//! These tests pin both halves: the case-insensitive answer, and the
//! query plan that makes it cheap.

use datei_store_build::ir::types::ViewId;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::NamedTempFile;

/// `persName` and `catRef` are stored mixed-case; `pb` lowercase.
const XML: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>T</title></titleStmt></fileDesc></teiHeader>
<text><body><p>
<persName ref="#A" role="author">A</persName>
<catRef scheme="#s" target="#t"/>
<pb n="1" xml:id="p1"/>
<lb n="2"/>
</p></body></text>
</TEI>"##;

fn seed() -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, XML, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    (tmp, db, view)
}

/// A lowercase slug must find the mixed-case nodes, and asking in the
/// stored casing must give the same answer.
#[test]
fn a_lowercase_request_finds_mixed_case_nodes() {
    let (_t, db, view) = seed();

    for (slug, stored) in [("persname", "persName"), ("catref", "catRef")] {
        let mut by_slug = db
            .list_attributes_for_element_in_view(view, slug)
            .expect("element attribute read must not error");
        let mut by_stored = db
            .list_attributes_for_element_in_view(view, stored)
            .expect("element attribute read must not error");
        by_slug.sort();
        by_stored.sort();

        assert!(!by_slug.is_empty(), "the lowercase slug {slug} must find the {stored} nodes");
        assert_eq!(
            by_slug, by_stored,
            "{slug} and {stored} name the same element, so they must agree"
        );
    }

    // An element absent from the corpus yields nothing rather than erroring.
    assert!(db
        .list_attributes_for_element_in_view(view, "nosuchelement")
        .expect("element attribute read must not error")
        .is_empty());
}

/// The milestone handling rows read through the same path, so its rows must also
/// survive the mixed-case spellings.
#[test]
fn milestone_rows_carry_observed_attrs_for_mixed_case_elements() {
    let (_t, db, view) = seed();
    let rows = db.milestone_tab_rows(view).unwrap();

    let catref = rows
        .iter()
        .find(|r| r.kind == "catref")
        .expect("catRef is a milestone element and must appear");
    assert_eq!(catref.element_name, "catRef", "the row must carry the stored spelling");
    assert!(
        catref.observed_attrs.iter().any(|a| a == "scheme"),
        "observed attrs must be found despite the mixed-case name; got {:?}",
        catref.observed_attrs
    );

    // `xml:id` is stored on `nodes.xml_id`, not in `attributes`, and is
    // surfaced by its own probe — which had the same `lower()` problem.
    let pb = rows.iter().find(|r| r.kind == "pb").expect("pb is a milestone element");
    assert!(
        pb.observed_attrs.iter().any(|a| a == "xml:id"),
        "the xml:id probe must still surface it; got {:?}",
        pb.observed_attrs
    );
}

/// No query on this path may wrap `element_name` in `lower()`.
///
/// A behavioural test cannot see this: the wrapped form returns the same
/// rows, just orders of magnitude slower. The source is the only place
/// the distinction is visible.
///
/// Case- and alias-insensitive, and it skips comments and the
/// `SELECT DISTINCT lower(...)` projections, where the call is on the
/// output rather than on a predicate. The sites listed in `ALLOWED` are
/// bounded by an explicit node id list or a `source_file_id` or
/// `doc_order` range, so the index the wrapping defeats is not the one
/// carrying the query.
#[test]
fn no_query_wraps_the_element_name_column() {
    /// Functions whose wrapped predicate is bounded by a node id list or
    /// a range, so the cost is bounded too.
    const ALLOWED: &[&str] = &[
        "list_highlight_matches",
        "highlight_matches_sql",
        "ELEMENT_CHUNKS_FROM",
        "list_descendant_milestones_for_chunk",
    ];

    for file in ["src/ir/query.rs", "src/viewer/slot_render.rs"] {
        assert_unwrapped(file, ALLOWED);
    }
}

/// Every non-comment line of `path` that wraps `element_name` in
/// `lower()`, excluding functions named in `allowed`.
fn assert_unwrapped(rel: &str, allowed: &[&str]) {
    let src = datei_core_testing::engine_source::read(rel);

    // Track the enclosing item so an allowed site can be attributed.
    let mut current = String::new();
    let mut offenders: Vec<(usize, String)> = Vec::new();
    for (i, line) in src.lines().enumerate() {
        let t = line.trim_start();
        if t.starts_with("pub fn ") || t.starts_with("fn ") || t.starts_with("const ") || t.starts_with("pub const ") {
            current = t.to_string();
        }
        if t.starts_with("//") {
            continue;
        }
        let lowered = line.to_ascii_lowercase();
        // `lower(` applied to the column, with or without a table alias.
        let wrapped =
            lowered.contains("lower(element_name)") || lowered.contains(".element_name)") && lowered.contains("lower(");
        if !wrapped {
            continue;
        }
        // A projection (`SELECT DISTINCT lower(...)`) is not a predicate.
        if lowered.contains("select distinct lower(") {
            continue;
        }
        if allowed.iter().any(|a| current.contains(a)) {
            continue;
        }
        offenders.push((i + 1, current.clone()));
    }

    assert!(
        offenders.is_empty(),
        "{rel} wraps the indexed `element_name` column in \
         `lower()` at {offenders:?}, which stops \
         `idx_nodes_source_element_name` serving the lookup. Resolve the \
         stored spelling with `element_name_spellings` and bind it as \
         `element_name IN (…)`, or add the site to ALLOWED with a comment \
         saying why its cost is bounded."
    );
}

/// The predicate must stay index-usable. `lower(n.element_name) = ?`
/// silently degrades these lookups by orders of magnitude, and nothing
/// else would catch it.
#[test]
fn the_element_name_lookup_is_index_usable() {
    let (tmp, db, _view) = seed();
    db.close().unwrap();
    let conn = Connection::open(tmp.path()).unwrap();

    let plan_of = |sql: &str| -> String {
        let mut stmt = conn.prepare(sql).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .join(" | ")
    };

    // The per-file shape `element_own_attrs` and the xml:id probe use.
    let plan = plan_of(
        "EXPLAIN QUERY PLAN \
         SELECT 1 FROM nodes n \
          WHERE n.kind = 'element' AND n.element_name = 'persName' \
            AND n.source_file_id = 1",
    );
    assert!(
        plan.contains("idx_nodes_source_element_name")
            || plan.contains("idx_nodes_source_element_doc_order")
            || plan.contains("idx_nodes_element_name"),
        "the element-name lookup must use an element-name index; plan was: {plan}"
    );
    assert!(
        !plan.contains("SCAN nodes"),
        "the element-name lookup must not scan nodes; plan was: {plan}"
    );
}
