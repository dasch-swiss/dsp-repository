//! Rules over `datei-server`'s sources, as text: it serves read models only through `ReadModel`,
//! never holding an `IrDb`, which only the activation (Phase 4) opens; and its router is GET-only.

use std::path::{Path, PathBuf};

/// Every `.rs` file under `src/`, with its line comments removed.
fn sources() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let code = text
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .collect::<Vec<_>>()
                    .join("\n");
                out.push((path, code));
            }
        }
    }
    let mut out = Vec::new();
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
    assert!(out.len() > 10, "the sources were not found");
    out
}

#[test]
fn no_source_holds_an_irdb_and_only_the_activation_opens_one() {
    let held = regex::Regex::new(r"(?:[^:]:|&|<|->)\s*(?:mut\s+)?(?:[a-z_]+::)*IrDb\b").unwrap();
    for (path, code) in sources() {
        let activation = path.ends_with("src/activation.rs");
        assert!(activation || !code.contains("IrDb::open"), "{}: opens an IrDb", path.display());
        assert!(activation || !held.is_match(&code), "{}: holds an IrDb", path.display());
    }
}

#[test]
fn the_router_is_get_only() {
    let (_, serve) = sources().into_iter().find(|(p, _)| p.ends_with("src/serve.rs")).unwrap();
    assert!(serve.contains(".route("), "the routes were not found");
    for verb in ["post(", "put(", "delete(", "patch("] {
        assert!(!serve.contains(verb), "src/serve.rs mounts a {verb} route");
    }
}
