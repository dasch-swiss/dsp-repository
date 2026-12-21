//! Sort-key evaluator — Layer A → Layer B input for `chunk_orders`.
//!
//! Pure module (no I/O). Delegates all per-key value resolution to
//! [`label_generator::eval_label_part_piece`] via
//! [`SortKey::as_label_part`], so the sort evaluator and the label
//! evaluator agree bit-for-bit on target/regex/occurrence semantics.
//! Direction is applied here, not by the label-part evaluator.
//!
//! **Read only by the persist pass.** Nothing in the render, menu,
//! paginator, or cross-view path calls this module — the invariant
//! is enforced by `datei-store-build`'s `tests/preset_no_read_at_render.rs`.
//!
//! # Semantics
//!
//! Keys are applied left-to-right. For each chunk, each key
//! resolves to a `String` via [`evaluate_sort_key`]; missing
//! attributes / non-matching regex / no-such-occurrence resolve to
//! `""`. Direction is applied per-key:
//! [`Direction::Asc`] orders lexicographically (empty sorts first,
//! non-empty in lexicographic order); [`Direction::Desc`] reverses
//! that. Document order (`route_map.chunk_idx`) is the deterministic
//! tiebreaker for chunks that compare equal on every configured key
//! .
//!
//! # Empty-preset fallback
//!
//! If `preset.is_empty()`, [`sort_chunks`] returns chunks in
//! `chunk_idx` order — the "no preset authored" case documented
//! in `ChunkSortPreset`.

use regex::Regex;

use super::label_generator::{eval_label_part_piece, EvalContext, RegexCache};
use crate::config::{AttrRegex, ChunkSortPreset, Direction, SortKey};
use crate::ir::types::NodeId;

/// Save-time validation error for a [`ChunkSortPreset`]. Mirrors
/// [`label_generator::LabelGeneratorValidationError`](super::label_generator::LabelGeneratorValidationError):
/// wraps the offending sort-key index, the regex mode (`"match"` or
/// `"sub"`), and the underlying parse error message so handlers can
/// surface a specific, actionable error to the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortPresetValidationError {
    /// 0-based index of the offending [`SortKey`] in the preset.
    pub key_index: usize,
    /// Which pattern failed — `"match"` or `"sub"`.
    pub mode: &'static str,
    /// The `regex-syntax` parse error message.
    pub message: String,
}

impl std::fmt::Display for SortPresetValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "chunk_sort_preset key #{} ({} regex): {}",
            self.key_index, self.mode, self.message
        )
    }
}

impl std::error::Error for SortPresetValidationError {}

/// Save-time validation: reject a [`ChunkSortPreset`] whose regex
/// patterns fail to compile.
///
/// Called by the display-unit save handler before persisting so
/// users get an actionable error at save time rather than a silently-
/// empty sort key at repopulation time. Walks the keys in order;
/// returns the first offending key with its index and the underlying
/// `regex-syntax` parse error.
pub fn validate_chunk_sort_preset(preset: &ChunkSortPreset) -> Result<(), SortPresetValidationError> {
    for (idx, key) in preset.keys.iter().enumerate() {
        let regex = match key {
            SortKey::AttributeRef { regex, .. } | SortKey::ElementText { regex, .. } => regex,
        };
        let Some(kind) = regex else { continue };
        match kind {
            AttrRegex::Match { pattern } => {
                if let Err(err) = Regex::new(pattern) {
                    return Err(SortPresetValidationError { key_index: idx, mode: "match", message: err.to_string() });
                }
            }
            AttrRegex::Sub { pattern, .. } => {
                if let Err(err) = Regex::new(pattern) {
                    return Err(SortPresetValidationError { key_index: idx, mode: "sub", message: err.to_string() });
                }
            }
        }
    }
    Ok(())
}

/// Evaluate a single [`SortKey`] against an [`EvalContext`].
///
/// Returns the empty string when:
/// - the target's referenced attribute is absent,
/// - the target is [`crate::config::Target::ElementByOccurrence`] and the selected occurrence is
///   out of range,
/// - the target is [`crate::config::Target::Ancestor`] and no ancestor (or, with `then`, no element
///   inside it) matches the selection, or
/// - a configured regex fails to compile or (in `Match` mode) does not match.
///
/// Delegates to
/// [`label_generator::eval_label_part_piece`](super::label_generator::eval_label_part_piece)
/// so the missing-value contract mirrors the label evaluator's.
pub fn evaluate_sort_key(sort_key: &SortKey, ctx: &EvalContext) -> String {
    let part = sort_key.as_label_part();
    let mut cache: RegexCache = std::collections::HashMap::new();
    eval_label_part_piece(&part, ctx, &mut cache)
}

