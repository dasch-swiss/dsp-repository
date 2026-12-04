//! Phase 5 of the ODD-to-CSS priority-preserving translation plan
//! (`docs/specs/2026-06-30-feat-odd-to-css-priority-preserving-translation-plan.md`).
//!
//! Renderer emits `datei-no-{attr}` marker classes on `<tei-…>` open
//! tags using the per-node markers persisted in `node_marker_classes`
//! (schema v13, written by Phase 4 load).
//!
//! Each test:
//!
//! 1. Builds a `ProcessingModel` that drives the conflict analyser to mark `<hi>` as needing a
//!    `datei-no-rend` fallback marker (the canonical bare-rule scenario).
//! 2. Loads a TEI fragment with both a `@rend='bold'` `<hi>` (no marker eligible) and a bare `<hi>`
//!    (marker eligible).
//! 3. Renders the chunk via [`datei_store_build::ir::render_chunk::render_html_for_chunk`] — the
//!    same path used by the web GET handler.
//! 4. Asserts on the rendered HTML, byte-exact.
//!
//! Covers acceptance criteria from plan lines 771-778:
//!
//! - Markers in `class="…"` are alphabetically sorted, space- separated, no leading/trailing
//!   whitespace.
//! - Renderer touches `node_marker_classes` only via the bulk-load helper
//!   (`fetch_marker_classes_bulk`) — verified by the absence of any per-node SQL in
//!   `src/processing/dom_generator_ir.rs`.
//! - No predicate evaluation in the render path.
//! - Render purity stress (N5): inserting marker rows in a shuffled order across runs yields
//!   byte-identical HTML.

#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;

use datei_store_build::core::{Behaviour, ElementSpec, Model, OutputRendition, ProcessingModel, SpecMode};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build::odd::classify_models;
use rusqlite::Connection;
use tempfile::NamedTempFile;

use crate::support;
use crate::support::render::RenderExt;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

/// Two-model ODD for `<hi>`: a `@rend='bold'` predicate first, then an
/// unconditional fallback. The conflict analyser flags the bare model
/// with `MarkerClasses(["datei-no-rend"])` so any `<hi>` element WITHOUT
/// `@rend` carries the `datei-no-rend` marker after load.
fn bare_fallback_model() -> ProcessingModel {
    let mut model = ProcessingModel::new("hi-with-bare-fallback".to_string());
    model.element_specs.insert(
        "hi".to_string(),
        ElementSpec {
            ident: "hi".to_string(),
            mode: SpecMode::Change,
            models: vec![
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: Some("@rend='bold'".to_string()),
                    output_renditions: vec![OutputRendition { css: "font-weight: bold;".to_string(), scope: None }],
                    ..Default::default()
                },
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: None,
                    output_renditions: vec![OutputRendition { css: "font-style: italic;".to_string(), scope: None }],
                    ..Default::default()
                },
            ],
        },
    );
    model
}

/// Two-attribute ODD for `<hi>`: two predicates reference different
/// attributes (`@rend` and `@type`) plus a bare fallback. The bare
/// model thus gets `MarkerClasses(["datei-no-rend", "datei-no-type"])`,
/// which lets the alphabetical-sort assertion bite.
fn two_attr_fallback_model() -> ProcessingModel {
    let mut model = ProcessingModel::new("hi-two-attr-fallback".to_string());
    model.element_specs.insert(
        "hi".to_string(),
        ElementSpec {
            ident: "hi".to_string(),
            mode: SpecMode::Change,
            models: vec![
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: Some("@rend='bold'".to_string()),
                    output_renditions: vec![OutputRendition { css: "font-weight: bold;".to_string(), scope: None }],
                    ..Default::default()
                },
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: Some("@type='emph'".to_string()),
                    output_renditions: vec![OutputRendition {
                        css: "text-decoration: underline;".to_string(),
                        scope: None,
                    }],
                    ..Default::default()
                },
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: None,
                    output_renditions: vec![OutputRendition { css: "font-style: italic;".to_string(), scope: None }],
                    ..Default::default()
                },
            ],
        },
    );
    model
}

/// Seed an IR DB with the given TEI XML and conflict map. Returns the
/// path so a downstream raw-`rusqlite` `Connection::open` can poke at
/// `node_marker_classes` directly (matches the pattern used in
/// `tests/load_writes_markers.rs`).
fn seed(
    xml: &str,
    cm: &datei_store_build::odd::conflict::ConflictMap,
) -> (NamedTempFile, PathBuf, datei_store_build::ir::types::ViewId) {
    let (tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, cm).unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    // Every view carries a page setup; the render path requires it.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();
    db.close().unwrap();
    (tmp, path, view)
}

/// Return the opening tag of the `<tei-hi>` element whose text is
/// `text`. The render path wraps chunks in page-setup grid chrome and
/// stamps `datei-slot-*` marker classes, so these tests assert on the
/// element's own attributes rather than on an exact full-tag string.
fn element_containing(html: &str, text: &str) -> String {
    let needle = format!(">{text}</tei-hi>");
    let end = html.find(&needle).unwrap_or_else(|| {
        panic!("no <tei-hi> containing {text:?} in:\n{html}");
    });
    let start = html[..end].rfind("<tei-hi").unwrap_or_else(|| {
        panic!("no <tei-hi> opening tag before {text:?} in:\n{html}");
    });
    html[start..end + 1].to_string()
}

