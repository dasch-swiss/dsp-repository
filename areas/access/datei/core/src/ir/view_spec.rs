//! `ViewSpec` materializer — runtime view of a single view, built
//! from `views` + `view_files` + `view_config`.
//!
//! The pipeline calls [`materialize`] for a given `view_id` and
//! consumes the typed `ViewSpec` that comes back.
//!
//! # Design notes
//!
//! - **No XML, no disk I/O** beyond the DB read. `materialize` returns each bound file's logical
//!   path from `source_files.original_path`; reading the file is the caller's, through
//!   [`crate::files::ProjectFiles`]. Cheap to call.
//! - **Default-on-absent.** Reads use [`super::view_config::get`] throughout, mapping `None` to the
//!   type's default per the "default = absent" storage convention. This keeps the materializer
//!   trivial and the DB rows minimal.
//! - **Unknown `view_config` rows are skipped.** [`super::view_config::read_all`] does the
//!   log-and-skip dance; this module re-uses `get<T>` for each known key, so unknown rows are
//!   simply ignored.
//! - **Runtime types reused from `crate::config`.** The runtime types (`GranularityConfig`,
//!   `FileSplitConfig`, `BehaviourConfig`, `ChoiceConfig`, `ElementConfig`, `LabelGenerator`) are
//!   wired in place from `crate::config`.

use std::collections::HashMap;

use super::error::CoreError;
use super::types::{SourceFileId, ViewId};
use crate::config::{
    BehaviourConfig, ChoiceConfig, ElementConfig, FileSplitConfig, GranularityConfig, GranularityMode, LabelGenerator,
};
use crate::files::LogicalPath;
use crate::processing::selector_match::ParsedSelector;

/// One source-file reference inside a [`ViewSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFileRef {
    pub source_file_id: SourceFileId,
    /// The row's `original_path`: the file's logical path, relative to
    /// the edition's root.
    pub original_path: LogicalPath,
    pub content_hash: Option<String>,
}

/// Per-view CSS selection — the subset of view-level CSS configuration
/// that the pipeline consumes.
///
/// The materializer's job is to produce a flat runtime view; callers
/// expect plain strings, not `Option<BaseStylesheet>`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CssSelection {
    /// Name of the project-level base stylesheet to inherit, or
    /// `None` if no base stylesheet is selected.
    pub base_stylesheet: Option<String>,
}

/// The runtime materialisation of one view.
///
/// Built by [`materialize`] from a single `view_id`. All optional
/// fields default-on-absent: a fresh view (no `view_config` rows,
/// no `view_files` rows) materialises to a `ViewSpec` whose
/// collections are empty and whose scalar fields hold their type's
/// default.
#[derive(Debug, Clone)]
pub struct ViewSpec {
    pub view_id: ViewId,
    pub name: String,
    pub label: String,
    pub display_order: i32,
    pub tei_files: Vec<SourceFileRef>,
    pub odd_files: Vec<SourceFileRef>,
    pub css_files: Vec<SourceFileRef>,
    pub css: CssSelection,
    pub granularity: GranularityConfig,
    /// Per-file split overrides, keyed by numeric `SourceFileId`
    /// (matches the `split_config.{source_file_id}.*` key family).
    pub split_configs: HashMap<SourceFileId, FileSplitConfig>,
    /// Per-element behaviour overrides, keyed by element name
    /// (matches the `behaviours.{element}.*` key family).
    ///
    /// The current schema stores one boolean field per behaviour
    /// (`levels`); future fields go into the same map without a
    /// breaking change.
    pub behaviours: HashMap<String, BehaviourConfig>,
    pub choice: ChoiceConfig,
    /// Per-element configuration (display, list_style, divider,
    /// whitespace, disabled_styles, …), keyed by element name.
    pub elements: HashMap<String, ElementConfig>,
    pub label_generator: Option<LabelGenerator>,
    /// Sort preset — Layer A (chunk preset). Read
    /// only by `pipeline::repopulate_layer_b` to populate
    /// `chunk_orders`; NEVER read at render, query, menu,
    /// paginator, or cross-view time
    /// (see `datei-store-build`'s `tests/preset_no_read_at_render.rs`).
    ///
    /// Empty preset (`keys.is_empty()`) means "no preset authored";
    /// repopulation falls back to `route_map.chunk_idx` order.
    pub chunk_sort_preset: crate::config::ChunkSortPreset,
    /// Value-variant cards — one entry per `kind='value'` row in
    /// `view_edited_styles` for this view. Each entry carries the
    /// parsed selector, the label generator, and the raw `order_idx`
    /// used for the tiebreak (highest wins among matches on the same
    /// node).
    ///
    /// Rows whose selector fails to parse are logged and skipped;
    /// they can never fire a `LabelInsert`. Rows without a
    /// `label_generator` (a CHECK-constraint violation would be
    /// required to reach here) are also skipped.
    pub value_variants: Vec<ValueVariant>,
}

/// One value-variant entry inside a [`ViewSpec`].
///
/// The runtime shape used by the render path: parsed selector + label
/// generator + tiebreak key. Callers match `selector` against a
/// `NodeFacts` value and, when multiple entries match the same node,
/// pick the one with the highest `order_idx`.
#[derive(Debug, Clone)]
pub struct ValueVariant {
    /// Parsed value-variant selector (bounded subset).
    pub selector: ParsedSelector,
    /// Label generator to evaluate when the selector matches.
    pub label_generator: LabelGenerator,
    /// Tiebreak key. Copied verbatim from `view_edited_styles.order_idx`.
    pub order_idx: i64,
}

pub fn parse_granularity_mode(s: Option<&str>) -> GranularityMode {
    match s {
        Some("per_element") => GranularityMode::PerElement,
        // Default (and any unknown value) maps to PerFile.
        _ => GranularityMode::PerFile,
    }
}

/// Apply one `elements.{name}.{field}` row to an `ElementConfig`.
///
/// Unknown fields are ignored (forward-compat with newer binaries).
/// Scalar parse failures surface as `CoreError::InvalidConfig` so the
/// caller can log the offending row and fall back to defaults
/// project-wide — but in practice the writer is our own typed
/// setter, so the failure mode is "DB hand-edited".
pub fn apply_element_scalar(out: &mut ElementConfig, field: &str, value: &str) -> Result<(), CoreError> {
    // `display` is derived from Layer 2 CSS rows via
    // `view_edited_styles::element_is_hidden`, not read from
    // `view_config`.
    //
    // Unknown fields (list_style, divider, …) are intentionally skipped
    // here: they surface via the same `ElementScalar { field }` shape.
    if field == "component" {
        out.component = if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        };
    } else if field == super::view_config::ELEMENT_IIIF_IMAGE_FIELD {
        out.iiif_image = Some(
            crate::processing::dt_value::IiifImageSpec::parse(value)
                .map_err(|e| CoreError::InvalidConfig(format!("elements.*.{field}: {e}")))?,
        );
    }
    Ok(())
}
