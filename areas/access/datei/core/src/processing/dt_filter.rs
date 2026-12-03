//! Row data filters for the DaTEI Table pipeline — structured
//! attribute predicates, SQL-compilable by design, evaluated in memory
//! by the printer's single-scan strategy.
//!
//! A filter is a JSON array of `{attr, op, value?}` records (stored in
//! `dt_rows.filter_json`) narrowing which nodes a row matches after
//! the element-name match. Ops: `eq` (attribute equals `value`),
//! `present`, `absent`, and `matches` (`value` is a `regex`-crate
//! pattern run as an **unanchored search** — anchor explicitly with
//! `^`/`$`; case-sensitive; the project-wide regex primitive, see
//! `crate::config`'s [`AttrRegex`](crate::config::AttrRegex) docs).
//!
//! This is the DaTEI-Table-local sibling of the slot picker's
//! attribute-filter evaluation (duplication over coupling — each
//! consumer owns its copy). One deliberate difference: **`xml:id` is
//! matchable here.** Load stores `xml:id` on the `nodes` row, never
//! in the `attributes` table, so [`DtNodeFacts`] carries it as its own
//! field and the lookup special-cases the name.
//!
//! Validation is eager (save time, per-predicate indexed errors);
//! evaluation compiles each `matches` pattern once per row per render
//! via [`CompiledFilter`]. A definition whose pattern no longer
//! compiles at render (possible via config restore) yields a
//! [`compile`] error the printer treats as "row matches nothing" —
//! errors never surface to the reader.
//!
//! Phase-2 standing: `pub` in the lib and exercised by
//! `tests/dt_filter_eval.rs`; the production caller is the printer
//! (next phase).

use std::collections::HashMap;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// One filter predicate record, as stored in `dt_rows.filter_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DtFilterPredicate {
    pub attr: String,
    pub op: DtFilterOp,
    /// Present iff `op` is `Eq` or `Matches`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// Filter operator. `Eq`/`Present`/`Absent` mirror the slot picker's
/// record shape; `Matches` is the DaTEI-Table extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DtFilterOp {
    Eq,
    Present,
    Absent,
    Matches,
}

/// One save-time validation finding, addressed by predicate index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtFilterError {
    /// 0-based index into the predicate array.
    pub predicate_index: usize,
    pub message: String,
}

/// The attribute facts of one candidate node, as the printer assembles
/// them. `xml_id` is separate because load never writes an
/// `attributes` row for `xml:id` — predicates naming `xml:id` read it
/// from here.
#[derive(Debug, Clone, Copy)]
pub struct DtNodeFacts<'a> {
    pub xml_id: Option<&'a str>,
    pub attrs: &'a HashMap<String, String>,
}

impl DtNodeFacts<'_> {
    fn lookup(&self, attr: &str) -> Option<&str> {
        if attr == "xml:id" {
            self.xml_id
        } else {
            self.attrs.get(attr).map(String::as_str)
        }
    }
}

/// Parse a `dt_rows.filter_json` blob. `None`/empty input means "no
/// filter" and is handled by the caller; this parses a present blob.
pub fn parse_filter_json(json: &str) -> Result<Vec<DtFilterPredicate>, String> {
    serde_json::from_str(json).map_err(|e| e.to_string())
}

/// Save-time validation: every finding, addressed by predicate index.
/// `Eq`/`Matches` require a `value` (and `Matches` requires it to
/// compile); `Present`/`Absent` must not carry one; `attr` must be
/// non-empty.
pub fn validate_filter(predicates: &[DtFilterPredicate]) -> Vec<DtFilterError> {
    let mut errors = Vec::new();
    for (i, p) in predicates.iter().enumerate() {
        let mut push = |message: String| errors.push(DtFilterError { predicate_index: i, message });
        if p.attr.is_empty() {
            push("attribute name must not be empty".into());
        }
        match p.op {
            DtFilterOp::Eq => {
                if p.value.is_none() {
                    push("op `eq` requires a value".into());
                }
            }
            DtFilterOp::Matches => match &p.value {
                None => push("op `matches` requires a pattern".into()),
                Some(pattern) => {
                    if let Err(e) = Regex::new(pattern) {
                        push(format!("invalid pattern: {e}"));
                    }
                }
            },
            DtFilterOp::Present | DtFilterOp::Absent => {
                if p.value.is_some() {
                    push("op takes no value".into());
                }
            }
        }
    }
    errors
}

/// A filter with its `matches` patterns compiled once (per row per
/// render, not per node).
#[derive(Debug)]
pub struct CompiledFilter {
    predicates: Vec<(DtFilterPredicate, Option<Regex>)>,
}

/// Compile a filter for evaluation. Fails on the first predicate whose
/// pattern does not compile (reachable at render only via a restored
/// definition that bypassed save validation) — the printer treats a
/// failed compile as "row matches nothing".
pub fn compile(predicates: &[DtFilterPredicate]) -> Result<CompiledFilter, DtFilterError> {
    let mut compiled = Vec::with_capacity(predicates.len());
    for (i, p) in predicates.iter().enumerate() {
        let regex = match (p.op, &p.value) {
            (DtFilterOp::Matches, Some(pattern)) => Some(
                Regex::new(pattern)
                    .map_err(|e| DtFilterError { predicate_index: i, message: format!("invalid pattern: {e}") })?,
            ),
            _ => None,
        };
        compiled.push((p.clone(), regex));
    }
    Ok(CompiledFilter { predicates: compiled })
}

impl CompiledFilter {
    /// `true` iff the node satisfies **all** predicates. An `Eq` or
    /// `Matches` predicate on an absent attribute is false; a
    /// malformed record that slipped past validation (`Eq`/`Matches`
    /// without a value) matches nothing.
    pub fn matches_all(&self, facts: &DtNodeFacts<'_>) -> bool {
        self.predicates.iter().all(|(p, regex)| {
            let actual = facts.lookup(&p.attr);
            match p.op {
                DtFilterOp::Present => actual.is_some(),
                DtFilterOp::Absent => actual.is_none(),
                DtFilterOp::Eq => match (&p.value, actual) {
                    (Some(want), Some(have)) => want == have,
                    _ => false,
                },
                DtFilterOp::Matches => match (regex, actual) {
                    (Some(re), Some(have)) => re.is_match(have),
                    _ => false,
                },
            }
        })
    }
}
