//! A presenter URL is built with `ProjectRoot`, which puts the base in
//! front: a path literal starting with `/` in a `format!`, `href=`,
//! `action=` or `src=` of the presenter's sources would leave the base.

#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};

use regex::Regex;

/// The presenter's sources: its routes in `datei-server`, its pages in `datei-web`. The test's
/// working directory is the repository root (Bazel's runfiles), and its `data` holds both.
const SOURCES: [&str; 2] = ["areas/access/datei/server/src", "areas/access/datei/web/src/presenter"];

/// Files that build the root of every URL, so they may start one with `/`.
const BUILDERS: [&str; 2] = [
    "areas/access/datei/web/src/presenter/project_root.rs",
    "areas/access/datei/web/src/presenter/base.rs",
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The lines of `src` that start a URL with a literal `/`, outside a test
/// module.
fn root_relative_literals(src: &str) -> Vec<(usize, String)> {
    let literal = Regex::new(r#"(?:format!\(\s*r?#*"|\b(?:href|action|src)\s*=\s*\(?\s*")/"#).expect("regex");
    src.lines()
        .enumerate()
        .take_while(|(_, line)| line.trim() != "#[cfg(test)]")
        .filter(|(_, line)| literal.is_match(line))
        .map(|(n, line)| (n + 1, line.trim().to_owned()))
        .collect()
}

#[test]
fn the_scan_finds_a_root_relative_literal() {
    let src = "a\nlet u = format!(\"/x/{y}\");\nhtml! { a href=\"/z\" {} }\nlet ok = format!(\"{root}/x\");\n#[cfg(test)]\nlet t = format!(\"/t\");\n";
    let found: Vec<usize> = root_relative_literals(src).into_iter().map(|(n, _)| n).collect();
    assert_eq!(found, vec![2, 3]);
}

#[test]
fn no_presenter_source_starts_a_url_without_the_project_root() {
    let mut files = Vec::new();
    for dir in SOURCES {
        sources(Path::new(dir), &mut files);
    }
    assert!(!files.is_empty());
    let mut violations = Vec::new();
    for file in files {
        let name = file.to_string_lossy().replace('\\', "/");
        let is_test_file = file
            .file_name()
            .is_some_and(|n| n == "tests.rs" || n.to_string_lossy().ends_with("_tests.rs"));
        if BUILDERS.contains(&name.as_str()) || is_test_file {
            continue;
        }
        let src = std::fs::read_to_string(&file).expect("read");
        for (line, text) in root_relative_literals(&src) {
            violations.push(format!("{name}:{line}: {text}"));
        }
    }
    assert!(
        violations.is_empty(),
        "build presenter URLs with ProjectRoot; add a method there:\n{}",
        violations.join("\n")
    );
}
