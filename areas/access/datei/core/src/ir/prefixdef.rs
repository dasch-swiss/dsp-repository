//! `<prefixDef>` capture during load.
//!
//! TEI's `<prefixDef ident="…" matchPattern="…" replacementPattern="…"/>`
//! defines a regex-based prefix expansion used during reference
//! resolution. Capture happens at load time so that
//! resolve does not have to re-walk `attributes`.
//!
//! This module is intentionally a thin data carrier; the actual regex
//! cache used by resolve lives in `resolve.rs`.

/// One captured `<prefixDef>` row, ready to insert into `prefix_defs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixDefRow {
    pub ident: String,
    pub match_pattern: String,
    pub replacement_pattern: String,
}

/// Accumulator used by the load walker.
///
/// `<prefixDef>` elements are inserted into `nodes` like any other
/// element (round-trip preserved). Their `ident` / `matchPattern` /
/// `replacementPattern` attributes are *additionally* mirrored into
/// `prefix_defs`, keyed by `source_file_id`. The collector batches
/// inserts so that prepared-statement re-use is straightforward.
#[derive(Debug, Default)]
pub struct PrefixDefCollector {
    rows: Vec<PrefixDefRow>,
}

impl PrefixDefCollector {
    pub fn new() -> Self {
        Self { rows: Vec::new() }
    }

    /// Capture a `<prefixDef>` element's relevant attributes.
    ///
    /// Missing attributes silently skip the row — TEI permits
    /// `<prefixDef>` to omit any of them, in which case it is not a
    /// usable expansion definition. Resolve will never see it because
    /// it is not in `prefix_defs`.
    pub fn capture(&mut self, ident: Option<&str>, match_pattern: Option<&str>, replacement_pattern: Option<&str>) {
        if let (Some(i), Some(m), Some(r)) = (ident, match_pattern, replacement_pattern) {
            self.rows.push(PrefixDefRow {
                ident: i.to_string(),
                match_pattern: m.to_string(),
                replacement_pattern: r.to_string(),
            });
        }
    }

    pub fn rows(&self) -> &[PrefixDefRow] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}
