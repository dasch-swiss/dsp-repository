//! `list_element_chunks` — the backend for the Elements tab's
//! "jump to chunk" control.
//!
//! The cases that matter are the ones where a naive count would lie:
//! an attribute predicate whose value does not occur, and occurrences
//! that live in `<teiHeader>` rather than `<text>`.

use datei_store_build::ir::query::{list_element_chunks, SectionFilter};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, ViewId};
use tempfile::NamedTempFile;

/// Two files → two chunks (default per-file granularity). Each carries
/// `persName` in BOTH the header and the text, plus `hi/@rend` values
/// that deliberately do not include every value a style might target.
const DOC_A: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>A</title>
<author><persName ref="#META">Header Person</persName></author>
</titleStmt></fileDesc></teiHeader>
<text><body>
<p>one <persName ref="#KELLER.G">Gottfried</persName> and
<persName ref="#KELLER.E">Emilie</persName></p>
<p><hi rend="antiqua">antiqua text</hi></p>
</body></text>
</TEI>"##;

const DOC_B: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>B</title>
<author><persName ref="#META">Header Person</persName></author>
</titleStmt></fileDesc></teiHeader>
<text><body>
<p>only one <persName ref="#KELLER.G">Gottfried</persName></p>
<p><hi rend="underline">underlined</hi></p>
</body></text>
</TEI>"##;

fn seed() -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();
    for (i, (name, body)) in [("a.xml", DOC_A), ("b.xml", DOC_B)].iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(name).unwrap(),
                name,
                datei_store_build::ir::view_files::ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, body, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
        db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, i as i32)
            .unwrap();
    }
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    db.with_lifecycle_tx(|tx| page_setup::seed_default(tx.conn(), view)).unwrap();
    (tmp, db, view)
}

fn chunks(
    db: &mut IrDb,
    view: ViewId,
    element: &str,
    attr: Option<&str>,
    value: Option<&str>,
    section: SectionFilter,
) -> (Vec<(usize, usize)>, usize) {
    let (hits, total) = db
        .with_lifecycle_tx(|tx| list_element_chunks(tx.conn(), view, element, attr, value, section, 10))
        .expect("query");
    (hits.iter().map(|h| (h.chunk, h.hits)).collect(), total)
}

/// D5: the default is `<text>` only, so the header `persName` in each
/// file must NOT be counted. Chunk 0 has two, chunk 1 has one.
#[test]
fn the_default_section_filter_excludes_header_occurrences() {
    let (_t, mut db, view) = seed();
    let (hits, total) = chunks(&mut db, view, "persName", None, None, SectionFilter::default());
    assert_eq!(hits, vec![(0, 2), (1, 1)], "text-only counts, busiest first");
    assert_eq!(total, 2);
}

/// Including the header adds the metadata occurrence in each file — the
/// exact inflation the PRD saw (7 per chunk) before D5.
#[test]
fn including_the_header_adds_the_metadata_occurrences() {
    let (_t, mut db, view) = seed();
    let (hits, _) = chunks(
        &mut db,
        view,
        "persName",
        None,
        None,
        SectionFilter { text: true, header: true },
    );
    assert_eq!(hits, vec![(0, 3), (1, 2)], "one header hit per file added");
}

/// Header-only is a legitimate scope of its own.
#[test]
fn header_only_finds_just_the_metadata() {
    let (_t, mut db, view) = seed();
    let (hits, _) = chunks(
        &mut db,
        view,
        "persName",
        None,
        None,
        SectionFilter { text: false, header: true },
    );
    assert_eq!(hits, vec![(0, 1), (1, 1)]);
}

/// Neither section selected cannot match anything; it must not fall
/// through to "no filter".
#[test]
fn no_section_selected_matches_nothing() {
    let (_t, mut db, view) = seed();
    let (hits, total) = chunks(
        &mut db,
        view,
        "persName",
        None,
        None,
        SectionFilter { text: false, header: false },
    );
    assert!(hits.is_empty());
    assert_eq!(total, 0);
}

