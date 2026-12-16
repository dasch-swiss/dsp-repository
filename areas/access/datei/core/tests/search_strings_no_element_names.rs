//! Source-level gate: the search-string engine is driven by the profile and
//! the realisation declaration and knows no element of them. No element,
//! ancestor, child-element, form or attribute name of the default profile or
//! the TEI default declaration may appear as a string literal in
//! `src/ir/search_strings/` outside the `#[cfg(test)] mod tests` block that
//! ends a file.

use std::collections::BTreeSet;

use datei_core::config::realisation::PlaceKind;
use datei_core::ir::search_profile::SearchProfile;
use datei_core::processing::realisation::tei_default_declaration;
use datei_core_testing::engine_source;

fn profile_names() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for rule in SearchProfile::default_profile().rule {
        names.insert(rule.element);
        names.extend(rule.ancestor);
        names.extend(rule.children.into_iter().map(|c| c.element));
    }
    for place in tei_default_declaration().iter().flat_map(|r| r.places()) {
        names.insert(place.element().as_str().to_string());
        match place.kind() {
            PlaceKind::Pair { forms } => names.extend(forms.iter().map(|f| f.as_str().to_string())),
            PlaceKind::Value { attribute } => {
                names.insert(attribute.as_str().to_string());
            }
            PlaceKind::Optional => {}
        }
    }
    names
}

const TESTS: &str = "\n#[cfg(test)]\nmod tests {\n";

/// The source before its `#[cfg(test)] mod tests` block, asserting that
/// the block is the file's last item: after it, nothing starts a line at
/// column 0 but its closing brace.
fn without_tests<'a>(path: &str, src: &'a str) -> &'a str {
    let Some(at) = src.rfind(TESTS) else {
        return src;
    };
    let block = &src[at + TESTS.len()..];
    let top_level: Vec<&str> = block.lines().filter(|l| l.starts_with(|c: char| !c.is_whitespace())).collect();
    assert_eq!(top_level, ["}"], "{path}: the tests block is not the last item");
    &src[..at]
}

#[test]
fn engine_source_has_no_profile_element_name_literal() {
    let names = profile_names();
    assert!(names.contains("lb") && names.contains("choice") && names.contains("corr") && names.contains("supplied"));
    let mut files = 0;
    let mut offences = Vec::new();
    for (path, src) in engine_source::rust_files("src/ir/search_strings")
        .iter()
        .flat_map(|rel| engine_source::parts(rel))
    {
        files += 1;
        let code = without_tests(&path, &src);
        for name in &names {
            if code.contains(&format!("\"{name}\"")) {
                offences.push(format!("{path}: \"{name}\""));
            }
        }
    }
    assert!(files >= 5, "scanned only {files} files");
    assert!(offences.is_empty(), "element names in engine: {offences:?}");
}