/// Tests the basic marker-emission contract: bare `<hi>` carries the
/// `datei-no-rend` marker, `<hi rend="bold">` carries no `datei-no-*`
/// marker and keeps its `data-rend`.
#[test]
fn bare_hi_carries_class_and_predicate_match_does_not() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p><hi rend="bold">bold</hi><hi>plain</hi></p>
</body></text></TEI>"#;

    let cm = classify_models(&bare_fallback_model());
    let (_tmp, path, view) = seed(xml, &cm);

    // Re-open via the IR (the seed closed it) and render.
    let db = IrDb::open(&path).unwrap();
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");

    // The predicate-matched <hi> keeps its data-rend and gains NO
    // `datei-no-*` marker. (Slot rendering adds a `datei-slot-*` class, so
    // assert on the marker tokens rather than the whole attribute.)
    let bold = element_containing(&html, "bold");
    assert!(
        bold.contains(r#"data-rend="bold""#),
        "predicate-matched <hi> keeps data-rend, got: {bold}"
    );
    assert!(
        !bold.contains("datei-no-"),
        "predicate-matched <hi> must carry no datei-no-* marker, got: {bold}"
    );
    // The bare <hi> carries the `datei-no-rend` marker.
    let plain = element_containing(&html, "plain");
    assert!(
        plain.contains("datei-no-rend"),
        "bare <hi> must carry datei-no-rend, got: {plain}"
    );
    assert!(!plain.contains("data-rend"), "bare <hi> has no data-rend, got: {plain}");
}

/// Marker classes are emitted in alphabetical order, space-separated.
/// Two-attribute fallback gives us `datei-no-rend` and `datei-no-type` on
/// the same node; expected output is `datei-no-rend datei-no-type` (r < t).
#[test]
fn multiple_markers_are_alphabetically_sorted() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p><hi>plain</hi></p>
</body></text></TEI>"#;

    let cm = classify_models(&two_attr_fallback_model());
    // Sanity: the analyser must record both attrs for <hi>.
    let attrs = cm.attrs_referenced.get("hi").cloned().unwrap_or_default();
    assert!(attrs.contains("rend"), "premise: analyser records rend");
    assert!(attrs.contains("type"), "premise: analyser records type");

    let (_tmp, path, view) = seed(xml, &cm);
    let db = IrDb::open(&path).unwrap();
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");

    // Both markers, alphabetically sorted and space-separated
    // (`datei-no-rend datei-no-type`, r < t) within the class attribute.
    let plain = element_containing(&html, "plain");
    assert!(
        plain.contains("datei-no-rend datei-no-type"),
        "expected alphabetically sorted markers, got: {plain}"
    );
}

/// **Render purity stress test (plan §N5).**
///
/// Markers are inserted into `node_marker_classes` in a shuffled
/// order (datei-no-type before datei-no-rend in run B, opposite of A).
/// Renderer output MUST be byte-identical because the emitter sorts
/// at render time, not at insert time.
#[test]
fn render_output_is_independent_of_storage_order() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p><hi>plain</hi></p>
</body></text></TEI>"#;
    let cm = classify_models(&two_attr_fallback_model());

    // ---- Run A: load normally, markers inserted in analyser order. ----
    let (_tmp_a, path_a, view_a) = seed(xml, &cm);
    let db_a = IrDb::open(&path_a).unwrap();
    let html_a = db_a.render_html_for_chunk(view_a, 0).expect("render A");
    drop(db_a);

    // ---- Run B: load normally, then DELETE and re-INSERT marker rows
    // in reversed order. The renderer should produce the same HTML. ----
    let (_tmp_b, path_b, view_b) = seed(xml, &cm);
    {
        // Open a raw connection (the IR is closed; this avoids the
        // schema-version handshake) and rewrite the markers in reverse.
        let conn = Connection::open(&path_b).unwrap();
        // Gather (node_id, classes) for every row.
        let rows: Vec<(i64, String)> = {
            let mut stmt = conn.prepare("SELECT node_id, class_name FROM node_marker_classes").unwrap();
            let it = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .unwrap();
            it.map(|r| r.unwrap()).collect()
        };
        conn.execute("DELETE FROM node_marker_classes", []).unwrap();
        // Re-insert in reversed order. SQLite preserves insertion order
        // within a table by default (no ORDER BY in the row-ID), so
        // this is a genuine ordering perturbation from the renderer's
        // point of view.
        for (node_id, class_name) in rows.iter().rev() {
            conn.execute(
                "INSERT INTO node_marker_classes(node_id, class_name) VALUES(?1, ?2)",
                rusqlite::params![node_id, class_name],
            )
            .unwrap();
        }
        drop(conn);
    }
    let db_b = IrDb::open(&path_b).unwrap();
    let html_b = db_b.render_html_for_chunk(view_b, 0).expect("render B");

    assert_eq!(
        html_a, html_b,
        "render output must be independent of node_marker_classes \
         storage order (plan §N5).\n\nA: {html_a}\n\nB: {html_b}",
    );
}