/// §6.2, the finding that forced per-value counting: a variant styling a
/// value the corpus does not contain must report 0, not the element total.
#[test]
fn an_attribute_value_that_does_not_occur_reports_zero() {
    let (_t, mut db, view) = seed();
    let s = SectionFilter::default();

    let (antiqua, _) = chunks(&mut db, view, "hi", Some("rend"), Some("antiqua"), s);
    assert_eq!(antiqua, vec![(0, 1)], "antiqua occurs once, in chunk 0");

    let (underline, _) = chunks(&mut db, view, "hi", Some("rend"), Some("underline"), s);
    assert_eq!(underline, vec![(1, 1)], "underline occurs once, in chunk 1");

    let (bold, total) = chunks(&mut db, view, "hi", Some("rend"), Some("bold"), s);
    assert!(
        bold.is_empty(),
        "`rend=bold` is styled but never occurs — an element-level count \
         would wrongly report every `hi`: {bold:?}"
    );
    assert_eq!(total, 0);

    // Guard that the element itself DOES occur, so the zero above is
    // about the value and not a broken fixture.
    let (any_hi, _) = chunks(&mut db, view, "hi", None, None, s);
    assert_eq!(any_hi.len(), 2, "both chunks contain some `hi`");
}

/// `attr` alone is a presence test.
#[test]
fn attribute_presence_without_a_value_matches_any_value() {
    let (_t, mut db, view) = seed();
    let (hits, _) = chunks(&mut db, view, "hi", Some("rend"), None, SectionFilter::default());
    assert_eq!(hits, vec![(0, 1), (1, 1)], "both rend values match");
}

/// Element matching is case-insensitive, as the URL vocabulary is.
#[test]
fn element_matching_is_case_insensitive() {
    let (_t, mut db, view) = seed();
    let s = SectionFilter::default();
    let a = chunks(&mut db, view, "persName", None, None, s);
    let b = chunks(&mut db, view, "persname", None, None, s);
    let c = chunks(&mut db, view, "PERSNAME", None, None, s);
    assert_eq!(a, b);
    assert_eq!(b, c);
}

/// An element with no occurrences yields nothing — the jump popover
/// then shows "No occurrences" at click time.
#[test]
fn an_element_that_never_occurs_yields_nothing() {
    let (_t, mut db, view) = seed();
    let (hits, total) = chunks(&mut db, view, "castList", None, None, SectionFilter::default());
    assert!(hits.is_empty());
    assert_eq!(total, 0);
}

/// Labels fall back to a 1-based position when none is persisted, so a
/// popover row is never blank.
#[test]
fn labels_fall_back_to_a_one_based_position() {
    let (_t, mut db, view) = seed();
    let (hits, _) = db
        .with_lifecycle_tx(|tx| {
            list_element_chunks(tx.conn(), view, "persName", None, None, SectionFilter::default(), 10)
        })
        .unwrap();
    for h in &hits {
        assert!(!h.label.is_empty(), "every row needs a label: {h:?}");
    }
    assert!(
        hits.iter().any(|h| h.label == format!("Chunk {}", h.chunk + 1)),
        "unlabelled chunks use the 1-based fallback: {hits:?}"
    );
}

/// The cap bounds the rows but not the reported total.
#[test]
fn the_total_is_not_bounded_by_the_limit() {
    let (_t, mut db, view) = seed();
    let (hits, total) = db
        .with_lifecycle_tx(|tx| {
            list_element_chunks(tx.conn(), view, "persName", None, None, SectionFilter::default(), 1)
        })
        .unwrap();
    assert_eq!(hits.len(), 1, "capped to one row");
    assert_eq!(total, 2, "but both matching chunks are reported");
}

/// `list_element_chunks` may be called more than once on one
/// connection, so the `section_roots` TEMP table it depends on must
/// survive across calls rather than being rebuilt each time — building
/// it scans `nodes` for every section root in the database.
#[test]
fn repeated_calls_reuse_the_section_roots_table() {
    let (_t, mut db, view) = seed();
    let s = SectionFilter::default();

    db.with_lifecycle_tx(|tx| {
        let (_, first) = list_element_chunks(tx.conn(), view, "persName", None, None, s, 10)?;

        let built_once: i64 = tx.conn().query_row(
            "SELECT COUNT(*) FROM temp.sqlite_master \
              WHERE type = 'table' AND name = 'section_roots'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(built_once, 1, "the first call must build section_roots");

        // Same connection, three more calls: the answer must not change
        // and the table must still be there for them to probe.
        for _ in 0..3 {
            let (_, again) = list_element_chunks(tx.conn(), view, "persName", None, None, s, 10)?;
            assert_eq!(again, first, "repeated totals must agree");
        }
        let still_one: i64 = tx.conn().query_row(
            "SELECT COUNT(*) FROM temp.sqlite_master \
              WHERE type = 'table' AND name = 'section_roots'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(still_one, 1, "section_roots must persist for reuse");
        Ok(())
    })
    .unwrap();
}