/// Sort chunks by the preset and return their `NodeId`s in the
/// order they should receive `order_index = 0..N-1` when written
/// into `chunk_orders`.
///
/// - `preset` — ordered list of sort keys. Empty preset returns chunks in `chunk_idx` order (see
///   module docs).
/// - `chunks` — one triple per chunk root, `(root_node_id, ctx, chunk_idx)`. `chunk_idx` is the
///   deterministic tiebreaker.
///
/// Runs in `O(n log n * k)` where `n` is chunk count and `k` is
/// preset length — the key evaluator is called `n * k` times up
/// front, and comparisons then read pre-computed values. Chunk
/// counts in this crate are O(hundreds); this is not a hot path.
pub fn sort_chunks(preset: &[SortKey], chunks: &[(NodeId, EvalContext, i64)]) -> Vec<NodeId> {
    // Fast path: no preset → chunk_idx order (input already in
    // that order per pipeline construction; assert defensively via
    // the tiebreaker so callers can pass an arbitrary shuffle).
    if preset.is_empty() {
        let mut indices: Vec<usize> = (0..chunks.len()).collect();
        indices.sort_by_key(|&i| chunks[i].2);
        return indices.into_iter().map(|i| chunks[i].0).collect();
    }

    // Pre-compute the resolved key values per chunk (one Vec<String>
    // per chunk, one entry per preset key). Cheap on small N; keeps
    // the sort comparator branch-free per (key, direction) tuple.
    let keys_per_chunk: Vec<Vec<String>> = chunks
        .iter()
        .map(|(_, ctx, _)| preset.iter().map(|k| evaluate_sort_key(k, ctx)).collect())
        .collect();

    let mut indices: Vec<usize> = (0..chunks.len()).collect();
    indices.sort_by(|&a, &b| {
        for (pos, key) in preset.iter().enumerate() {
            let va = &keys_per_chunk[a][pos];
            let vb = &keys_per_chunk[b][pos];
            let cmp = match key.direction() {
                Direction::Asc => va.cmp(vb),
                Direction::Desc => vb.cmp(va),
            };
            if cmp != std::cmp::Ordering::Equal {
                return cmp;
            }
        }
        // All configured keys tied → chunk_idx tiebreaker.
        chunks[a].2.cmp(&chunks[b].2)
    });

    indices.into_iter().map(|i| chunks[i].0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AttrRegex, Direction, Occurrence, SortKey, Target};

    fn attrs(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
    }

    fn ctx_in_scope(pairs: &[(&str, &str)]) -> EvalContext {
        EvalContext { in_scope: attrs(pairs), ..Default::default() }
    }

    fn key_asc(attr: &str) -> SortKey {
        SortKey::AttributeRef {
            target: Target::InScope,
            attribute: attr.to_string(),
            mode: Default::default(),
            regex: None,
            direction: Direction::Asc,
        }
    }

    fn key_desc(attr: &str) -> SortKey {
        SortKey::AttributeRef {
            target: Target::InScope,
            attribute: attr.to_string(),
            mode: Default::default(),
            regex: None,
            direction: Direction::Desc,
        }
    }

    #[test]
    fn evaluate_returns_attribute_value() {
        let ctx = ctx_in_scope(&[("n", "42")]);
        assert_eq!(evaluate_sort_key(&key_asc("n"), &ctx), "42");
    }

    #[test]
    fn evaluate_missing_attribute_is_empty_string() {
        let ctx = ctx_in_scope(&[("n", "42")]);
        assert_eq!(evaluate_sort_key(&key_asc("missing"), &ctx), "");
    }

    #[test]
    fn evaluate_element_text_reads_in_scope_text() {
        // ElementText/InScope resolves to the in-scope node's text
        // run — the same path the label generator uses.
        let ctx = EvalContext {
            in_scope_text: Some("The Preamble".into()),
            ..Default::default()
        };
        let key = SortKey::ElementText {
            target: Target::InScope,
            regex: None,
            direction: Direction::Asc,
        };
        assert_eq!(evaluate_sort_key(&key, &ctx), "The Preamble");
    }

    #[test]
    fn evaluate_element_text_reads_descendant_text() {
        // ElementByOccurrence pulls text out of the descendant list.
        let mut descendants = std::collections::HashMap::new();
        descendants.insert("title".to_string(), vec![attrs(&[])]);
        let mut descendant_text = std::collections::HashMap::new();
        descendant_text.insert("title".to_string(), vec!["Chapter 1".to_string()]);
        let ctx = EvalContext { descendants, descendant_text, ..Default::default() };
        let key = SortKey::ElementText {
            target: Target::ElementByOccurrence { name: "title".into(), occurrence: Occurrence::First },
            regex: None,
            direction: Direction::Asc,
        };
        assert_eq!(evaluate_sort_key(&key, &ctx), "Chapter 1");
    }

    #[test]
    fn evaluate_attribute_ref_applies_sub_regex() {
        // AttributeRef with a Sub regex strips leading zeros — same
        // primitive the label generator uses for natural-sort keys.
        let ctx = ctx_in_scope(&[("n", "007")]);
        let key = SortKey::AttributeRef {
            target: Target::InScope,
            attribute: "n".into(),
            mode: Default::default(),
            regex: Some(AttrRegex::Sub { pattern: "^0+".into(), replacement: String::new() }),
            direction: Direction::Asc,
        };
        assert_eq!(evaluate_sort_key(&key, &ctx), "7");
    }

    #[test]
    fn empty_preset_returns_chunk_idx_order() {
        // Deliberately pass chunks out of chunk_idx order to prove
        // the fast path actually sorts on the tiebreaker.
        let chunks = vec![
            (NodeId(30), ctx_in_scope(&[]), 2),
            (NodeId(10), ctx_in_scope(&[]), 0),
            (NodeId(20), ctx_in_scope(&[]), 1),
        ];
        let out = sort_chunks(&[], &chunks);
        assert_eq!(
            out,
            vec![NodeId(10), NodeId(20), NodeId(30)],
            "empty preset must return chunk_idx order"
        );
    }

    #[test]
    fn single_key_asc() {
        let chunks = vec![
            (NodeId(1), ctx_in_scope(&[("n", "b")]), 0),
            (NodeId(2), ctx_in_scope(&[("n", "a")]), 1),
            (NodeId(3), ctx_in_scope(&[("n", "c")]), 2),
        ];
        let out = sort_chunks(&[key_asc("n")], &chunks);
        assert_eq!(out, vec![NodeId(2), NodeId(1), NodeId(3)]);
    }

    #[test]
    fn single_key_desc() {
        let chunks = vec![
            (NodeId(1), ctx_in_scope(&[("n", "b")]), 0),
            (NodeId(2), ctx_in_scope(&[("n", "a")]), 1),
            (NodeId(3), ctx_in_scope(&[("n", "c")]), 2),
        ];
        let out = sort_chunks(&[key_desc("n")], &chunks);
        assert_eq!(out, vec![NodeId(3), NodeId(1), NodeId(2)]);
    }

    #[test]
    fn multi_key_second_key_breaks_first_key_tie() {
        // All chunks share `type=lit`; secondary key `n` breaks the
        // tie. Third chunk lacks `n` and sorts first under Asc.
        let chunks = vec![
            (NodeId(1), ctx_in_scope(&[("type", "lit"), ("n", "b")]), 0),
            (NodeId(2), ctx_in_scope(&[("type", "lit"), ("n", "a")]), 1),
            (NodeId(3), ctx_in_scope(&[("type", "lit")]), 2),
        ];
        let out = sort_chunks(&[key_asc("type"), key_asc("n")], &chunks);
        assert_eq!(out, vec![NodeId(3), NodeId(2), NodeId(1)]);
    }

    #[test]
    fn all_keys_tied_falls_back_to_chunk_idx() {
        // No keys distinguish these chunks; chunk_idx is the
        // deterministic tiebreaker.
        let chunks = vec![
            (NodeId(1), ctx_in_scope(&[("n", "same")]), 5),
            (NodeId(2), ctx_in_scope(&[("n", "same")]), 3),
            (NodeId(3), ctx_in_scope(&[("n", "same")]), 4),
        ];
        let out = sort_chunks(&[key_asc("n")], &chunks);
        assert_eq!(
            out,
            vec![NodeId(2), NodeId(3), NodeId(1)],
            "all-keys-tied must fall back to chunk_idx"
        );
    }

    #[test]
    fn missing_attribute_sorts_first_under_asc() {
        let chunks = vec![
            (NodeId(1), ctx_in_scope(&[("n", "b")]), 0),
            (NodeId(2), ctx_in_scope(&[]), 1),
            (NodeId(3), ctx_in_scope(&[("n", "a")]), 2),
        ];
        let out = sort_chunks(&[key_asc("n")], &chunks);
        // "" < "a" < "b" lexicographically
        assert_eq!(out, vec![NodeId(2), NodeId(3), NodeId(1)]);
    }

    #[test]
    fn missing_attribute_sorts_last_under_desc() {
        let chunks = vec![
            (NodeId(1), ctx_in_scope(&[("n", "b")]), 0),
            (NodeId(2), ctx_in_scope(&[]), 1),
            (NodeId(3), ctx_in_scope(&[("n", "a")]), 2),
        ];
        let out = sort_chunks(&[key_desc("n")], &chunks);
        assert_eq!(out, vec![NodeId(1), NodeId(3), NodeId(2)]);
    }
}
