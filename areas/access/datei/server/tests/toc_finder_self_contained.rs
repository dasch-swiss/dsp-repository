//! Source gate: the TOC panel (with its fast filter) and the finder are
//! self-contained. Neither names the index pages' modules (`indexes`,
//! `index`) nor the other's: each owns its matching rule and shares only
//! the search profile's folding (`ir::search_strings::TextFolder`), so
//! either can change or go without touching the others.
//!
//! They meet in two places outside these sources, both by design: the
//! reading page shell (`web/src/presenter/mod.rs`) lays out both panels,
//! and `carried_find` (`server/src/serve.rs`) reads the carried finder
//! query once for every reading route, the TOC's included, so the links a
//! panel writes keep it.

use std::path::Path;

const ROOT: &str = "areas/access/datei";

/// The TOC's sources: the viewer, which renders the panel and holds its
/// fast filter, and the filter's route.
const TOC: &[&str] = &["web/src/viewer", "server/src/serve/panel_filter.rs"];
/// The finder's sources: its model and pages, and its route.
const FINDER: &[&str] = &[
    "web/src/presenter/finder.rs",
    "web/src/presenter/finder",
    "server/src/serve/finder.rs",
];
const INDEX_PAGES: &[&str] = &["indexes", "index"];

fn rust_files(rel: &str) -> Vec<String> {
    let path = Path::new(ROOT).join(rel);
    if path.is_file() {
        return vec![path.to_string_lossy().into_owned()];
    }
    let mut out = Vec::new();
    let mut dirs = vec![path];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display())) {
            let p = entry.expect("a directory entry").path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p.to_string_lossy().into_owned());
            }
        }
    }
    out
}

/// `line` without its `//` comment; a `//` inside a string literal stays.
fn without_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if in_string => i += 1,
            b'"' => in_string = !in_string,
            b'/' if !in_string && bytes.get(i + 1) == Some(&b'/') => return &line[..i],
            _ => {}
        }
        i += 1;
    }
    line
}

/// The code of `src`, without `//` comments.
fn code(src: &str) -> String {
    src.lines().map(without_comment).collect::<Vec<_>>().join("\n")
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `code` names the module `module`: as a segment of a `use`
/// tree, grouped imports included, or as a path segment (`module::`).
fn names(code: &str, module: &str) -> bool {
    let in_use = code.split(';').any(|statement| {
        let statement = statement.trim_start();
        let tree = statement.strip_prefix("pub ").unwrap_or(statement);
        let tree = tree.strip_prefix("pub(crate) ").unwrap_or(tree);
        tree.starts_with("use ") && tree.split(|c: char| !is_ident(c)).any(|segment| segment == module)
    });
    let as_path = code
        .match_indices(&format!("{module}::"))
        .any(|(at, _)| !code[..at].chars().next_back().is_some_and(is_ident));
    in_use || as_path
}

fn offenders(sources: &[&str], forbidden: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for rel in sources {
        let files = rust_files(rel);
        assert!(!files.is_empty(), "no source at {rel}");
        for file in files {
            let src = code(&std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("read {file}: {e}")));
            for module in forbidden {
                if names(&src, module) {
                    out.push(format!("{file} names the module `{module}`"));
                }
            }
        }
    }
    out
}

#[test]
fn toc_names_neither_the_index_pages_nor_the_finder() {
    let forbidden: Vec<&str> = INDEX_PAGES.iter().copied().chain(["finder"]).collect();
    let found = offenders(TOC, &forbidden);
    assert!(found.is_empty(), "the TOC must be self-contained:\n{}", found.join("\n"));
}

#[test]
fn finder_names_neither_the_index_pages_nor_the_toc() {
    let forbidden: Vec<&str> = INDEX_PAGES.iter().copied().chain(["toc_filter", "panel_filter"]).collect();
    let found = offenders(FINDER, &forbidden);
    assert!(found.is_empty(), "the finder must be self-contained:\n{}", found.join("\n"));
}

#[test]
fn the_gate_sees_grouped_imports_and_paths() {
    assert!(names(&code("use crate::presenter::{finder, Base};"), "finder"));
    assert!(names(&code("use super::{\n    finder::Finder,\n    x,\n};"), "finder"));
    assert!(names(&code("let f = finder::parse(q);"), "finder"));
    assert!(names(&code("let u = \"http://x\"; let f = finder::parse(q);"), "finder"));
}

#[test]
fn the_gate_ignores_fields_comments_and_longer_names() {
    assert!(!names(&code("struct PanelSet { finder: bool }"), "finder"));
    assert!(!names(&code("use crate::serve::finders; // finder::x"), "finder"));
    assert!(!names(&code("let n = search_index::open();"), "index"));
}
