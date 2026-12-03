//! Source-level gate: every view setting the field build resolves is part
//! of the field values' fingerprint.
//!
//! Each `view_config::resolve_*` called in `src/ir/fields_index/` outside
//! the fingerprint itself must also be called in
//! `src/ir/fields_index/fingerprint.rs` or in `src/ir/fields_index/mod.rs`,
//! whose view listing the fingerprint and the build share. Otherwise a
//! change to that setting would leave stale values looking current.

use std::collections::BTreeSet;

use datei_core_testing::engine_source::{read, rust_files};

const PREFIX: &str = "view_config::resolve_";

/// The `view_config::resolve_*` functions named in `src`, comments
/// stripped line by line (`//` only; the house style has no block
/// comments around these calls).
fn resolvers(src: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in src.lines() {
        let code = line.split("//").next().unwrap_or("");
        for (at, _) in code.match_indices(PREFIX) {
            let name: String = code[at + "view_config::".len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            out.insert(name);
        }
    }
    out
}

#[test]
fn every_view_setting_the_build_reads_is_fingerprinted() {
    let dir = "src/ir/fields_index";
    let sources: Vec<String> = rust_files(dir)
        .into_iter()
        .filter(|p| !p.ends_with("fingerprint.rs") && !p.ends_with("mod.rs") && !p.ends_with("tests.rs"))
        .collect();

    let mut fingerprinted = resolvers(&read(&format!("{dir}/fingerprint.rs")));
    fingerprinted.extend(resolvers(&read(&format!("{dir}/mod.rs"))));

    let mut missing = Vec::new();
    for path in &sources {
        for name in resolvers(&read(path)) {
            if !fingerprinted.contains(&name) {
                missing.push(format!("{path}: view_config::{name}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "a view setting the field build depends on is not in its fingerprint; \
         encode it in `fields_index::fingerprint`:\n{}",
        missing.join("\n")
    );
}
