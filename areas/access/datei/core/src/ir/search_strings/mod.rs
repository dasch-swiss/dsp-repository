//! The search-string engine: turns a view's IR into search strings.
//!
//! Read-only on the IR. Every element behaviour comes from the
//! [`SearchProfile`](super::search_profile::SearchProfile); the engine
//! knows no element of it (enforced by
//! `tests/search_strings_no_element_names.rs`). The semantics are in
//! `docs/src/datei/search-index.md`.
//!
//! - `ancestors` — the interned ancestor sets of text nodes.
//! - `chars` — character classes and the tokenizer (one per token sequence).
//! - `fold` — a plain text folded into tokens as the search folds a query.
//! - `forms` — the diplomatic, normalized and case-kept normalized forms of a token.
//! - `readings` — enumeration of the readings of a segment under the cap.
//! - `walk` — the IR walk behind [`for_each_search_string`].
//! - `windows` — the window sets of a `file_driven` view's text.

pub mod ancestors;
pub mod chars;
pub mod fold;
pub mod forms;
pub mod readings;

pub use ancestors::AncestorSets;
pub use chars::{tokenize, tokenize_normalized, CharClass, CharClasses, Flat, Target};
pub use fold::TextFolder;
pub use forms::{diplomatic, normalized, normalized_case_kept, Substitutions};

use super::types::{NodeId, SourceFileId, ViewId};

/// The most search strings one segment produces.
pub const READINGS_CAP: usize = 16;

/// A source-text range of one text node, in Unicode scalar values of its
/// stored `text_value`, with the node's `doc_order` and interned ancestor
/// set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub text_node_id: NodeId,
    pub doc_order: i64,
    pub char_start: u32,
    pub char_end: u32,
    pub ancestor_set_id: u32,
}

/// One token of a search string. In the source sequence `case_form` holds
/// the source characters; in the normalized sequence it holds the characters
/// of the normalized form before folding (an attribute's value where a
/// profile rule gives one), and the spans are the source text they stand for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// The source characters, case preserved, stripped characters removed.
    pub case_form: String,
    pub diplomatic: String,
    pub normalized: String,
    /// One span per text-node fragment, in source order.
    pub spans: Vec<Span>,
}

/// Which reading of a variant point a search string took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadingLabel {
    /// The reading element (a `variants` child), or the `optional` element.
    pub element: String,
    pub role: ReadingRole,
    /// The reading element's `@wit`, verbatim.
    pub wit: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingRole {
    /// A child of a `variants` element.
    Reading,
    /// An `optional` element's content is present.
    Present,
    /// An `optional` element's content is absent.
    Absent,
}

/// One search string: one reading of one segment.
#[derive(Debug, Clone, Copy)]
pub struct SearchString<'a> {
    pub view_id: ViewId,
    pub source_file_id: SourceFileId,
    /// Dense per view in emission order (per file in
    /// [`for_each_search_string_in_file`]); shared by a segment's strings.
    pub segment_seq: u32,
    /// The `route_map` chunk index; 0 for a view that is one whole unit;
    /// for a `file_driven` view, the id of the set of windows the string's
    /// first character lies in, in the [`WindowSets`] of the walk.
    pub unit: i64,
    /// The unit of the string's last character: `unit`, unless the
    /// string's last token crosses into the next unit.
    pub last_unit: i64,
    /// The innermost enclosing segment element; `None` for loose text.
    pub anchor_node_id: Option<NodeId>,
    /// The `doc_order` of the first and the last text node of the
    /// tokens' spans.
    pub doc_first: i64,
    pub doc_last: i64,
    /// Position among the segment's strings.
    pub reading_index: u32,
    /// The readings taken at the reachable variant points, in document order.
    pub readings: &'a [ReadingLabel],
    /// The source sequence: the content of every element, as written.
    pub tokens: &'a [Token],
    /// The normalized sequence: `tokens`, except that an element whose
    /// profile rule has `normalized_from` contributes that attribute's value
    /// instead of its content. Equal to `tokens` when no such element is in
    /// the reading.
    pub norm_tokens: &'a [Token],
    /// All combinations of the segment, saturating.
    pub combinations: u64,
    /// The segment has more combinations than strings.
    pub capped: bool,
}
