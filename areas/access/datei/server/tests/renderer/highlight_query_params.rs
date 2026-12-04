//! Highlighting via query params, end to end through the render path.
//!
//! Covers the selection shapes, the three `hi` states, and — the one
//! that matters most — a node carrying **both** its `datei-slot-*` marker
//! and its highlight marker. The extra-marker map the emitter takes is a
//! single map that the slot-marker stamping has already filled for every
//! rendered element in the cell, so an insert-if-vacant merge would drop the
//! highlight marker on essentially every candidate node while every other
//! test in the suite kept passing.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use datei_web::viewer::{HighlightSpec, RequestParams, HIGHLIGHT_CLASS};
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<p xml:id="p1">letter to <persName ref="#KELLER.G">Gottfried</persName></p>
<p xml:id="p2">and to <persName ref="#KELLER.E">Emilie</persName></p>
<p xml:id="p3">plain paragraph</p>
</body>
</text>
</TEI>"##;

fn seed() -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();

    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        let item = page_setup::add_first_row(tx.conn(), view)?;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "body",
            datei_store_build::ir::SlotKind::Text,
            page_setup::SlotFlags::default(),
            "body",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    (tmp, db, view)
}

fn render(db: &IrDb, view: ViewId, spec: &HighlightSpec) -> String {
    db.render_html_for_chunk_with_variants(view, 0, &[], spec, &RequestParams::default())
        .expect("render chunk 0")
}

fn elem_spec(name: &str, highlight: bool) -> HighlightSpec {
    HighlightSpec {
        elem: Some(name.to_string()),
        highlight,
        ..HighlightSpec::default()
    }
}

/// The whole feature in one assertion: the marker class reaches the DOM.
#[test]
fn elem_selection_stamps_the_highlight_class() {
    let (_tmp, db, view) = seed();
    let html = render(&db, view, &elem_spec("persname", true));
    assert_eq!(
        html.matches(HIGHLIGHT_CLASS).count(),
        2,
        "both <persName> elements must carry the highlight marker: {html}"
    );
}

/// `element_name` preserves the authored casing and the emitter
/// lowercases irreversibly, so the TEI name is what a URL carries —
/// in whatever case the operator happened to type.
#[test]
fn elem_selection_is_case_insensitive() {
    let (_tmp, db, view) = seed();
    for spelling in ["persName", "persname", "PERSNAME", "PersName"] {
        let html = render(&db, view, &elem_spec(spelling, true));
        assert_eq!(
            html.matches(HIGHLIGHT_CLASS).count(),
            2,
            "`elem={spelling}` must match `<persName>`: {html}"
        );
    }
}

/// An `attr` + `attr-value` pair selects one of the two names.
#[test]
fn attr_pair_selection_stamps_only_the_matching_node() {
    let (_tmp, db, view) = seed();
    let html = render(
        &db,
        view,
        &HighlightSpec {
            attr: Some("ref".to_string()),
            attr_value: Some("#KELLER.G".to_string()),
            highlight: true,
            ..HighlightSpec::default()
        },
    );
    assert_eq!(
        html.matches(HIGHLIGHT_CLASS).count(),
        1,
        "exactly the `#KELLER.G` name is highlighted: {html}"
    );
    // The class lands on the element carrying that attribute, not a sibling.
    let hi_at = html.find(HIGHLIGHT_CLASS).expect("class present");
    let gottfried_at = html.find("Gottfried").expect("text present");
    let emilie_at = html.find("Emilie").expect("text present");
    assert!(
        hi_at < gottfried_at && hi_at < emilie_at,
        "the class must be on the element opening before its own text: {html}"
    );
}

/// Attribute names are matched case-insensitively (as the picker filters
/// do); values are data and are matched exactly.
#[test]
fn attr_name_is_case_insensitive_but_value_is_not() {
    let (_tmp, db, view) = seed();
    let matching = HighlightSpec {
        attr: Some("REF".to_string()),
        attr_value: Some("#KELLER.G".to_string()),
        highlight: true,
        ..HighlightSpec::default()
    };
    assert_eq!(
        render(&db, view, &matching).matches(HIGHLIGHT_CLASS).count(),
        1,
        "attribute NAME case must not matter"
    );

    let wrong_case_value = HighlightSpec {
        attr: Some("ref".to_string()),
        attr_value: Some("#keller.g".to_string()),
        highlight: true,
        ..HighlightSpec::default()
    };
    assert_eq!(
        render(&db, view, &wrong_case_value).matches(HIGHLIGHT_CLASS).count(),
        0,
        "attribute VALUE case must matter — values are data"
    );
}

