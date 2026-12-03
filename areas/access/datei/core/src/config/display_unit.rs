//! Display unit - the conversion/processing pipeline target derived from a view.
//!
//! A display unit is the runtime concept that the conversion pipeline operates on.
//! It is constructed from an IR `ViewSpec` via [`DisplayUnit::from_view_spec`].
//!
//! There is a 1:1 relationship between a view and its display unit. The view's
//! configuration lives in the IR (`views` + `view_files` + `view_config`); the
//! display unit is the in-memory shape the pipeline consumes.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{BehaviourConfig, ChoiceConfig, ElementConfig, GranularityConfig, GranularityMode};
use crate::files::LogicalPath;

// =============================================================================
// Display Unit Configuration
// =============================================================================

/// Display-unit configuration - the slice of view configuration that controls
/// the conversion pipeline. Mirrored into the IR `view_config` table.
///
/// CSS/styling concerns (`base_stylesheet`) live on
/// the view itself, not here. Display-unit configuration is strictly about
/// content shaping: granularity, split rules, behaviours, and per-element
/// rendering rules.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct DisplayUnitConfig {
    /// Display granularity configuration (how to split TEI documents)
    #[serde(default)]
    pub granularity: GranularityConfig,

    /// Behaviour configuration overrides
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub behaviours: HashMap<String, BehaviourConfig>,

    /// TEI choice element configuration
    #[serde(default)]
    pub choice: ChoiceConfig,

    /// Per-element configuration (element name -> config)
    /// Only stores non-default values
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub elements: HashMap<String, ElementConfig>,
}

/// Helper methods for working with display-unit configuration
impl DisplayUnitConfig {
    /// Get the element configuration for a specific element
    pub fn get_element_config(&self, element_name: &str) -> ElementConfig {
        self.elements.get(element_name).cloned().unwrap_or_default()
    }

    /// Get the conversion method override for an element (if any)
    pub fn get_conversion_override(&self, element_name: &str) -> Option<&str> {
        self.elements.get(element_name).and_then(|c| c.component.as_deref())
    }

    /// Check if an element should be displayed
    pub fn is_element_visible(&self, element_name: &str) -> bool {
        self.elements.get(element_name).map(|c| c.display).unwrap_or(true)
    }

    /// Check if global splitting is enabled
    pub fn is_splitting_enabled(&self) -> bool {
        self.granularity.mode == GranularityMode::PerElement && self.granularity.split_element.is_some()
    }
}

// =============================================================================
// Runtime DisplayUnit (constructed from a ViewSpec)
// =============================================================================

/// A runtime display unit - the input to the conversion pipeline.
///
/// Derived from an IR `ViewSpec` via [`DisplayUnit::from_view_spec`]. The IR
/// owns the configuration; the display unit is the materialised shape the
/// pipeline operates on.
#[derive(Debug, Clone)]
pub struct DisplayUnit {
    /// View identifier this display unit was derived from
    pub view_id: String,
    /// Display-unit configuration (cloned from the view)
    pub config: DisplayUnitConfig,
    /// Base stylesheet selection inherited from the view (`dasch` or `extracted`).
    /// `None` means the view did not write an explicit value; callers should
    /// fall back to a heuristic (typically: `extracted` if ODD/CSS files are
    /// present, else `dasch`).
    pub base_stylesheet: Option<crate::config::BaseStylesheet>,
    /// The view's TEI files, by logical path
    pub tei_files: Vec<LogicalPath>,
    /// The view's ODD files, by logical path
    pub odd_files: Vec<LogicalPath>,
    /// The view's CSS files, by logical path
    pub css_files: Vec<LogicalPath>,
}

impl DisplayUnit {
    /// Resolve the effective base stylesheet for this unit.
    ///
    /// Returns the explicit view setting if present, otherwise falls back to
    /// `Extracted` when ODD or CSS files are available, else `Dasch`.
    pub fn effective_base_stylesheet(&self) -> crate::config::BaseStylesheet {
        self.base_stylesheet.unwrap_or({
            if self.odd_files.is_empty() && self.css_files.is_empty() {
                crate::config::BaseStylesheet::Dasch
            } else {
                crate::config::BaseStylesheet::Extracted
            }
        })
    }

    /// Build a runtime `DisplayUnit` from a `ViewSpec` (the IR
    /// materializer's output).
    ///
    /// The source is the IR (`views` + `view_files` + `view_config`).
    /// `view_id` becomes `spec.name`.
    pub fn from_view_spec(spec: &crate::ir::view_spec::ViewSpec) -> DisplayUnit {
        let config = DisplayUnitConfig {
            granularity: spec.granularity.clone(),
            behaviours: spec.behaviours.clone(),
            choice: spec.choice.clone(),
            elements: spec.elements.clone(),
        };
        let base_stylesheet = spec.css.base_stylesheet.as_deref().and_then(|s| match s {
            "dasch" => Some(crate::config::BaseStylesheet::Dasch),
            "extracted" => Some(crate::config::BaseStylesheet::Extracted),
            _ => None,
        });
        DisplayUnit {
            view_id: spec.name.clone(),
            config,
            base_stylesheet,
            tei_files: spec.tei_files.iter().map(|r| r.original_path.clone()).collect(),
            odd_files: spec.odd_files.iter().map(|r| r.original_path.clone()).collect(),
            css_files: spec.css_files.iter().map(|r| r.original_path.clone()).collect(),
        }
    }
}
