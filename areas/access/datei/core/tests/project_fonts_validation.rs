//! Validation guards for the adopted-fonts list
//! (`available_fonts_catalog::validate_and_dedup`, the gate the
//! project-fonts write handler applies before persisting to
//! `project_meta.adopted_fonts_json`):
//! - Rejects fonts not in the bundled available-fonts catalog.
//! - Stores each name under the catalog's casing and deduplicates case-insensitively.
//! - Trims whitespace and ignores empty entries.
//! - All-or-nothing: one bad entry rejects the whole batch.

use datei_core::output::available_fonts_catalog::validate_and_dedup;

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn rejects_uncataloged_font() {
    let err = validate_and_dedup(v(&["NotARealFont123"])).expect_err("uncataloged font must be rejected");
    assert_eq!(err, "NotARealFont123", "the error names the offending font");
}

#[test]
fn accepts_junicode_which_is_a_bundled_family() {
    let out = validate_and_dedup(v(&["Junicode"])).expect("Junicode is in the catalog");
    assert_eq!(out, vec!["Junicode".to_string()]);
}

#[test]
fn stores_names_under_the_catalog_casing() {
    let out = validate_and_dedup(v(&["roboto mono"])).expect("Roboto Mono is in the catalog");
    assert_eq!(out, vec!["Roboto Mono".to_string()]);
}

#[test]
fn deduplicates_case_insensitively() {
    let out =
        validate_and_dedup(v(&["EB Garamond", "eb garamond", "EB GARAMOND"])).expect("cataloged, case variants dedup");
    assert_eq!(out, vec!["EB Garamond".to_string()], "stored under the catalog casing");
}

#[test]
fn trims_whitespace_and_ignores_empty() {
    let out =
        validate_and_dedup(v(&["  EB Garamond  ", "", "   ", "Roboto Mono"])).expect("whitespace and empties handled");
    assert_eq!(out, vec!["EB Garamond".to_string(), "Roboto Mono".to_string()]);
}

#[test]
fn all_or_nothing_rejects_whole_batch_on_first_bad_entry() {
    // One cataloged + one uncataloged entry: the whole batch is rejected,
    // nothing is returned.
    let err = validate_and_dedup(v(&["Roboto Mono", "NotARealFont999"]))
        .expect_err("batch with a bad entry must be rejected");
    assert_eq!(err, "NotARealFont999");
}
