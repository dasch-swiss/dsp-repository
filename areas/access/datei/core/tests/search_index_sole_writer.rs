//! Source-level gate: `ir::search_index` is the only writer of the
//! `search_*` tables.
//!
//! Outside `src/ir/search_index/` (the writer) and `src/ir/schema.rs` (the
//! DDL), no source file may contain an `INSERT` / `REPLACE` / `UPDATE` /
//! `DELETE` / `DROP` against a `search_` table. Every other place that must
//! empty the index calls `search_index::clear`; `search_fts` is an
//! external-content table that a stray `DELETE FROM` would corrupt, and
//! `search_case_fts` and `search_norm_case_fts` contentless ones that only
//! their commands empty.
//!
//! Comments are stripped first, and matching is whitespace-normalised and
//! case-insensitive, as in `config_no_load_write.rs`. String literals are
//! not tracked: a stray `/*` or `//` inside a string can only hide a write,
//! never invent one.

use datei_core_testing::engine_source;

/// Paths allowed to write the `search_*` tables.
const WRITERS: &[&str] = &["src/ir/search_index", "src/ir/schema.rs"];

/// Remove `//` line comments and `/* … */` block comments. Matching is
/// ASCII-only, so decoding bytes ≥0x80 as Latin-1 chars is harmless.
fn strip_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

/// Uppercase, with every run of ASCII whitespace collapsed to one space.
fn normalise(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut in_ws = false;
    for ch in src.to_ascii_uppercase().chars() {
        if ch.is_ascii_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    out
}

/// `INTO SEARCH_` covers every `INSERT … INTO` and `REPLACE INTO` form,
/// including the FTS commands (`INSERT INTO search_fts(search_fts) …`).
const FORBIDDEN: &[&str] = &[
    "INTO SEARCH_",
    "UPDATE SEARCH_",
    "DELETE FROM SEARCH_",
    "DROP TABLE SEARCH_",
    "DROP TABLE IF EXISTS SEARCH_",
];

#[test]
fn only_search_index_writes_search_tables() {
    let mut violations = Vec::new();
    for path in engine_source::rust_files("src") {
        if WRITERS.iter().any(|w| path.starts_with(w)) {
            continue;
        }
        let body = normalise(&strip_comments(&engine_source::read(&path)));
        for frag in FORBIDDEN {
            if body.contains(frag) {
                violations.push(format!("{path}: `{frag}`"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "only `ir::search_index` writes the `search_*` tables; empty the index \
         with `search_index::clear` and fill it with `search_index::build`. Found:\n{}",
        violations.join("\n")
    );
}
