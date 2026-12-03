//! `datei-core`'s integration tests: one test binary, as the incubator builds them.

mod bundled_fonts_digests;
mod chrome_theme_fixtures;
mod conflict_analyser;
mod css_writer_marker_class_guard;
mod css_writer_no_conflict_unchanged;
mod css_writer_not_clause_guard;
mod css_writer_unanalysable_warn;
mod declaration_eval_context;
mod dt_condition_eval;
mod dt_condition_validate;
mod dt_filter_eval;
mod dt_value_validate;
mod fields_index_fingerprint_keys;
mod fields_index_sole_writer;
mod file_port;
mod label_generator_eval;
mod no_legacy_font_surface;
mod odd_chain_port;
mod odd_hi_complex_multi_attr;
mod odd_merge_dedup_minimal_hi;
mod project_fonts_validation;
mod search_index_fingerprint_keys;
mod search_index_sole_writer;
mod search_strings_no_element_names;
mod sort_key_delegates_to_label_generator;
mod unresolved_refs_query_plan;
