//! Label Generator plan §5.5 — Value-variant rendering.
//!
//! Two integration tests:
//!
//! 1. **`pb_with_n_gets_injected_child`** — the PRD F8 canonical example. A `<pb n="042"/>` with a
//!    matching value-variant (`selector = tei-pb[data-n]`, label = `{@n}`) renders a `<datei-label
//!    class="datei-label">042</datei-label>` as the FIRST child of the `tei-pb` element. REQ-3.6
//!    wire shape.
//! 2. **`no_value_variants_no_injection`** — control test: without any `kind='value'` rows in
//!    `view_edited_styles`, `render_html_for_chunk` MUST produce byte-identical output to the
//!    pre-§5.5 render path (short-circuit optimisation).
//!
//! Rationale: this test exercises the full stack (load →
//! materialize → render), so any of the four §5.5 wiring points
//! going wrong shows up here:
//!
//! - [`RenderEvent::LabelInsert`] variant emitted by the range renderer.
//! - [`ValueVariant`] entries harvested from `view_edited_styles` by `materialize_value_variants`.
//! - `render_unit_range` matching per-node facts against the value-variant selectors and
//!   interleaving `LabelInsert` events.
//! - `render_events_to_html` wrapping `LabelInsert` text in the `<datei-label
//!   class="datei-label">…</datei-label>` shape.

#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;

use datei_store_build::config::{AttrMode, InjectAt, LabelGenerator, LabelPart, Target};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::view_spec::ValueVariant;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_edited_styles, IrDb};
use datei_store_build::processing::selector_match::parse as parse_selector;
use datei_web::viewer::{HighlightSpec, RequestParams};
use rusqlite::Connection;
use tempfile::NamedTempFile;

use crate::support;
use crate::support::render::RenderExt;

const XML: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p><pb n="042"/>hello</p>
<p><pb/>tail</p>
</body></text></TEI>"#;

fn seed() -> (NamedTempFile, PathBuf, datei_store_build::ir::types::ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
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
    db.materialise_layer_b_identity(view).unwrap();
    // Every view carries a page setup; the render path requires it.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();
    db.close().unwrap();
    (tmp, path, view)
}

fn n_label_generator() -> LabelGenerator {
    LabelGenerator {
        parts: vec![LabelPart::AttributeRef {
            target: Target::InScope,
            attribute: "n".to_string(),
            mode: AttrMode::Value,
            regex: None,
        }],
        ..Default::default()
    }
}

