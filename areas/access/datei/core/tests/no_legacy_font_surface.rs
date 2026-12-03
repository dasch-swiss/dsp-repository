//! Grep gate: the legacy per-view "select one built-in font" surface
//! (FontConfig, AVAILABLE_FONTS, FontDefinition, get_default_font,
//! the hard-coded `"gentium-plus"` default) must not appear anywhere
//! under a workspace crate's `src/`. The project-level font management plan replaced
//! this surface with the project-scoped adopted-fonts list, stored in
//! the IR DB (`project_meta.adopted_fonts_json`).
//!
//! Docs mentions in `docs/specs/…-*.md` are historical and are not
//! scanned.

use datei_core_testing::engine_source;

#[test]
fn no_legacy_font_symbols_remain_in_src() {
    let files: Vec<(String, String)> = engine_source::rust_files("src")
        .iter()
        .flat_map(|rel| engine_source::parts(rel))
        .collect();
    assert!(!files.is_empty(), "must find some .rs files under the crates' src/");

    // Symbols that MUST NOT appear anywhere in src/**/*.rs.
    let needles = [
        "AVAILABLE_FONTS",
        "FontDefinition",
        "FontConfig",
        "get_default_font",
        // The historic default font slug.
        "\"gentium-plus\"",
    ];

    let mut violations: Vec<String> = Vec::new();
    for (path, content) in &files {
        for needle in &needles {
            if content.contains(needle) {
                violations.push(format!("{path} contains legacy font symbol `{needle}`"));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Legacy font surface must be fully removed. Offenders:\n{}",
        violations.join("\n")
    );
}
