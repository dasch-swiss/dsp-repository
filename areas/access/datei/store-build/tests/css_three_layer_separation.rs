//! Three-layer CSS separation invariants.
//!
//! The CSS system is split into three strictly separate concerns with
//! no direct interdependence. This test file enforces that separation
//! both at the architectural level (source-level gates) and at the
//! behavioural level (DB-driven flows).
//!
//! See `areas/access/datei/CONTEXT.md` (*Extracted, Edited and Applied CSS*) for the three layers.
//!
//! ```text
//! EXTRACTED CSS  (ODD → output_assets/.../css/extracted)
//!   • Source of truth, immutable after extraction.
//!   • Read by: user-copy seed, Restore action, Reset-variant action.
//!   • Never mutated by user actions.
//!         │
//!         │  ONE-WAY COPY (at view creation, or explicit Restore)
//!         ▼
//! USER CSS  (view_edited_styles)
//!   • The editable copy. All user actions edit ONLY this.
//!   • No origin column, no preset/user distinction, no ODD knowledge.
//!         │
//!         │  COMPOSE (read user copy only)
//!         ▼
//! APPLIED CSS  (output_assets/.../css/processed)
//!   • Composed from view_edited_styles only.
//!   • Composer NEVER reads extracted CSS.
//! ```

use datei_store_build::ir::writes::*;

fn read_src(rel: &str) -> String {
    datei_core_testing::engine_source::read(rel)
}

// ============================================================
// Source-level architectural gates
// ============================================================
//
// These tests enforce the "no direct dependency" rule by scanning
// module source for forbidden cross-module references. If the
// architecture is violated, these tests fail at compile-test time
// (no runtime needed). They are the cheapest possible safeguard
// against accidental re-coupling.

/// The composer must not read the extracted-CSS asset. It composes
/// strictly from `view_edited_styles`. Reading extracted would
/// re-couple Layer 1 (extracted) to Layer 3 (applied) — exactly the
/// coupling this architecture is designed to prevent.
#[test]
fn compose_styles_css_does_not_read_extracted_asset() {
    let src = read_src("src/processing/css_writer.rs");
    // The function may mention `extracted` only in doc comments;
    // ignore comment lines.
    let mut in_compose = false;
    for line in src.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("pub fn compose_styles_css") {
            in_compose = true;
            continue;
        }
        if in_compose {
            if trimmed.starts_with("///") || trimmed.starts_with("//") {
                continue;
            }
            assert!(
                !trimmed.contains("css_asset_name") && !trimmed.contains("read_output_asset"),
                "compose_styles_css must not read output assets — \
                 it composes from view_edited_styles only. \
                 Offending line: `{line}`"
            );
            if trimmed.starts_with("pub fn ") || trimmed.starts_with("fn ") {
                // Reached the next function. Stop.
                break;
            }
        }
    }
}

/// The user-css seed module (the one-way copy from extracted to
/// user_css) must not touch the output-asset store directly. It
/// receives the CSS text as a parameter. The orchestrator is the
/// only thing that bridges extracted → seed.
#[test]
fn edited_css_seed_module_does_not_read_output_assets() {
    let src = read_src("src/ir/edited_css_seed.rs");
    assert!(
        !src.contains("read_output_asset_in_conn"),
        "edited_css_seed must not read output assets directly. \
         The orchestrator passes CSS text as a string. \
         This enforces the strict separation between Layer 1 \
         (extracted) and Layer 2 (user_css)."
    );
    assert!(
        !src.contains("view_css_asset_name"),
        "edited_css_seed must not reference asset names. \
         Same rationale as above."
    );
}

/// `recompose_view_css` is the "edit-driven" path: it extracts and
/// composes, but does NOT touch `view_edited_styles`. The whole
/// reason the seed/reseed disaster happened was that this function
/// was both extracting AND copying. The copy must live in a
/// dedicated orchestrator entry point (`seed_edited_css_for_new_view`
/// / `reseed_edited_css_from_extracted`).
#[test]
fn recompose_view_css_does_not_seed_user_css() {
    let src = read_src("src/pipeline.rs");
    // Find the function body for `recompose_view_css`.
    let start = src.find("pub fn recompose_view_css(").expect("recompose_view_css exists");
    let after = &src[start..];
    // Find the matching closing brace. Crude but effective: scan for
    // the next `\npub fn ` or `\nfn ` after the opener.
    let end_marker = "\npub fn ";
    let end = after[1..].find(end_marker).map(|i| i + 1).unwrap_or(after.len());
    let body = &after[..end];

    // Strip line comments.
    let stripped: String = body
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        !stripped.contains("seed_from_extracted_css"),
        "recompose_view_css must NOT call seed_from_extracted_css. \
         The seed-from-extracted path lives only in \
         `seed_edited_css_for_new_view` and \
         `reseed_edited_css_from_extracted`. Edit-driven recompose \
         must never mutate view_edited_styles."
    );
    assert!(
        !stripped.contains("reseed_preset_markers"),
        "recompose_view_css must NOT call reseed_preset_markers. \
         That function is deleted as part of the three-layer \
         separation refactor."
    );
    assert!(
        !stripped.contains("edited_css_seed::"),
        "recompose_view_css must NOT call any edited_css_seed function. \
         The user copy is owned by view-create / Restore handlers, \
         not by recompose."
    );
    assert!(
        !stripped.contains("view_edited_styles::insert"),
        "recompose_view_css must NOT insert into view_edited_styles. \
         It reads the user copy (via the composer) but never writes."
    );
    assert!(
        !stripped.contains("view_edited_styles::delete"),
        "recompose_view_css must NOT delete from view_edited_styles. \
         The user copy is mutated only by user-facing handlers."
    );
}

