//! Core data structures for TEI processing model

use std::collections::HashMap;

use indexmap::IndexMap;

/// TEI Processing Model extracted from ODD
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessingModel {
    pub ident: String,
    pub source: Option<String>,
    /// Element specifications, ordered for deterministic output
    pub element_specs: IndexMap<String, ElementSpec>,
}

impl ProcessingModel {
    pub fn new(ident: String) -> Self {
        Self { ident, source: None, element_specs: IndexMap::new() }
    }
}

/// Specification for a single TEI element
#[derive(Debug, Clone, PartialEq)]
pub struct ElementSpec {
    pub ident: String,
    pub mode: SpecMode,
    /// Models ordered for first-match-wins evaluation
    pub models: Vec<Model>,
}

/// Mode for element specification (how it modifies parent ODD)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpecMode {
    Add,
    #[default]
    Change,
    Delete,
    Replace,
}

impl SpecMode {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "add" => Self::Add,
            "change" => Self::Change,
            "delete" => Self::Delete,
            "replace" => Self::Replace,
            _ => Self::Change,
        }
    }
}

/// ODD behaviour attribute values (TEI P5 Processing Model).
///
/// Behaviours are parsed from ODD files and preserved as
/// `data-behaviour` attributes in the HTML output. They are NOT
/// used for element mapping - all elements render to `tei-{name}`
/// custom elements regardless of behaviour.
///
/// Behaviours serve as:
/// 1. Hints for styling (which elements a configuration may want to style)
/// 2. CSS selector targets: `[data-behaviour="heading"]`
/// 3. Documentation of ODD author intent
///
/// The only behaviour with special handling is `Omit`, which suppresses
/// the element from output entirely.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Behaviour {
    #[default]
    Inline,
    Block,
    Heading,
    Paragraph,
    Note,
    Link,
    Omit,
    Alternate,
    /// Unknown behaviour - render as inline, report as warning
    Unknown,
}

impl Behaviour {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "inline" => Self::Inline,
            "block" => Self::Block,
            "heading" => Self::Heading,
            "paragraph" => Self::Paragraph,
            "note" => Self::Note,
            "link" => Self::Link,
            "omit" => Self::Omit,
            "alternate" => Self::Alternate,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Inline => "inline",
            Self::Block => "block",
            Self::Heading => "heading",
            Self::Paragraph => "paragraph",
            Self::Note => "note",
            Self::Link => "link",
            Self::Omit => "omit",
            Self::Alternate => "alternate",
            Self::Unknown => "unknown",
        }
    }
}

/// A single model within an elementSpec
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub behaviour: Behaviour,
    pub predicate: Option<String>,
    pub output: Option<String>,
    pub css_class: Option<String>,
    pub output_renditions: Vec<OutputRendition>,
    pub params: HashMap<String, String>,
    /// TEI Publisher template - report-only, not processed
    pub pb_template: Option<String>,
    /// useSourceRendition - report-only, not processed
    pub use_source_rendition: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            behaviour: Behaviour::Inline,
            predicate: None,
            output: None,
            css_class: None,
            output_renditions: Vec::new(),
            params: HashMap::new(),
            pb_template: None,
            use_source_rendition: false,
        }
    }
}

/// CSS output rendition with optional scope
#[derive(Debug, Clone, PartialEq)]
pub struct OutputRendition {
    pub css: String,
    pub scope: Option<RenditionScope>,
}

/// Scope for CSS rendition (pseudo-elements)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenditionScope {
    Before,
    After,
    FirstLine,
    FirstLetter,
}

impl RenditionScope {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "before" => Some(Self::Before),
            "after" => Some(Self::After),
            "first-line" => Some(Self::FirstLine),
            "first-letter" => Some(Self::FirstLetter),
            _ => None,
        }
    }

    pub fn as_css_pseudo(&self) -> &'static str {
        match self {
            Self::Before => "::before",
            Self::After => "::after",
            Self::FirstLine => "::first-line",
            Self::FirstLetter => "::first-letter",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn behaviour_from_str() {
        assert_eq!(Behaviour::from_str("inline"), Behaviour::Inline);
        assert_eq!(Behaviour::from_str("block"), Behaviour::Block);
        assert_eq!(Behaviour::from_str("omit"), Behaviour::Omit);
        assert_eq!(Behaviour::from_str("unknown-value"), Behaviour::Unknown);
    }

    #[test]
    fn spec_mode_from_str() {
        assert_eq!(SpecMode::from_str("add"), SpecMode::Add);
        assert_eq!(SpecMode::from_str("change"), SpecMode::Change);
        assert_eq!(SpecMode::from_str("delete"), SpecMode::Delete);
        assert_eq!(SpecMode::from_str("replace"), SpecMode::Replace);
        assert_eq!(SpecMode::from_str("invalid"), SpecMode::Change);
    }
}
