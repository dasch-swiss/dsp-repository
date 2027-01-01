//! Spacing overrides: the operator's corrections to the gaps TEI's
//! whitespace model gives (`[[project.whitespace_config.override]]`).
//!
//! An override names elements by a selector (the bounded subset of
//! [`crate::processing::selector_match`]) and either sets the gap before,
//! after or around them to a space or to nothing, or moves the spaces at
//! their edges outside them. A pattern limits a `before` override to
//! elements whose own text matches, and an `after` override to elements
//! followed by text that matches.
//!
//! Load records, per file, the elements an override applies to
//! ([`Marked`]) and then decides each of their gaps once ([`apply`]): the
//! more specific selector wins, and on a tie no space wins. An override
//! decides its gap whatever TEI's model and `xml:space` gave it.
//!
//! Overrides serve the spacing an edition intends, never badly encoded TEI:
//! "Whitespace follows TEI" (`areas/access/datei/CONTEXT.md`).

use regex::Regex;

use super::error::IrError;
use super::types::{Gap, Position, SpacingOverride};
use crate::processing::selector_match::{matches, parse, NodeFacts, ParsedSelector};

/// One override, its selector parsed and its pattern compiled.
#[derive(Debug, Clone)]
struct Entry {
    selector: ParsedSelector,
    specificity: u8,
    at: Option<Position>,
    space: bool,
    pattern: Option<Regex>,
    move_edges_out: bool,
}

/// A project's overrides, compiled.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    entries: Vec<Entry>,
}

/// A decision one override makes for one gap: its selector's specificity
/// and whether the gap holds a space.
pub type Candidate = (u8, bool);

/// The overrides that apply to one element, found when its start tag is
/// read.
#[derive(Debug, Default)]
pub struct Matches {
    /// Decisions for the gap before the element.
    pub before: Vec<Candidate>,
    /// `before` overrides with a pattern, decided on the element's own
    /// text at its end tag.
    pub before_patterned: Vec<usize>,
    /// Decisions for the gap after the element.
    pub after: Vec<Candidate>,
    /// `after` overrides with a pattern, decided on the text that follows.
    pub after_patterned: Vec<usize>,
    /// The specificity of the most specific `move_edges_out` override.
    pub move_edges_out: Option<u8>,
}

impl Matches {
    pub fn add_break_inside_a_word(&mut self) {
        self.before.push(BREAK_INSIDE_A_WORD);
        self.after.push(BREAK_INSIDE_A_WORD);
    }

    fn is_empty(&self) -> bool {
        self.before.is_empty()
            && self.before_patterned.is_empty()
            && self.after.is_empty()
            && self.after_patterned.is_empty()
            && self.move_edges_out.is_none()
    }
}

/// An element an override applies to, as load leaves it.
#[derive(Debug)]
pub struct Marked {
    pub parent_id: i64,
    pub ordinal: i64,
    /// Decisions for the gap before the element, patterns decided.
    pub before: Vec<Candidate>,
    /// Decisions for the gap after the element, patterns not yet decided.
    pub after: Vec<Candidate>,
    pub after_patterned: Vec<usize>,
    /// A `move_edges_out` decision for the gap before the element: the
    /// source had a space at its start edge that load deleted.
    pub moved_start: Option<u8>,
    /// The same for the end edge and the gap after the element.
    pub moved_end: Option<u8>,
}