/// `seed_edited_css_for_new_view` is the orchestrator's view-creation
/// entry point. It must extract first, then copy, then compose. The
/// copy must be unconditional (no count-based short-circuit) because
/// a fresh view has an empty user_css table.
#[test]
fn seed_edited_css_for_new_view_exists_and_calls_copy() {
    let src = read_src("src/pipeline.rs");
    assert!(
        src.contains("pub fn seed_edited_css_for_new_view"),
        "Orchestrator must expose `seed_edited_css_for_new_view` — \
         the view-creation entry point that runs extract → copy → \
         compose."
    );

    let start = src.find("pub fn seed_edited_css_for_new_view").unwrap();
    let after = &src[start..];
    let end_marker = "\npub fn ";
    let end = after[1..].find(end_marker).map(|i| i + 1).unwrap_or(after.len());
    let body = &after[..end];
    let stripped: String = body
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        stripped.contains("edited_css_seed::copy_from_css"),
        "seed_edited_css_for_new_view must call \
         edited_css_seed::copy_from_css to perform the one-way copy \
         from extracted CSS into the user's editable copy."
    );
}

/// `reseed_edited_css_from_extracted` is the orchestrator's reseed
/// entry point. It must wipe the user copy first, then re-copy from
/// freshly extracted CSS, then compose.
#[test]
fn reseed_edited_css_from_extracted_wipes_then_copies() {
    let src = read_src("src/pipeline.rs");
    assert!(
        src.contains("pub fn reseed_edited_css_from_extracted"),
        "Orchestrator must expose `reseed_edited_css_from_extracted` \
         — the Restore entry point that wipes the user copy and \
         re-copies from extracted CSS."
    );

    let start = src.find("pub fn reseed_edited_css_from_extracted").unwrap();
    let after = &src[start..];
    let end_marker = "\npub fn ";
    let end = after[1..].find(end_marker).map(|i| i + 1).unwrap_or(after.len());
    let body = &after[..end];
    let stripped: String = body
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        stripped.contains("delete_all_for_view"),
        "reseed_edited_css_from_extracted must wipe the user copy \
         before re-copying."
    );
    assert!(
        stripped.contains("edited_css_seed::copy_from_css"),
        "reseed_edited_css_from_extracted must call \
         edited_css_seed::copy_from_css after the wipe."
    );
}

// ============================================================
// Behavioural invariants
// ============================================================

