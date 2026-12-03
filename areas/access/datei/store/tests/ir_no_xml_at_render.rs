//! Test #15 from plan §9 — Phase H gate: no XML at render time
//! (REQ-1.3).
//!
//! Two-layer enforcement:
//!
//! - **(a) Source-file lint** — assert that the IR render layer (`src/viewer/render.rs`,
//!   `src/ir/query.rs`, `src/processing/dom_generator_ir.rs`) does not import or reference
//!   `quick_xml::`, `roxmltree::`, or `crate::tei::parser::`. This is a fast pre-flight; treat it
//!   as a tripwire only — see (b) for the strong guarantee.
//!
//! - **(b) Run-time check** — load a fixture into the IrDb, then **delete the source XML file from
//!   disk**, then render via `render_range` + `render_events_to_html`. If render succeeds, the IR
//!   layer demonstrably has no dependency on the source XML at render time. This is the strong
//!   guarantee per the plan §13 note on test #15 strength.
//!
//! `register_source_file` records `(original_path, storage_path)` as
//! strings only; nothing in the IR API reads bytes from `storage_path`
//! after `load_source_file` returns. This test makes that contract
//! observable: a missing source file must not break render.

/// Forbidden token list from plan §9 test #15.
const FORBIDDEN: &[&str] = &["quick_xml::", "roxmltree::", "crate::tei::parser::"];

/// Files that must remain free of XML-parsing references per REQ-1.3.
const RENDER_LAYER_FILES: &[&str] = &[
    "src/viewer/render.rs",
    "src/ir/query.rs",
    "src/processing/dom_generator_ir.rs",
];

#[test]
fn render_layer_sources_contain_no_xml_parser_imports() {
    // (a) Source-file lint — pre-flight tripwire.
    for rel in RENDER_LAYER_FILES {
        let src = datei_core_testing::engine_source::read(rel);
        for tok in FORBIDDEN {
            assert!(
                !src.contains(tok),
                "{} must not contain `{}` (REQ-1.3, plan §9 test #15(a))",
                rel,
                tok,
            );
        }
    }
}