/// Parse and check `overrides`. An entry sets `at` and `space` together,
/// or `move_edges_out`; a pattern needs `at`.
pub fn compile(overrides: &[SpacingOverride]) -> Result<Overrides, IrError> {
    let mut entries = Vec::with_capacity(overrides.len());
    for (i, o) in overrides.iter().enumerate() {
        let invalid =
            |message: String| IrError::InvalidConfig(format!("whitespace override {i} ({}): {message}", o.selector));
        let selector = parse(&o.selector).map_err(|e| invalid(e.to_string()))?;
        if o.at.is_some() != o.space.is_some() {
            return Err(invalid("`at` and `space` go together".into()));
        }
        if o.at.is_none() && !o.move_edges_out {
            return Err(invalid("needs `at` and `space`, or `move_edges_out`".into()));
        }
        if o.pattern.is_some() && o.at.is_none() {
            return Err(invalid("a `pattern` needs `at`".into()));
        }
        let pattern = o
            .pattern
            .as_deref()
            .map(Regex::new)
            .transpose()
            .map_err(|e| invalid(e.to_string()))?;
        entries.push(Entry {
            specificity: specificity(&selector),
            selector,
            at: o.at,
            space: o.space.unwrap_or(false),
            pattern,
            move_edges_out: o.move_edges_out,
        });
    }
    Ok(Overrides { entries })
}

/// A selector's specificity counts its conditions: the element name 1, an
/// attribute's presence 1 more, an attribute's value 2 more, each marker 1
/// more. 0 is left to [`BREAK_INSIDE_A_WORD`].
fn specificity(selector: &ParsedSelector) -> u8 {
    match selector {
        ParsedSelector::Bare { .. } => 1,
        ParsedSelector::AttrPresent { .. } => 2,
        ParsedSelector::AttrEquals { .. } => 3,
        ParsedSelector::Markers { markers, .. } => u8::try_from(markers.len()).unwrap_or(u8::MAX).saturating_add(1),
    }
}

const BREAK_INSIDE_A_WORD: Candidate = (0, false);

pub fn breaks_inside_a_word(element: &str, attrs: &[(String, String)]) -> bool {
    matches!(element, "pb" | "cb") && attrs.iter().any(|(name, value)| name == "break" && value == "no")
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The overrides that apply to an element with these `facts`; `None`
    /// when none does.
    pub fn matching(&self, facts: &NodeFacts) -> Option<Matches> {
        let mut m = Matches::default();
        for (i, e) in self.entries.iter().enumerate() {
            if !matches(&e.selector, facts) {
                continue;
            }
            if e.move_edges_out {
                m.move_edges_out = m.move_edges_out.max(Some(e.specificity));
            }
            let Some(at) = e.at else { continue };
            let candidate = (e.specificity, e.space);
            if matches!(at, Position::Before | Position::Around) {
                if e.pattern.is_some() {
                    m.before_patterned.push(i);
                } else {
                    m.before.push(candidate);
                }
            }
            if matches!(at, Position::After | Position::Around) {
                if e.pattern.is_some() {
                    m.after_patterned.push(i);
                } else {
                    m.after.push(candidate);
                }
            }
        }
        (!m.is_empty()).then_some(m)
    }

    /// The decisions of the patterned overrides `indices` whose pattern
    /// matches `text`. An empty text matches no pattern.
    pub fn decided(&self, indices: &[usize], text: &str) -> Vec<Candidate> {
        if text.is_empty() {
            return Vec::new();
        }
        indices
            .iter()
            .map(|&i| &self.entries[i])
            .filter(|e| e.pattern.as_ref().is_some_and(|p| p.is_match(text)))
            .map(|e| (e.specificity, e.space))
            .collect()
    }
}

/// The gap an override decides: before the child at `ordinal` of
/// `parent`, or before `parent`'s end tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GapAt {
    Before { parent: i64, ordinal: i64 },
    End { parent: i64 },
}

/// One child row: id, whether it is text, its text.
pub type Child = (i64, bool, Option<String>);

pub fn gap_value(space: bool) -> Gap {
    if space {
        Gap::Space
    } else {
        Gap::None
    }
}

/// The decision for a gap: the most specific candidates decide, and among
/// them no space wins. `None` when there are no candidates.
pub fn resolve(candidates: &[Candidate]) -> Option<bool> {
    let top = candidates.iter().map(|c| c.0).max()?;
    Some(candidates.iter().filter(|c| c.0 == top).all(|c| c.1))
}