/// D3: `attr` and `attr-value` are a selection only as a pair.
#[test]
fn a_lone_attr_or_lone_value_is_not_a_selection() {
    let (_tmp, db, view) = seed();
    let lone_attr = HighlightSpec {
        attr: Some("ref".to_string()),
        highlight: true,
        ..HighlightSpec::default()
    };
    let lone_value = HighlightSpec {
        attr_value: Some("#KELLER.G".to_string()),
        highlight: true,
        ..HighlightSpec::default()
    };
    for spec in [&lone_attr, &lone_value] {
        assert!(!spec.has_criterion(), "half a pair is no criterion");
        assert_eq!(
            render(&db, view, spec).matches(HIGHLIGHT_CLASS).count(),
            0,
            "a lone attr/value must highlight nothing"
        );
    }
}

/// A selection matching nothing renders silently — no marker, no error,
/// and the chunk still renders.
#[test]
fn a_selection_matching_nothing_is_silent() {
    let (_tmp, db, view) = seed();
    let html = render(&db, view, &elem_spec("placename", true));
    assert!(
        !html.contains(HIGHLIGHT_CLASS),
        "no marker for a selection that matches nothing: {html}"
    );
    assert!(html.contains("Gottfried"), "the chunk still renders: {html}");
}

/// The three `hi` states collapse to two behaviours: absent and
/// `hi=false` must be byte-identical, or the distinction is untestable.
#[test]
fn absent_and_explicit_false_render_identically() {
    let (_tmp, db, view) = seed();
    let baseline = render(&db, view, &HighlightSpec::default());
    let selection_but_off = render(&db, view, &elem_spec("persname", false));
    assert_eq!(
        baseline, selection_but_off,
        "`hi=false` with a selection must render exactly as no params at all"
    );
    assert!(!baseline.contains(HIGHLIGHT_CLASS));
}

/// The inert-when-absent guarantee, against the no-params entry point
/// the equivalence and determinism tests use.
#[test]
fn a_default_spec_is_byte_identical_to_the_no_params_entry_point() {
    let (_tmp, db, view) = seed();
    let via_plain = db.render_html_for_chunk(view, 0).expect("render");
    let via_default_spec = render(&db, view, &HighlightSpec::default());
    assert_eq!(
        via_plain, via_default_spec,
        "an absent selection must not perturb the output by one byte"
    );
}

/// ⚠️ The merge trap. The slot-marker stamping fills the extra-marker map
/// for every rendered element in the cell, so a highlighted node's entry is
/// ALREADY occupied. An insert-if-vacant merge silently drops one of the
/// two classes; both must survive on the same element.
#[test]
fn a_highlighted_node_keeps_its_slot_marker_too() {
    let (_tmp, db, view) = seed();
    let html = render(&db, view, &elem_spec("persname", true));

    // Both classes must appear inside ONE class attribute, on the same
    // element — not merely both somewhere in the document.
    let both_together = html
        .split("class=\"")
        .skip(1)
        .filter(|attr| {
            let value = attr.split('"').next().unwrap_or("");
            value.contains(HIGHLIGHT_CLASS) && value.contains("datei-slot-body")
        })
        .count();
    assert_eq!(
        both_together, 2,
        "each highlighted <persName> must carry BOTH `datei-slot-body` and \
         `{HIGHLIGHT_CLASS}` in the same class attribute — a single-map merge \
         that inserts-if-vacant drops one of them: {html}"
    );

    // And the slot markers on the rest of the cell are untouched.
    assert!(
        html.matches("datei-slot-body").count() > 2,
        "non-highlighted elements keep their slot marker: {html}"
    );
}

/// Marker classes are emitted alphabetically sorted, so the merge order
/// cannot leak into the output.
#[test]
fn marker_classes_stay_deterministic() {
    let (_tmp, db, view) = seed();
    let first = render(&db, view, &elem_spec("persname", true));
    let second = render(&db, view, &elem_spec("persname", true));
    assert_eq!(first, second, "repeated renders must agree byte for byte");
    assert!(
        first.contains(&format!("{} datei-slot-body", HIGHLIGHT_CLASS)),
        "classes are emitted alphabetically sorted, so the order the two \
         marker sources happened to write in cannot reach the output: {first}"
    );
}

/// A node that heads more than one `Open`, or that is both in the picker
/// subtree and in the reopened chain, must still get its slot marker once:
/// the append-only merge would otherwise emit the class twice.
#[test]
fn no_marker_class_is_emitted_twice_on_one_element() {
    let (_tmp, db, view) = seed();
    for spec in [&HighlightSpec::default(), &elem_spec("persname", true)] {
        let html = render(&db, view, spec);
        for attr in html.split("class=\"").skip(1) {
            let value = attr.split('"').next().unwrap_or("");
            let mut seen: Vec<&str> = value.split_whitespace().collect();
            let before = seen.len();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(
                seen.len(),
                before,
                "duplicate class token in `{value}` — the two slot-marker \
                 writers overlap, so the append-only merge double-stamps"
            );
        }
    }
}
