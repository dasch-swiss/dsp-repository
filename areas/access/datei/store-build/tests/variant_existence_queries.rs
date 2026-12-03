//! The two existence sets the seed-time variant filter is built on.
//!
//! Both are `route_map`-scoped: a view with TEI bound in `view_files` but no
//! route map built must read as empty, because that is what the render path
//! sees. The filter deletes rows on a negative answer, so these queries
//! erring toward "present" is the safe direction and erring toward "absent"
//! destroys configuration.

use datei_store_build::ir::query::{occurring_attr_triples, occurring_element_names};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, ViewId};
use tempfile::NamedTempFile;

/// `persName` appears in BOTH sections; `hi/@rend` carries values that
/// deliberately exclude one a style might target (`bold`), and `sameAs` is
/// camelCase so the lowercasing is exercised.
const DOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>T</title>
<author><persName ref="#META">Header Person</persName></author>
</titleStmt></fileDesc>
<profileDesc><textClass><catRef scheme="#c" target="#x"/></textClass></profileDesc>
</teiHeader>
<text><body>
<p><persName ref="#KELLER.G">Gottfried</persName> and
<hi rend="antiqua">antiqua</hi> and <hi rend="underline">under</hi></p>
<p><ref sameAs="#Q">linked</ref></p>
</body></text>
</TEI>"##;

fn seed(build_route_map: bool) -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, DOC, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    if build_route_map {
        db.rebuild_route_map(view).unwrap();
    }
    (tmp, db, view)
}

#[test]
fn element_names_are_lowercased_and_span_both_sections() {
    let (_t, mut db, view) = seed(true);
    let names = db.with_lifecycle_tx(|tx| occurring_element_names(tx.conn(), view)).unwrap();

    // Lowercased, whatever the authored casing.
    assert!(names.contains("persname"), "got: {names:?}");
    assert!(!names.contains("persName"), "must be lowercased");

    // Both sections: `persName` is in the header AND the text; `titlestmt`
    // is header-only and must still be present — the filter does not scope
    // by section, unlike #253's jump count.
    assert!(names.contains("titlestmt"), "header-only element: {names:?}");
    assert!(names.contains("p"), "text-only element: {names:?}");

    // An element the document does not contain.
    assert!(!names.contains("castlist"));
}

#[test]
fn attr_triples_lowercase_the_name_but_not_the_value() {
    let (_t, mut db, view) = seed(true);
    let triples = db.with_lifecycle_tx(|tx| occurring_attr_triples(tx.conn(), view)).unwrap();

    assert!(triples.contains(&("hi".into(), "rend".into(), "antiqua".into())));
    assert!(triples.contains(&("hi".into(), "rend".into(), "underline".into())));

    // The motivating case: a value a style may target that does not occur.
    assert!(
        !triples.contains(&("hi".into(), "rend".into(), "bold".into())),
        "`rend=bold` must be absent — this is what makes the filter useful"
    );

    // camelCase attribute: stored as authored, matched in lower case. The ODD
    // path emits `data-sameAs`, so the lookup only meets it lowercased.
    assert!(
        triples.contains(&("ref".into(), "sameas".into(), "#Q".into())),
        "attribute NAME must be lowercased: {triples:?}"
    );

    // Values are data — case preserved.
    assert!(
        triples.iter().any(|(_, _, v)| v == "#KELLER.G"),
        "value casing must survive: {triples:?}"
    );
}

/// The scoping decision, as a test. A view with TEI bound but no route map
/// built must read as EMPTY — `recompose_is_asset_free.rs` was in exactly this
/// state, and scoping on `view_files` instead would have hidden it.
#[test]
fn a_view_without_a_route_map_reads_as_empty() {
    let (_t, mut db, view) = seed(false);
    let names = db.with_lifecycle_tx(|tx| occurring_element_names(tx.conn(), view)).unwrap();
    let triples = db.with_lifecycle_tx(|tx| occurring_attr_triples(tx.conn(), view)).unwrap();
    assert!(
        names.is_empty() && triples.is_empty(),
        "route_map-scoped, so no map means no occurrences; got {} names, {} triples",
        names.len(),
        triples.len()
    );
}
