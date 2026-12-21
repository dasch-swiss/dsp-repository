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

pub use datei_core::ir::view_spec::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;
use super::types::{SourceFileId, ViewId};
use super::view_config::{self, ViewConfigKey};
use super::view_edited_styles;
use super::view_files::{self, ViewFileKind};
use crate::config::{
    BehaviourConfig, ChoiceConfig, ChoiceDisplay, ElementConfig, FileSplitConfig, GranularityConfig, LabelGenerator,
};
use crate::files::LogicalPath;
use crate::processing::selector_match::parse as parse_selector;

// ---------------------------------------------------------------
// Materialise one view
// ---------------------------------------------------------------

/// Build a [`ViewSpec`] for `view_id` by joining `views`,
/// `view_files`, `source_files`, and `view_config`.
///
/// Returns `IrError::NotFound` if the view does not exist.
pub fn materialize(conn: &Connection, view_id: ViewId) -> Result<ViewSpec, IrError> {
    // ----- views row -----
    let (name, label) = conn
        .query_row("SELECT name, label FROM views WHERE id = ?1", params![view_id.0], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?
        .ok_or_else(|| IrError::not_found(format!("view {}", view_id.0)))?;

    // ----- file bindings, partitioned by kind, sorted by sort_index -----
    let bindings = view_files::list_bindings(conn, view_id)?;
    let mut tei_files = Vec::new();
    let mut odd_files = Vec::new();
    let mut css_files = Vec::new();
    for b in bindings {
        let r = load_source_file(conn, b.source_file_id)?;
        match b.kind {
            ViewFileKind::Tei => tei_files.push(r),
            ViewFileKind::Odd => odd_files.push(r),
            ViewFileKind::Css => css_files.push(r),
        }
    }

    // ----- CSS selection -----
    let css = CssSelection {
        base_stylesheet: read_string_opt(conn, view_id, &ViewConfigKey::CssBaseStylesheet)?,
    };

    // ----- Granularity (view-wide) -----
    let granularity = materialize_granularity(conn, view_id)?;

    // ----- Per-file split overrides -----
    let split_configs = materialize_split_configs(conn, view_id)?;

    // ----- Behaviours -----
    let behaviours = materialize_behaviours(conn, view_id)?;

    // ----- Choice -----
    let choice = materialize_choice(conn, view_id)?;

    // ----- Per-element overrides -----
    let elements = materialize_elements(conn, view_id)?;

    // ----- View-level (label generator, chunk sort preset, variants, file sorting) -----
    let label_generator = view_config::get::<LabelGenerator>(conn, view_id, &ViewConfigKey::ViewLabelGenerator)?
        .filter(|lg| !lg.parts.is_empty());
    let chunk_sort_preset =
        view_config::get::<crate::config::ChunkSortPreset>(conn, view_id, &ViewConfigKey::ViewChunkSortPreset)?
            .unwrap_or_default();
    // ----- Value-variants -----
    // Walk every `kind='value'` row and materialise a
    // `(ParsedSelector, LabelGenerator, order_idx)` triple. Rows whose
    // selector fails to parse (schema-corrupt or hand-edited DB) are
    // logged and skipped — the render path treats them as non-matches
    // so a broken row cannot inject a label.
    let value_variants = materialize_value_variants(conn, view_id)?;

    Ok(ViewSpec {
        view_id,
        name,
        label,
        // `display_order` is not part of the schema; fixed at 0.
        display_order: 0,
        tei_files,
        odd_files,
        css_files,
        css,
        granularity,
        split_configs,
        behaviours,
        choice,
        elements,
        label_generator,
        chunk_sort_preset,
        value_variants,
    })
}

/// Materialise every `kind='value'` row in `view_edited_styles` for
/// this view into a `Vec<ValueVariant>`.
///
/// **Render-only fetch.** This is the ONLY value the render path
/// needs out of the view materializer, and it reads a single source —
/// `view_edited_styles` — with none of the joins only the full materializer needs (`views`,
/// `view_files`, `view_config` are untouched). It is `pub` so the
/// render path in `src/viewer/` can fetch value-variants over a bare
/// `&Connection` without invoking the full [`materialize`], which
/// pulls in more surfaces than rendering reads. [`materialize`] calls
/// this internally to populate `ViewSpec::value_variants`.
///
/// The list is returned in `(element, order_idx, id)` order per the
/// underlying `list_for_view` contract, but callers should treat
/// order as insignificant — matching is by selector and the tiebreak
/// is by `order_idx` alone.
///
/// Rows whose `selector` fails to parse are dropped with a
/// `tracing::warn!` note. Rows missing `label_generator` (invariant
/// violation) are dropped silently — the DB CHECK constraint keeps
/// this from happening in normal writes.
pub fn materialize_value_variants(
    conn: &Connection,
    view_id: ViewId,
) -> Result<Vec<super::view_spec::ValueVariant>, IrError> {
    let rows = view_edited_styles::list_for_view(conn, view_id)?;
    let mut out: Vec<ValueVariant> = Vec::new();
    for row in rows {
        // v16: any row with a label_generator injects a label; rows
        // without one are styling-only and skipped here.
        let Some(lg) = row.label_generator else {
            continue;
        };
        match parse_selector(&row.selector) {
            Ok(sel) => out.push(ValueVariant { selector: sel, label_generator: lg, order_idx: row.order_idx }),
            Err(e) => {
                tracing::warn!(
                    view_id = view_id.0,
                    element = %row.element,
                    selector = %row.selector,
                    error = %e,
                    "value-variant selector failed to parse; skipping"
                );
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------
// Helpers (private)
// ---------------------------------------------------------------

/// Read one `source_files` row by id.
fn load_source_file(conn: &Connection, sf_id: SourceFileId) -> Result<SourceFileRef, IrError> {
    let (original_path, content_hash) = conn
        .query_row(
            "SELECT original_path, content_hash FROM source_files WHERE id = ?1",
            params![sf_id.0],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()?
        .ok_or_else(|| IrError::not_found(format!("source_file {}", sf_id.0)))?;

    Ok(SourceFileRef {
        source_file_id: sf_id,
        original_path: LogicalPath::new(&original_path)?,
        content_hash,
    })
}

/// Read a `String`-typed key as `Option<String>`, treating the
/// empty-string default as `None`. Saves repeating the unwrap
/// dance at every call site.
fn read_string_opt(conn: &Connection, view_id: ViewId, key: &ViewConfigKey) -> Result<Option<String>, IrError> {
    let v: Option<String> = view_config::get(conn, view_id, key)?;
    Ok(v.filter(|s| !s.is_empty()))
}

fn materialize_granularity(_conn: &Connection, _view_id: ViewId) -> Result<GranularityConfig, IrError> {
    // Split rules are per-file (`split_config.{sf}.*`, materialized
    // into `ViewSpec::split_configs`). The `ViewSpec::granularity`
    // field is a default-only placeholder; the route builder reads
    // per-file granularity directly via
    // `view_config::resolve_granularity`.
    Ok(GranularityConfig::default())
}

/// Walk every `split_config.{source_file_id}.*` row for this view
/// and rebuild one `FileSplitConfig` per distinct source file. Three
/// field families are accommodated: `mode`, `split_element`,
/// `split_path`.
fn materialize_split_configs(
    conn: &Connection,
    view_id: ViewId,
) -> Result<HashMap<SourceFileId, FileSplitConfig>, IrError> {
    let mut out: HashMap<SourceFileId, FileSplitConfig> = HashMap::new();
    for (key, value) in view_config::read_all(conn, view_id)? {
        match key {
            ViewConfigKey::SplitConfigMode { source_file_id } => {
                let entry = out.entry(source_file_id).or_default();
                entry.mode = parse_granularity_mode(Some(value.as_str()));
            }
            ViewConfigKey::SplitConfigSplitElement { source_file_id } => {
                let entry = out.entry(source_file_id).or_default();
                entry.split_element = Some(value);
            }
            ViewConfigKey::SplitConfigSplitPath { source_file_id } => {
                let path: Vec<crate::config::SplitSegment> = serde_json::from_str(&value)
                    .map_err(|_| IrError::InvalidConfig(format!("split_path: {value:?}")))?;
                let entry = out.entry(source_file_id).or_default();
                entry.split_path = Some(path);
            }
            _ => {}
        }
    }
    Ok(out)
}

fn materialize_behaviours(conn: &Connection, view_id: ViewId) -> Result<HashMap<String, BehaviourConfig>, IrError> {
    let mut out: HashMap<String, BehaviourConfig> = HashMap::new();
    for (key, value) in view_config::read_all(conn, view_id)? {
        if let ViewConfigKey::BehaviourField { element, field } = key {
            let entry = out
                .entry(element.clone())
                .or_insert_with(|| BehaviourConfig { element: element.clone(), levels: false });
            if field == "levels" {
                entry.levels = value == "true";
            }
            // Unknown behaviour fields are ignored; future fields go
            // here without breaking the materializer.
        }
    }
    Ok(out)
}

fn materialize_choice(conn: &Connection, view_id: ViewId) -> Result<ChoiceConfig, IrError> {
    let mut out = ChoiceConfig::default();
    for (key, value) in view_config::read_all(conn, view_id)? {
        if let ViewConfigKey::ChoiceField { field } = key {
            if field == "default_display" {
                out.default_display = match value.as_str() {
                    "first" => ChoiceDisplay::First,
                    "second" => ChoiceDisplay::Second,
                    _ => ChoiceDisplay::default(),
                };
            }
        }
    }
    Ok(out)
}

fn materialize_elements(conn: &Connection, view_id: ViewId) -> Result<HashMap<String, ElementConfig>, IrError> {
    let mut out: HashMap<String, ElementConfig> = HashMap::new();
    for (key, value) in view_config::read_all(conn, view_id)? {
        if let ViewConfigKey::ElementScalar { name, field } = key {
            let entry = out.entry(name).or_default();
            apply_element_scalar(entry, &field, &value)?;
        }
    }
    // `display` is derived from Layer 2 CSS rows (see
    // `view_edited_styles::element_is_hidden`), NOT from a
    // `view_config` scalar. Walk every distinct element that has
    // rows in `view_edited_styles` and check whether the element
    // as a whole is hidden. Elements without rows keep the default
    // (`display: true`) — no HashMap entry required.
    let mut seen_elements: std::collections::HashSet<String> = std::collections::HashSet::new();
    for row in crate::ir::view_edited_styles::list_for_view(conn, view_id)? {
        if !seen_elements.insert(row.element.clone()) {
            continue;
        }
        if crate::ir::view_edited_styles::element_is_hidden(conn, view_id, &row.element)? {
            let entry = out.entry(row.element).or_default();
            entry.display = false;
        }
    }
    Ok(out)
}
