//! The chunk sort preset and the label generator are read only by the pass that persists chunk
//! orders and labels (`pipeline::repopulate_layer_b`, `ir::materialise`,
//! `ir::chunk_label_persist`). Render, cross-view and slot code reads the persisted rows, never
//! the preset or the generator.
//!
//! A source-level gate: each render-layer file must not name either. It works per file, so a
//! file that also persists stays off the list.

const FORBIDDEN: &[&str] = &["chunk_sort_preset", "LabelGenerator"];

const RENDER_LAYER_FILES: &[&str] = &[
    "src/viewer/render_chunk.rs",
    "src/ir/cross_view.rs",
    "src/viewer/slot_render.rs",
];

#[test]
fn render_layer_sources_contain_no_layer_a_references() {
    for rel in RENDER_LAYER_FILES {
        for (path, src) in datei_core_testing::engine_source::parts(rel) {
            for tok in FORBIDDEN {
                assert!(
                    !src.contains(tok),
                    "{path} must not name `{tok}`: render code reads persisted chunk orders and labels"
                );
            }
        }
    }
}