/// PRD F8 example: `<pb n="042"/>` renders a `<datei-label …>042</…>`
/// as the immediate first child of `<tei-pb>` when a value-variant
/// with selector `tei-pb[data-n]` and label `{@n}` is configured.
#[test]
fn pb_with_n_gets_injected_child() {
    let (_tmp, path, view) = seed();

    // Simulate what the §5.6 UI will do: insert a kind='value' row
    // targeting `tei-pb[data-n]` with label `{@n}`. Uses a raw
    // connection (same pattern as `tests/render_emits_marker_classes.rs`)
    // to poke at storage without touching the `IrDb` API surface.
    let lg = n_label_generator();
    {
        let conn = Connection::open(&path).unwrap();
        view_edited_styles::insert(&conn, view, "pb", "tei-pb[data-n]", 0, "", Some(&lg)).unwrap();
    }

    // Reopen the IrDb (drops the raw connection) and render.
    let db = IrDb::open(&path).unwrap();

    let value_variants = vec![ValueVariant {
        selector: parse_selector("tei-pb[data-n]").unwrap(),
        label_generator: lg,
        order_idx: 0,
    }];

    let html = db
        .render_html_for_chunk_with_variants(
            view,
            0,
            &value_variants,
            &HighlightSpec::default(),
            &RequestParams::default(),
        )
        .expect("render chunk 0");

    // The `<pb n="042"/>` must carry the injected child; the second
    // `<pb/>` (no @n) must NOT.
    assert!(
        html.contains(r#"data-n="042"><datei-label class="datei-label">042</datei-label></tei-pb>"#),
        "expected injected label as first child of tei-pb with n=042; got:\n{html}"
    );
    // Second <pb/> has no @n → selector [data-n] must NOT match, so it
    // renders with no injected child.
    assert_eq!(
        html.matches("<datei-label").count(),
        1,
        "only the <pb n=\"042\"/> gets an injection; got:\n{html}"
    );
    // Ancestor chain preserved (CLAUDE.md "the render contract").
    assert!(html.contains("<tei-tei"), "expected tei-tei ancestor: {html}");
}

/// Empty value-variants list → short-circuit path. Output MUST be
/// byte-identical to the vanilla `render_html_for_chunk` path.
#[test]
fn no_value_variants_no_injection() {
    let (_tmp, path, view) = seed();
    let db = IrDb::open(&path).unwrap();

    let html_no_variants = db
        .render_html_for_chunk_with_variants(view, 0, &[], &HighlightSpec::default(), &RequestParams::default())
        .expect("render");
    let html_baseline = db.render_html_for_chunk(view, 0).expect("baseline");

    assert_eq!(
        html_no_variants, html_baseline,
        "empty value-variants must be byte-identical to plain render"
    );
    assert!(
        !html_no_variants.contains("datei-label"),
        "no value-variants → no datei-label tag; got: {html_no_variants}"
    );
}

/// Seed a single-file view over a bit of TEI and return its id.
fn seed_xml(path: &std::path::Path, xml: &str) -> datei_store_build::ir::types::ViewId {
    let mut db = IrDb::open(path).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    // Every view carries a page setup; the render path requires it.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();
    db.close().unwrap();
    view
}

/// A literal-string value-variant on a regular element with content.
/// `InjectAt::Start` (the default) places the injected child right
/// after the open tag; the element's own content is untouched.
#[test]
fn inject_start_on_regular_element() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let view = seed_xml(
        &path,
        "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\">\n<text><body><p><persName>Kant</persName></p></body></text></TEI>",
    );
    let lg = LabelGenerator {
        parts: vec![LabelPart::Text { value: "★".into() }],
        inject_at: InjectAt::Start,
    };
    {
        let conn = Connection::open(&path).unwrap();
        view_edited_styles::insert(&conn, view, "persName", "tei-persname", 0, "", Some(&lg)).unwrap();
    }
    let db = IrDb::open(&path).unwrap();
    let vv = vec![ValueVariant {
        selector: parse_selector("tei-persname").unwrap(),
        label_generator: lg,
        order_idx: 0,
    }];
    let html = db
        .render_html_for_chunk_with_variants(view, 0, &vv, &HighlightSpec::default(), &RequestParams::default())
        .unwrap();
    assert!(
        html.contains(r#"><datei-label class="datei-label">★</datei-label>Kant</tei-persname>"#),
        "expected start-injected label before content; got:\n{html}"
    );
}

/// `InjectAt::End` places the injected child right before the close
/// tag, after the element's own content.
#[test]
fn inject_end_on_regular_element() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let view = seed_xml(
        &path,
        "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\">\n<text><body><p><persName>Kant</persName></p></body></text></TEI>",
    );
    let lg = LabelGenerator {
        parts: vec![LabelPart::Text { value: "★".into() }],
        inject_at: InjectAt::End,
    };
    {
        let conn = Connection::open(&path).unwrap();
        view_edited_styles::insert(&conn, view, "persName", "tei-persname", 0, "", Some(&lg)).unwrap();
    }
    let db = IrDb::open(&path).unwrap();
    let vv = vec![ValueVariant {
        selector: parse_selector("tei-persname").unwrap(),
        label_generator: lg,
        order_idx: 0,
    }];
    let html = db
        .render_html_for_chunk_with_variants(view, 0, &vv, &HighlightSpec::default(), &RequestParams::default())
        .unwrap();
    assert!(
        html.contains(r#">Kant<datei-label class="datei-label">★</datei-label></tei-persname>"#),
        "expected end-injected label after content; got:\n{html}"
    );
}
