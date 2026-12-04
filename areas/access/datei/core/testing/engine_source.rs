//! The engine's sources as one tree, for the tests that read them: a module the move split across
//! `datei-core`, `datei-store`, `datei-store-build` and `datei-web` reads as its parts joined, in
//! that order.
//! Paths are the engine's own (`src/ir/query.rs`), relative to a crate root. The test's working
//! directory is the repository root (Bazel's runfiles), and its `data` holds each crate's `srcs`.

use std::path::{Path, PathBuf};

/// The DaTEI crates the engine was split into, lowest first.
pub const CRATES: [&str; 4] = ["core", "store", "store-build", "web"];

const ROOT: &str = "areas/access/datei";

fn in_crate(krate: &str, rel: &str) -> PathBuf {
    Path::new(ROOT).join(krate).join(rel)
}

/// The text of the engine file at `rel`: every crate's part, joined. Panics when no crate holds it.
#[must_use]
pub fn read(rel: &str) -> String {
    parts(rel).into_iter().map(|(_, text)| text).collect::<Vec<_>>().join("\n")
}

/// Each crate's part of the engine file at `rel`, as its repository path and text. Panics when
/// no crate holds it.
#[must_use]
pub fn parts(rel: &str) -> Vec<(String, String)> {
    let parts: Vec<(String, String)> = CRATES
        .iter()
        .map(|krate| in_crate(krate, rel))
        .filter(|path| path.is_file())
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            (path.to_string_lossy().into_owned(), text)
        })
        .collect();
    assert!(!parts.is_empty(), "no DaTEI crate holds {rel}");
    parts
}

/// The engine's `.rs` files under the directory `rel`, in any crate, as engine paths, sorted and
/// each once. Panics when no crate holds the directory.
#[must_use]
pub fn rust_files(rel: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut found = false;
    for krate in CRATES {
        let base = Path::new(ROOT).join(krate);
        let dir = base.join(rel);
        if dir.is_dir() {
            found = true;
            collect(&base, &dir, &mut out);
        }
    }
    assert!(found, "no DaTEI crate holds the directory {rel}");
    out.sort();
    out.dedup();
    out
}

fn collect(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            collect(base, &path, out);
        } else if path.extension().is_some_and(|x| x == "rs") {
            let rel = path.strip_prefix(base).expect("under the crate");
            out.push(rel.to_string_lossy().into_owned());
        }
    }
}
