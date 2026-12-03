//! The ODD chain resolves through `ProjectFiles`: `schemaSpec/@source`
//! names a parent ODD by a path relative to the including ODD.

use datei_core::files::{FileRole, LogicalPath, ProjectFiles, ProjectFilesError};
use datei_core::{load_odd_models, resolve_odd_chain, resolve_odd_chain_logged, OddSkip, ProcessingModel};
use datei_core_testing::ProjectBuilder;

fn path(s: &str) -> LogicalPath {
    LogicalPath::new(s).unwrap()
}

/// An ODD whose `<hi>` has one model with `cssClass="{class}"`, merged
/// with `mode`, and whose `schemaSpec` carries `source` when given.
fn odd(ident: &str, source: Option<&str>, class: &str, mode: &str) -> Vec<u8> {
    let source = source.map(|s| format!(r#" source="{s}""#)).unwrap_or_default();
    format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<schemaSpec ident="{ident}"{source}>
  <elementSpec ident="hi" mode="{mode}">
    <model behaviour="inline" cssClass="{class}"/>
  </elementSpec>
</schemaSpec>
</body></text></TEI>"#
    )
    .into_bytes()
}

fn files(entries: &[(&str, Vec<u8>)]) -> ProjectFiles {
    let mut files = ProjectBuilder::new();
    for (p, bytes) in entries {
        files.insert(path(p), FileRole::Odd, bytes.clone()).unwrap();
    }
    ProjectFiles::open(files.into_source()).unwrap()
}

fn hi_classes(model: &ProcessingModel) -> Vec<String> {
    model.element_specs["hi"]
        .models
        .iter()
        .map(|m| m.css_class.clone().unwrap_or_default())
        .collect()
}

#[test]
fn a_parent_named_by_a_relative_path_resolves() {
    let files = files(&[
        ("odd/parent.odd", odd("parent", None, "p", "add")),
        ("odd/child.odd", odd("child", Some("parent.odd"), "c", "change")),
    ]);
    let (model, warnings) = resolve_odd_chain(&files, &path("odd/child.odd")).unwrap();
    assert_eq!(hi_classes(&model), ["c", "p"]);
    assert_eq!(model.ident, "child");
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn a_parent_up_one_directory_resolves_against_the_including_odd() {
    let files = files(&[
        ("odd/b.odd", odd("b", None, "b", "add")),
        ("odd/sub/a.odd", odd("a", Some("../b.odd"), "a", "change")),
    ]);
    let (model, warnings) = resolve_odd_chain(&files, &path("odd/sub/a.odd")).unwrap();
    assert_eq!(hi_classes(&model), ["a", "b"]);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn a_percent_encoded_source_resolves() {
    let files = files(&[
        ("odd/my parent.odd", odd("parent", None, "p", "add")),
        ("odd/child.odd", odd("child", Some("my%20parent.odd"), "c", "change")),
    ]);
    let (model, warnings) = resolve_odd_chain(&files, &path("odd/child.odd")).unwrap();
    assert_eq!(hi_classes(&model), ["c", "p"]);
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// Resolves `odd/child.odd` with `@source` set to `source` and asserts
/// the chain ends at the child with one warning of `reason`.
fn assert_skipped(source: &str, others: &[(&str, Vec<u8>)], reason: OddSkip) {
    let mut entries = vec![("odd/child.odd", odd("child", Some(source), "c", "change"))];
    entries.extend(others.iter().cloned());
    let files = files(&entries);
    let (model, warnings) = resolve_odd_chain(&files, &path("odd/child.odd")).unwrap();
    assert_eq!(hi_classes(&model), ["c"]);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].reason, reason);
    assert_eq!(warnings[0].child_odd, "odd/child.odd");
    assert_eq!(warnings[0].missing_parent, source);
}

#[test]
fn a_source_not_in_the_layout_is_skipped_with_a_warning() {
    assert_skipped("never-uploaded.odd", &[], OddSkip::NotInLayout);
}

#[test]
fn a_url_source_is_skipped_with_a_warning() {
    assert_skipped(
        "https://www.tei-c.org/release/xml/tei/odd/tei_simplePrint.odd",
        &[],
        OddSkip::Url,
    );
}

#[test]
fn a_source_leaving_the_root_is_skipped_with_a_warning() {
    assert_skipped(
        "../../outside.odd",
        &[("odd/outside.odd", odd("outside", None, "o", "add"))],
        OddSkip::LeavesRoot,
    );
}

#[test]
fn a_cycle_stops_with_a_warning() {
    let files = files(&[
        ("odd/a.odd", odd("a", Some("b.odd"), "a", "change")),
        ("odd/b.odd", odd("b", Some("a.odd"), "b", "change")),
    ]);
    let (model, warnings) = resolve_odd_chain(&files, &path("odd/a.odd")).unwrap();
    assert_eq!(hi_classes(&model), ["a", "b"]);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].reason, OddSkip::Cycle);
    assert_eq!(warnings[0].child_odd, "odd/b.odd");
    assert_eq!(warnings[0].missing_parent, "a.odd");
}

#[tracing_test::traced_test]
#[test]
fn the_logged_chain_logs_each_skipped_source_once_with_its_reason() {
    let files = files(&[(
        "odd/child.odd",
        odd(
            "child",
            Some("https://www.tei-c.org/release/xml/tei/odd/tei_simplePrint.odd"),
            "c",
            "change",
        ),
    )]);
    let model = resolve_odd_chain_logged(&files, &path("odd/child.odd")).unwrap();
    assert_eq!(hi_classes(&model), ["c"]);
    logs_assert(|lines: &[&str]| {
        let skipped: Vec<_> = lines.iter().filter(|l| l.contains("ODD @source skipped")).collect();
        match skipped.as_slice() {
            [line] if line.contains("WARN") && line.contains("a URL") => Ok(()),
            other => Err(format!("expected one warning naming the reason, got {other:?}")),
        }
    });
}

#[tracing_test::traced_test]
#[test]
fn an_odd_that_does_not_parse_is_skipped_and_the_others_load() {
    let files = files(&[
        ("odd/a.odd", odd("a", None, "a", "add")),
        ("odd/broken.odd", b"<TEI><schemaSpec".to_vec()),
        ("odd/b.odd", odd("b", None, "b", "add")),
    ]);
    let models = load_odd_models(&files, &[path("odd/a.odd"), path("odd/broken.odd"), path("odd/b.odd")]).unwrap();
    let idents: Vec<&str> = models.iter().map(|m| m.ident.as_str()).collect();
    assert_eq!(idents, ["a", "b"]);
    logs_assert(|lines: &[&str]| {
        let skipped: Vec<_> = lines.iter().filter(|l| l.contains("ODD does not parse")).collect();
        match skipped.as_slice() {
            [line] if line.contains("WARN") && line.contains("odd/broken.odd") => Ok(()),
            other => Err(format!("expected one warning naming the ODD, got {other:?}")),
        }
    });
}

#[test]
fn an_odd_the_port_cannot_serve_fails_the_load_naming_it() {
    let files = files(&[("odd/a.odd", odd("a", None, "a", "add"))]);
    match load_odd_models(&files, &[path("odd/a.odd"), path("odd/gone.odd")]) {
        Err(ProjectFilesError::NotInLayout { path: p }) => assert_eq!(p, path("odd/gone.odd")),
        other => panic!("expected NotInLayout for odd/gone.odd, got {other:?}"),
    }
}
