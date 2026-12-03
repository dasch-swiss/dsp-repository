//! Source-level gate: `ir::fields_index` is the only writer of the
//! `field_*` tables.
//!
//! Outside `src/ir/fields_index/` (the writer) and `src/ir/schema.rs` (the
//! DDL), no source file may contain an `INSERT` / `REPLACE` / `UPDATE` /
//! `DELETE` / `DROP` against a `field_` table. Every other place that must
//! empty the values calls `fields_index::clear`.
//!
//! Comments are stripped first, and matching is whitespace-normalised and
//! case-insensitive, as in `config_no_load_write.rs`. String literals are
//! not tracked: a stray `/*` or `//` inside a string can only hide a write,
//! never invent one.

use datei_core_testing::engine_source;

/// Paths allowed to write the `field_*` tables.
const WRITERS: &[&str] = &["src/ir/fields_index", "src/ir/schema.rs"];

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

/// `INTO FIELD_` covers every `INSERT … INTO` and `REPLACE INTO` form.
const FORBIDDEN: &[&str] = &[
    "INTO FIELD_",
    "UPDATE FIELD_",
    "DELETE FROM FIELD_",
    "DROP TABLE FIELD_",
    "DROP TABLE IF EXISTS FIELD_",
];

#[test]
fn only_fields_index_writes_field_tables() {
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
        "only `ir::fields_index` writes the `field_*` tables; empty them \
         with `fields_index::clear` and fill them with `fields_index::build`. Found:\n{}",
        violations.join("\n")
    );
}