/// The user-css seed module exposes exactly one public copy entry
/// point. The copy reads a CSS string and inserts one row per rule
/// into `view_edited_styles`. No assumptions about origin tagging,
/// no marker-class special-casing.
#[test]
fn edited_css_seed_copy_from_css_produces_one_row_per_rule() {
    use datei_store_build::ir::edited_css_seed::copy_from_css;
    use datei_store_build::ir::view_edited_styles::list_for_view;
    use datei_store_build::ir::IrDb;
    use tempfile::NamedTempFile;

    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();

    // The seed filters out a rule whose target the view's TEI does not
    // contain, so the fixture has to carry every target the CSS below names:
    // `hi` with `@rend="bold"` for the value-level rule, and `add`. Without
    // this the copy is correct but empty, and the assertion below would be
    // measuring the filter rather than the one-row-per-rule contract.
    const TEI: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>
<hi rend="bold">bold</hi><add>added</add>
</p></body></text>
</TEI>"##;
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, TEI, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v_copy").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    // Existence is `route_map`-scoped, so the map must exist.
    db.rebuild_route_map(view).unwrap();

    let css = "\
tei-hi { font-style: italic; }
tei-hi[data-rend=\"bold\"] { font-weight: bold; }
tei-hi.datei-no-rend { font-style: italic; }
tei-add { color: green; }
";

    db.with_lifecycle_tx(|tx| copy_from_css(tx.conn(), view, css)).unwrap();

    let rows = db.with_lifecycle_tx(|tx| list_for_view(tx.conn(), view)).unwrap();

    // 4 rules expected: 3 for hi, 1 for add. All under their bare
    // element names. No marker special-casing.
    assert_eq!(
        rows.len(),
        4,
        "every rule in the extracted CSS must become exactly one row \
         in view_edited_styles. got: {rows:#?}"
    );
    let hi_rows: Vec<_> = rows.iter().filter(|r| r.element == "hi").collect();
    let add_rows: Vec<_> = rows.iter().filter(|r| r.element == "add").collect();
    assert_eq!(hi_rows.len(), 3, "three hi rules → three rows");
    assert_eq!(add_rows.len(), 1, "one add rule → one row");
    // The marker-class rule is a synthesised shape: `datei-no-rend` lives in
    // `node_marker_classes`, not `attributes`, so the seed filter must never
    // judge it absent.
    assert!(
        hi_rows.iter().any(|r| r.selector.contains(".datei-no-rend")),
        "the marker-class rule must survive filtering: {hi_rows:#?}"
    );
}

/// A seeded rule loses a root-relative `url()` declaration and keeps the rest.
#[test]
fn edited_css_seed_drops_a_root_relative_url_declaration() {
    use datei_store_build::ir::edited_css_seed::copy_from_css;
    use datei_store_build::ir::view_edited_styles::list_for_view;
    use datei_store_build::ir::IrDb;
    use tempfile::NamedTempFile;

    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    const TEI: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p><add>added</add></p></body></text>
</TEI>"##;
    let kind = datei_store_build::ir::view_files::ViewFileKind::Tei;
    let sf = db
        .register_source_file(&datei_store_build::files::LogicalPath::new("d.xml").unwrap(), "d.xml", kind)
        .unwrap();
    db.load_source_file(sf, TEI, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v_root_url").unwrap();
    db.bind_view_file(view, sf, kind, 0).unwrap();
    db.rebuild_route_map(view).unwrap();

    let css = "tei-add { background: url(/x.png); color: red }";
    db.with_lifecycle_tx(|tx| copy_from_css(tx.conn(), view, css)).unwrap();
    let rows = db.with_lifecycle_tx(|tx| list_for_view(tx.conn(), view)).unwrap();
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].css_body, "color: red");
}

/// A rule whose every declaration was dropped is not seeded.
#[test]
fn edited_css_seed_skips_a_rule_whose_declarations_all_dropped() {
    use datei_store_build::ir::edited_css_seed::copy_from_css;
    use datei_store_build::ir::view_edited_styles::list_for_view;
    use datei_store_build::ir::IrDb;
    use tempfile::NamedTempFile;

    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    const TEI: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p><add>added</add></p></body></text>
</TEI>"##;
    let kind = datei_store_build::ir::view_files::ViewFileKind::Tei;
    let sf = db
        .register_source_file(&datei_store_build::files::LogicalPath::new("d.xml").unwrap(), "d.xml", kind)
        .unwrap();
    db.load_source_file(sf, TEI, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v_all_dropped").unwrap();
    db.bind_view_file(view, sf, kind, 0).unwrap();
    db.rebuild_route_map(view).unwrap();

    let css = "tei-add { background: url(/x.png) }";
    db.with_lifecycle_tx(|tx| copy_from_css(tx.conn(), view, css)).unwrap();
    let rows = db.with_lifecycle_tx(|tx| list_for_view(tx.conn(), view)).unwrap();
    assert!(rows.is_empty(), "{rows:#?}");
}

/// The copy must fail loud (not silently) if rows already exist for
/// the view. Callers must wipe explicitly with `delete_all_for_view`
/// before re-copying. This is the fix for the silent-no-op bug that
/// caused the entire regression this refactor is undoing.
#[test]
fn edited_css_seed_copy_from_css_errors_when_rows_exist() {
    use datei_store_build::ir::edited_css_seed::copy_from_css;
    use datei_store_build::ir::{view_edited_styles, IrDb};
    use tempfile::NamedTempFile;

    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v_already").unwrap();

    db.with_lifecycle_tx(|tx| view_edited_styles::insert(tx.conn(), view, "hi", "tei-hi", 0, "/* user */", None))
        .unwrap();

    let css = "tei-hi { font-style: italic; }\n";
    let result = db.with_lifecycle_tx(|tx| copy_from_css(tx.conn(), view, css));
    assert!(
        result.is_err(),
        "copy_from_css must error when rows already exist for the view \
         — silent no-op was the cause of the original regression. \
         Callers (Restore) must wipe explicitly first."
    );
}
