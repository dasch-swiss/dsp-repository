//! `element_section_membership_for_view` — classify each element name
//! by whether it occurs under `<text>` and/or `<teiHeader>`.
//!
//! Drives the query end-to-end against a real loaded fixture so the
//! interval-containment SQL, the route_map scoping, and the
//! aggregate-OR over section roots are all exercised on a live IR DB.

use datei_store_build::ir::query::SectionMembership;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::NamedTempFile;

// `respStmt` occurs only in the header; `hi` only in the text body;
// `note` in BOTH; `TEI` wraps both roots (under neither).
const XML: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><respStmt><name>Ed</name></respStmt></titleStmt>
<sourceDesc><note>header note</note></sourceDesc></fileDesc></teiHeader>
<text><body><p><hi>x</hi> <note>body note</note></p></body></text>
</TEI>"#;

fn seed(path: &std::path::Path) -> datei_store_build::ir::types::ViewId {
    let mut db = IrDb::open(path).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, XML, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.rebuild_route_map(view).unwrap();
    db.with_lifecycle_tx(|tx| {
        datei_store_build::ir::query::rebuild_element_section_membership_in_conn(tx.conn(), view)
    })
    .unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    db.close().unwrap();
    view
}

#[test]
fn classifies_elements_by_section() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let view = seed(&path);
    let db = IrDb::open(&path).unwrap();
    let m = db.element_section_membership_for_view(view).unwrap();

    let get = |name: &str| m.get(name).copied().unwrap_or_default();

    // header-only element.
    assert_eq!(
        get("respstmt"),
        SectionMembership { in_text: false, in_header: true },
        "respStmt is header-only"
    );
    // text-only element.
    assert_eq!(
        get("hi"),
        SectionMembership { in_text: true, in_header: false },
        "hi is text-only"
    );
    // element occurring in BOTH sections.
    assert_eq!(
        get("note"),
        SectionMembership { in_text: true, in_header: true },
        "note occurs in both header and text"
    );
    // section roots are self-members (inclusive BETWEEN).
    assert!(get("text").in_text, "text root is in_text");
    assert!(get("teiheader").in_header, "teiHeader root is in_header");
    // the TEI wrapper is under neither section root.
    assert_eq!(
        get("tei"),
        SectionMembership { in_text: false, in_header: false },
        "TEI wraps both roots, so it is under neither"
    );

    // Every key present is a lowercase name that also appears in the
    // route_map-scoped element list (membership set ⊆ displayed list).
    let listed: std::collections::HashSet<String> = db
        .list_element_names_for_view(view)
        .unwrap()
        .into_iter()
        .map(|(n, _)| n.to_lowercase())
        .collect();
    for key in m.keys() {
        assert!(
            listed.contains(key),
            "membership key {key:?} must be in the displayed element list"
        );
    }
}

// `teiCorpus` with TWO `<TEI>` children, so the file carries two
// `<text>` roots AND two `<teiHeader>` roots. Membership is "under ANY
// such root", so an element in the SECOND text must still be in_text —
// this is what the interval-list scan (not a single-root lookup) buys.
// `<seg>` sits only in the second text; `<idno>` only in the second
// header; `<lb>` in the first text.
const CORPUS_XML: &str = r#"<teiCorpus xmlns="http://www.tei-c.org/ns/1.0">
<TEI><teiHeader><fileDesc><titleStmt><title>A</title></titleStmt></fileDesc></teiHeader>
<text><body><p><lb/>first</p></body></text></TEI>
<TEI><teiHeader><fileDesc><publicationStmt><idno>X-1</idno></publicationStmt></fileDesc></teiHeader>
<text><body><p><seg>second</seg></p></body></text></TEI>
</teiCorpus>"#;

fn seed_with(xml: &str, path: &std::path::Path) -> datei_store_build::ir::types::ViewId {
    let mut db = IrDb::open(path).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("corpus.xml").unwrap(),
            "corpus.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.rebuild_route_map(view).unwrap();
    db.with_lifecycle_tx(|tx| {
        datei_store_build::ir::query::rebuild_element_section_membership_in_conn(tx.conn(), view)
    })
    .unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    db.close().unwrap();
    view
}

#[test]
fn membership_spans_multiple_section_roots_in_one_file() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let view = seed_with(CORPUS_XML, &path);
    let db = IrDb::open(&path).unwrap();
    let m = db.element_section_membership_for_view(view).unwrap();
    let get = |name: &str| m.get(name).copied().unwrap_or_default();

    // First-text and second-text elements must BOTH classify as in_text.
    assert_eq!(
        get("lb"),
        SectionMembership { in_text: true, in_header: false },
        "lb is in the FIRST <text> root"
    );
    assert_eq!(
        get("seg"),
        SectionMembership { in_text: true, in_header: false },
        "seg is in the SECOND <text> root — membership is under ANY root"
    );
    // Same for the second header.
    assert_eq!(
        get("idno"),
        SectionMembership { in_text: false, in_header: true },
        "idno is in the SECOND <teiHeader> root"
    );
    assert_eq!(
        get("title"),
        SectionMembership { in_text: false, in_header: true },
        "title is in the FIRST <teiHeader> root"
    );
    // Deeply nested elements sit inside several enclosing intervals;
    // the scan must still find the section root.
    assert!(get("p").in_text, "p nests under body under text");
    assert_eq!(
        get("no-such-element"),
        SectionMembership::default(),
        "sanity: a name absent from the corpus defaults to both-false"
    );
    // The corpus wrapper encloses every section root, so it is under
    // none of them itself.
    assert_eq!(
        get("teicorpus"),
        SectionMembership { in_text: false, in_header: false },
        "teiCorpus wraps all roots, so it is under neither"
    );
    // Each <TEI> likewise wraps a header+text pair.
    assert_eq!(
        get("tei"),
        SectionMembership { in_text: false, in_header: false },
        "each TEI wraps its own header and text"
    );
}

#[test]
fn empty_view_yields_empty_membership() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
    let view = db.ensure_view("empty").unwrap();
    db.close().unwrap();
    let db = IrDb::open(&path).unwrap();
    let m = db.element_section_membership_for_view(view).unwrap();
    assert!(m.is_empty(), "a view with no bound files has no element names; got {m:?}");
}
