//! Typed accessor over the `view_config` KV bag.
//!
//! # Wire format
//!
//! `view_config` is a per-view KV bag: `(view_id, key, value)` where
//! `key` is a *dotted path* (e.g. `"css.base_stylesheet"`, `"elements.head.display"`,
//! `"behaviours.persName.target_field"`) and `value` is a string. Most
//! values are scalar-per-row (one row per leaf field); these keys are
//! JSON-at-leaf ([`ViewConfigKey::is_json_at_leaf`] is the predicate):
//!
//! - `view.label_generator` → a `LabelGenerator` struct serialised as JSON.
//! - `view.chunk_sort_preset` → a `ChunkSortPreset` serialised as JSON.
//! - `elements.{name}.disabled_styles` → a `Vec<String>` serialised as JSON.
//! - `milestone_prop.{kind}.attrs` → a `Vec<String>` serialised as JSON.
//! - `container.filter_json` → the attribute-predicate array as JSON.
//! - `search.segment_elements` → a `Vec<String>` serialised as JSON.
//! - `search.result_sets` → the list of result sets as JSON.
//! - `search.unit_listing` → the unit listing's settings as JSON.
//! - `search.scoped_filters` → the dimension ids the view-scoped search offers as filters, as a
//!   JSON list.
//! - `whitespace.rules` → the whitespace rule list as JSON.
//! - `text.from_attribute` → the element/attribute rule list as JSON.
//! - `links.entities` → the element names that link to their register entity, as a JSON list.
//! - `links.references` → the reference rows as JSON.
//! - `view.popover_slots` → the slots shown in a popover, as a JSON list.
//! - `view.image_viewers` → the view's image viewers, as a JSON list.
//! - `view.toggles` → the reader toggles, as a JSON list.
//! - `finder.fields` → the view's field definitions, as a JSON list.
//!
//! `finder.label` (a string), `finder.page_size` (an integer ≥ 1),
//! `finder.unavailable` (`disable` or `hide`), `finder.layout` (`columns` or
//! `stacked`), `finder.free_text` (a string),
//! `finder.view_order_label` (a string), `finder.count_label` (a string),
//! `panel.table` (a table name), `panel.label` (a string) and
//! `panel.filter_label` (a string) are scalar rows beside it.
//!
//! All other keys decompose scalar fields one-per-row so per-field
//! updates do not require read-modify-write.
//!
//! # Storage convention rules
//!
//! 1. **Closed key universe.** Every legal key is a [`ViewConfigKey`] variant. Unknown keys
//!    discovered on read are *logged and skipped*, not errors (forward compatibility for newer DBs
//!    read by an older binary).
//! 2. **Default = absent.** Writing a value that equals its type's default DELETEs the row. Reads
//!    return `Ok(None)` for absent keys; the caller maps `None` to the type's default. This keeps
//!    the table small and the diff easy to read.
//! 3. **No NULLs.** `value` is `TEXT NOT NULL`. Optional semantics are encoded by row presence
//!    (rule 2).
//! 4. **Element-name discipline.** Element-name segments in dotted keys (e.g. the `head` in
//!    `elements.head.display`) must satisfy [`validate_element_name`] (lowercase ASCII letters /
//!    digits / `-`, starting with a letter, ≤ 64 chars). Same rule applies to filename segments in
//!    `split_config.{filename}.*`. Mirrors TEI's lowercase element convention and prevents key
//!    ambiguity.

pub use datei_core::ir::view_config::*;
use rusqlite::{params, Connection};

use super::container::resolve_container_def;
use super::error::IrError;
use super::types::{SourceFileId, ViewId};

impl From<ParseError> for IrError {
    fn from(e: ParseError) -> Self {
        IrError::InvalidConfig(e.to_string())
    }
}

// ---------------------------------------------------------------
// Public accessors
// ---------------------------------------------------------------

/// Read one typed value.
///
/// Returns `Ok(None)` when no row exists for `(view_id, key)`. The
/// caller should map `None` to the type's default (the
/// default-is-absent rule).
pub fn get<T: FromConfigValue>(conn: &Connection, view_id: ViewId, key: &ViewConfigKey) -> Result<Option<T>, IrError> {
    let dotted = key.to_dotted();
    let row: Option<String> = conn
        .query_row(
            "SELECT value FROM view_config WHERE view_id = ?1 AND key = ?2",
            params![view_id.0, dotted],
            |r| r.get::<_, String>(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(IrError::Sqlite(other)),
        })?;
    match row {
        None => Ok(None),
        Some(s) => T::from_config_value(&s).map(Some).map_err(IrError::from),
    }
}

/// The view's display-unit kind. An absent row reads as
/// [`FileBased`](DisplayUnitKind::FileBased): every `views` insert
/// writes the key ([`write_new_view_defaults_in_conn`]), so absence only
/// covers a row inserted by raw SQL. An unknown value is an error.
///
/// Resolve the kind here rather than reading
/// [`ViewConfigKey::ViewDisplayUnitKind`] directly, so no call site has
/// to decide what absence means.
pub fn resolve_display_unit_kind(conn: &Connection, view_id: ViewId) -> Result<DisplayUnitKind, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::ViewDisplayUnitKind)?;
    match raw.as_deref() {
        None => Ok(DisplayUnitKind::FileBased),
        Some(s) => Ok(DisplayUnitKind::from_sql(s)?),
    }
}

/// The view's [`Chunking`]. An absent row is an error, like an unknown
/// value: every `file_based` view is inserted with one, and guessing a
/// chunking would page the view by a rule nobody chose. A `file_driven`
/// view has none, so resolving its chunking is an error too.
pub fn resolve_chunking(conn: &Connection, view_id: ViewId) -> Result<Chunking, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::ViewChunking)?;
    match raw.as_deref() {
        None => Err(IrError::InvalidConfig("view.chunking is absent".into())),
        Some("split") => Ok(Chunking::Split),
        Some("container") => Ok(Chunking::Container(resolve_container_def(conn, view_id)?)),
        Some("none") => Ok(Chunking::None),
        Some(other) => Err(IrError::InvalidConfig(format!("unknown view.chunking: {other:?}"))),
    }
}

/// The view's [`UnitModel`].
pub fn resolve_unit_model(conn: &impl crate::Reads, view_id: ViewId) -> Result<UnitModel, IrError> {
    let conn = crate::handle::conn(conn);
    Ok(match resolve_display_unit_kind(conn, view_id)? {
        DisplayUnitKind::FileBased => match resolve_chunking(conn, view_id)? {
            Chunking::Split | Chunking::Container(_) => UnitModel::Chunks,
            Chunking::None => UnitModel::Whole,
        },
        DisplayUnitKind::FileDriven => UnitModel::DrivenWindows,
    })
}

/// The view's column axis, defaulting to
/// [`Union`](ColumnAxis::Union) when the row is absent.
///
/// Read the axis here rather than the raw key, so the default lives in
/// one place.
pub fn resolve_column_axis(conn: &Connection, view_id: ViewId) -> Result<ColumnAxis, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::ViewColumnAxis)?;
    Ok(raw.as_deref().map(ColumnAxis::from_sql).unwrap_or(ColumnAxis::Union))
}

/// The column-control button label, `None` when the row is absent or
/// the text is whitespace-only; otherwise the stored text as-is.
pub fn resolve_column_control_label(conn: &impl crate::Reads, view_id: ViewId) -> Result<Option<String>, IrError> {
    let conn = crate::handle::conn(conn);
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::ViewColumnControlLabel)?;
    Ok(raw.filter(|s| !s.trim().is_empty()))
}

/// The unit filter's label, `None` when the row is absent or the text is
/// whitespace-only; otherwise the stored text as-is.
pub fn resolve_unit_select_label(conn: &Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::ViewUnitSelectLabel)?;
    Ok(raw.filter(|s| !s.trim().is_empty()))
}

/// Whether the view's reading pages show the unit navigation,
/// [`Shown`](UnitNav::Shown) when the row is absent; a stored value other
/// than `shown` / `hidden` is an error.
pub fn resolve_unit_nav(conn: &Connection, view_id: ViewId) -> Result<UnitNav, IrError> {
    match get::<String>(conn, view_id, &ViewConfigKey::ViewUnitNav)? {
        Some(raw) => Ok(parse_unit_nav(&view_name(conn, view_id)?, &raw)?),
        None => Ok(UnitNav::Shown),
    }
}

/// The view's reading-page heading, `None` when the row is absent or the
/// text is whitespace-only; otherwise the stored text as-is.
pub fn resolve_view_heading(conn: &Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::ViewHeading)?;
    Ok(raw.filter(|s| !s.trim().is_empty()))
}

/// The view's page width, [`Full`](PageWidth::Full) when the row is absent.
pub fn resolve_page_width(conn: &Connection, view_id: ViewId) -> Result<PageWidth, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::ViewPageWidth)?;
    Ok(raw.as_deref().map(PageWidth::from_sql).unwrap_or(PageWidth::Full))
}

/// Whether the view is published; absent reads as `false`, and a stored
/// value other than `true` / `false` is an error.
pub fn resolve_published(conn: &Connection, view_id: ViewId) -> Result<bool, IrError> {
    Ok(get::<bool>(conn, view_id, &ViewConfigKey::ViewPublished)?.unwrap_or(false))
}

/// The column control's CSS, `None` when the row is absent or empty.
pub fn resolve_column_control_css(conn: &Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::ViewColumnControlCss)?;
    Ok(raw.filter(|s| !s.is_empty()))
}

/// Whether the view is left out of search; absent reads as `false`.
pub fn resolve_search_excluded(conn: &Connection, view_id: ViewId) -> Result<bool, IrError> {
    Ok(get::<bool>(conn, view_id, &ViewConfigKey::SearchExclude)?.unwrap_or(false))
}

/// The view's search segment elements; absent reads as
/// [`DEFAULT_SEARCH_SEGMENT_ELEMENTS`]. A stored list that is empty or
/// holds an invalid name is an error.
pub fn resolve_search_segment_elements(conn: &Connection, view_id: ViewId) -> Result<Vec<String>, IrError> {
    match get::<Vec<String>>(conn, view_id, &ViewConfigKey::SearchSegmentElements)? {
        Some(names) => {
            // Valid when non-empty and every name passes the profile's
            // case-preserving check; a name absent from the corpus
            // simply segments nothing.
            if names.is_empty() {
                return Err(IrError::InvalidConfig(
                    "search.segment_elements must name at least one element".into(),
                ));
            }
            for name in &names {
                if !super::search_profile::valid_name(name) {
                    return Err(IrError::InvalidConfig(format!(
                        "search.segment_elements: invalid element name {name:?}"
                    )));
                }
            }
            Ok(names)
        }
        None => Ok(DEFAULT_SEARCH_SEGMENT_ELEMENTS.iter().map(|n| (*n).to_string()).collect()),
    }
}

/// The view's reader-search result sets; absent reads as the empty list. A
/// stored list that fails validation, or groups by a dimension the project
/// does not have, is an error.
pub fn resolve_search_result_sets(
    conn: &Connection,
    view_id: ViewId,
) -> Result<Vec<super::search_result_sets::ResultSet>, IrError> {
    match get::<String>(conn, view_id, &ViewConfigKey::SearchResultSets)? {
        Some(json) => Ok(parse_search_result_sets(conn, view_id, &json)?),
        None => Ok(Vec::new()),
    }
}

/// The view's unit listing settings; absent reads as the default. A stored
/// value that fails validation, or groups by a dimension the project does
/// not have, is an error.
pub fn resolve_search_unit_listing(
    conn: &Connection,
    view_id: ViewId,
) -> Result<super::search_dimensions::UnitListing, IrError> {
    match get::<String>(conn, view_id, &ViewConfigKey::SearchUnitListing)? {
        Some(json) => Ok(parse_search_unit_listing(conn, view_id, &json)?),
        None => Ok(Default::default()),
    }
}

/// The label of the view's view-scoped search, `None` when the row is
/// absent or the text is whitespace-only; otherwise the stored text as-is.
pub fn resolve_search_scoped_label(conn: &Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::SearchScopedLabel)?;
    Ok(raw.filter(|s| !s.trim().is_empty()))
}

/// What one result of the view's view-scoped search is, for its help;
/// `None` when the row is absent or the text is whitespace-only.
pub fn resolve_search_scoped_result_name(conn: &Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    let raw: Option<String> = get(conn, view_id, &ViewConfigKey::SearchScopedResultName)?;
    Ok(raw.filter(|s| !s.trim().is_empty()))
}

/// The filter dimensions the view's view-scoped search offers, in the
/// order offered; absent reads as none. A stored list that fails
/// validation, or names a dimension that is not a filter dimension of the
/// project, is an error.
pub fn resolve_search_scoped_filters(
    conn: &Connection,
    view_id: ViewId,
) -> Result<Vec<super::search_dimensions::DimensionId>, IrError> {
    match get::<String>(conn, view_id, &ViewConfigKey::SearchScopedFilters)? {
        Some(json) => Ok(parse_search_scoped_filters(conn, view_id, &json)?),
        None => Ok(Vec::new()),
    }
}

/// The view's whitespace rules; absent reads as the empty set. A stored list
/// that fails validation is an error.
pub fn resolve_whitespace_rules(
    conn: &impl crate::Reads,
    view_id: ViewId,
) -> Result<crate::processing::whitespace::WhitespaceRules, IrError> {
    let conn = crate::handle::conn(conn);
    match get::<String>(conn, view_id, &ViewConfigKey::WhitespaceRules)? {
        Some(json) => Ok(parse_whitespace_rules(conn, view_id, &json)?),
        None => Ok(Default::default()),
    }
}

/// The view's `text.from_attribute` rules; absent reads as none. A stored
/// list that fails validation is an error.
pub fn resolve_text_from_attribute(
    conn: &impl crate::Reads,
    view_id: ViewId,
) -> Result<Vec<crate::config::TextFromAttributeRule>, IrError> {
    let conn = crate::handle::conn(conn);
    match get::<String>(conn, view_id, &ViewConfigKey::TextFromAttribute)? {
        Some(json) => Ok(parse_text_from_attribute_syntax(&view_name(conn, view_id)?, &json)?),
        None => Ok(Vec::new()),
    }
}

/// The elements whose images the view paints as thumbnails or links
/// (`elements.{name}.iiif_image`), by element name; none when the view sets
/// none.
pub fn resolve_element_images(
    conn: &impl crate::Reads,
    view_id: ViewId,
) -> Result<std::collections::HashMap<String, crate::processing::dt_value::IiifImageSpec>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare_cached(
        "SELECT key, value FROM view_config WHERE view_id = ?1 AND key LIKE 'elements.%' ORDER BY key",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = std::collections::HashMap::new();
    for (dotted, value) in rows {
        if let Ok(ViewConfigKey::ElementScalar { name, field }) = ViewConfigKey::parse(&dotted) {
            if field == ELEMENT_IIIF_IMAGE_FIELD {
                let spec = parse_element_iiif_image(&view_name(conn, view_id)?, &name, &value)?;
                out.insert(name, spec);
            }
        }
    }
    Ok(out)
}

/// The element names whose resolved register pointer renders as a link
/// (`links.entities`); absent reads as none.
pub fn resolve_entity_link_elements(conn: &Connection, view_id: ViewId) -> Result<Vec<String>, IrError> {
    match get::<String>(conn, view_id, &ViewConfigKey::LinksEntities)? {
        Some(json) => Ok(parse_entity_link_elements_syntax(&view_name(conn, view_id)?, &json)?),
        None => Ok(Vec::new()),
    }
}

/// The slot names a view shows in a popover (`view.popover_slots`); absent
/// reads as none.
pub fn resolve_popover_slots(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<String>, IrError> {
    let conn = crate::handle::conn(conn);
    match get::<String>(conn, view_id, &ViewConfigKey::ViewPopoverSlots)? {
        Some(json) => Ok(parse_popover_slots(&view_name(conn, view_id)?, &json)?),
        None => Ok(Vec::new()),
    }
}

/// The view's reader toggles (`view.toggles`); absent reads as none.
pub fn resolve_toggles(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<crate::config::Toggle>, IrError> {
    let conn = crate::handle::conn(conn);
    match get::<String>(conn, view_id, &ViewConfigKey::ViewToggles)? {
        Some(json) => Ok(parse_toggles(&view_name(conn, view_id)?, &json)?),
        None => Ok(Vec::new()),
    }
}

/// The project's realisation declaration, in declaration order; empty when
/// none is stored.
pub fn resolve_realisations(conn: &impl crate::Reads) -> Result<Vec<crate::config::realisation::Realisation>, IrError> {
    super::db::IrDb::get_realisations_in_conn(crate::handle::conn(conn))
}

/// The view's realisation settings (`view.realisation`); absent reads as none.
pub fn resolve_view_realisations(
    conn: &impl crate::Reads,
    view_id: ViewId,
) -> Result<crate::config::realisation::ViewRealisations, IrError> {
    let conn = crate::handle::conn(conn);
    match get::<String>(conn, view_id, &ViewConfigKey::ViewRealisation)? {
        Some(json) => Ok(parse_view_realisations(&view_name(conn, view_id)?, &json)?),
        None => Ok(Default::default()),
    }
}

/// What substitution reads for `view_id` when the toggles hold `held`: the project's declaration
/// analysed, the level each realisation then shows and the view's settings. A project without
/// realisations reads nothing further.
pub fn resolve_realisation_render(
    conn: &impl crate::Reads,
    view_id: ViewId,
    held: &[&crate::config::ToggleOption],
) -> Result<crate::processing::substitution::RealisationRender, IrError> {
    use crate::processing::realisation::{analyse, select_levels};
    let declared = resolve_realisations(conn)?;
    if declared.is_empty() {
        return Ok(Default::default());
    }
    let view = resolve_view_realisations(conn, view_id)?;
    let decl = analyse(&declared);
    let selected = select_levels(&decl, &view, held);
    Ok(crate::processing::substitution::RealisationRender::new(decl, selected, view))
}

/// [`resolve_realisation_render`] for a request's `params`: each of the view's toggles holds the
/// option its `datei-{name}` value names, else its default.
pub fn resolve_realisation_render_for_params(
    conn: &impl crate::Reads,
    view_id: ViewId,
    params: &std::collections::HashMap<String, String>,
) -> Result<crate::processing::substitution::RealisationRender, IrError> {
    if resolve_realisations(conn)?.is_empty() {
        return Ok(Default::default());
    }
    let toggles = resolve_toggles(conn, view_id)?;
    let held: Vec<&crate::config::ToggleOption> = toggles
        .iter()
        .filter_map(|toggle| {
            let value = params.get(&crate::prefix::toggle_param(&toggle.name));
            crate::processing::realisation::active_option(toggle, value.map(String::as_str))
        })
        .collect();
    resolve_realisation_render(conn, view_id, &held)
}

/// Refuse a toggle binding or a view setting that names a realisation the
/// declaration lacks, or a level the realisation does not have. Every refusal
/// names the view, the toggle and option for a binding, and the binding.
pub fn check_realisation_bindings(
    view: &str,
    declared: &[crate::config::realisation::Realisation],
    toggles: &[crate::config::Toggle],
    settings: &crate::config::realisation::ViewRealisations,
) -> Result<(), IrError> {
    use crate::config::realisation::LevelSelector;
    use crate::processing::realisation::check_binding;
    for toggle in toggles {
        for option in &toggle.options {
            for (realisation, level) in &option.levels {
                check_binding(declared, realisation, level).map_err(|problem| {
                    IrError::InvalidConfig(format!(
                        "view {view:?}: toggle {:?}, option {:?}: binding {realisation}={level}: {problem}",
                        toggle.name, option.name,
                    ))
                })?;
            }
        }
    }
    for (realisation, setting) in settings {
        let level = setting.level.as_ref().unwrap_or(&LevelSelector::All);
        check_binding(declared, realisation, level).map_err(|problem| {
            let binding = match &setting.level {
                Some(level) => format!("{realisation}={level}"),
                None => realisation.to_string(),
            };
            IrError::InvalidConfig(format!("view {view:?}: view.realisation: {binding}: {problem}"))
        })?;
    }
    Ok(())
}

/// The view's reference rows (`links.references`), compiled; absent reads as
/// none. A stored list that fails validation is an error.
pub fn resolve_reference_rows(
    conn: &impl crate::Reads,
    view_id: ViewId,
) -> Result<Vec<crate::processing::references::CompiledRow>, IrError> {
    let conn = crate::handle::conn(conn);
    match get::<String>(conn, view_id, &ViewConfigKey::LinksReferences)? {
        Some(json) => Ok(parse_reference_rows_syntax(&view_name(conn, view_id)?, &json)?),
        None => Ok(Vec::new()),
    }
}

/// The view's stored `links.references` as authored (not compiled); absent
/// reads as an empty list.
pub fn get_reference_rows(conn: &Connection, view_id: ViewId) -> Result<Vec<crate::config::ReferenceRow>, IrError> {
    match get::<String>(conn, view_id, &ViewConfigKey::LinksReferences)? {
        Some(json) => serde_json::from_str(&json).map_err(|e| IrError::InvalidConfig(format!("links.references: {e}"))),
        None => Ok(Vec::new()),
    }
}

/// The view's finder (`finder.label`, `finder.page_size`,
/// `finder.unavailable`, `finder.layout`, `finder.free_text`,
/// `finder.view_order_label`, `finder.count_label`); `None` when the label
/// is absent or whitespace-only.
/// A label without a valid page size is an error, and so is a stored
/// `finder.unavailable` that is neither `disable` nor `hide` or a stored
/// `finder.layout` that is neither `columns` nor `stacked`.
pub fn resolve_finder(conn: &Connection, view_id: ViewId) -> Result<Option<FinderSettings>, IrError> {
    let view = view_name(conn, view_id)?;
    let page_size = match get::<String>(conn, view_id, &ViewConfigKey::FinderPageSize)? {
        Some(raw) => Some(parse_finder_page_size(&view, &raw)?),
        None => None,
    };
    let unavailable = match get::<String>(conn, view_id, &ViewConfigKey::FinderUnavailable)? {
        Some(raw) => parse_finder_unavailable(&view, &raw)?,
        None => Unavailable::Disable,
    };
    let layout = match get::<String>(conn, view_id, &ViewConfigKey::FinderLayout)? {
        Some(raw) => parse_finder_layout(&view, &raw)?,
        None => FinderLayout::Columns,
    };
    let free_text = get_nonblank(conn, view_id, &ViewConfigKey::FinderFreeText)?;
    let view_order_label = get_nonblank(conn, view_id, &ViewConfigKey::FinderViewOrderLabel)?
        .unwrap_or_else(|| DEFAULT_VIEW_ORDER_LABEL.to_string());
    let count_label = get_nonblank(conn, view_id, &ViewConfigKey::FinderCountLabel)?;
    let label: Option<String> = get(conn, view_id, &ViewConfigKey::FinderLabel)?;
    let Some(label) = label.filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let Some(page_size) = page_size else {
        return Err(IrError::InvalidConfig(format!(
            "view {view:?}: finder.label needs finder.page_size"
        )));
    };
    Ok(Some(FinderSettings {
        label,
        page_size,
        unavailable,
        layout,
        free_text,
        view_order_label,
        count_label,
    }))
}

/// A non-blank scalar string of the view.
fn get_nonblank(conn: &Connection, view_id: ViewId, key: &ViewConfigKey) -> Result<Option<String>, IrError> {
    Ok(get::<String>(conn, view_id, key)?.filter(|s| !s.trim().is_empty()))
}

/// The name of the table filling the view's panel (`panel.table`); absent
/// or blank reads as none.
pub fn resolve_panel_table(conn: &Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    get_nonblank(conn, view_id, &ViewConfigKey::PanelTable)
}

/// The panel's name (`panel.label`); absent or blank reads as none.
pub fn resolve_panel_label(conn: &Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    get_nonblank(conn, view_id, &ViewConfigKey::PanelLabel)
}

/// The label of the panel's fast filter (`panel.filter_label`); absent or
/// blank reads as none, and the panel has no filter.
pub fn resolve_panel_filter_label(conn: &impl crate::Reads, view_id: ViewId) -> Result<Option<String>, IrError> {
    get_nonblank(crate::handle::conn(conn), view_id, &ViewConfigKey::PanelFilterLabel)
}

/// Whether the view's table `name` can fill the panel; the one place that
/// decides it.
pub fn panel_table_state(conn: &Connection, view_id: ViewId, name: &str) -> Result<PanelTableState, IrError> {
    let tables = super::dt_tables::list_tables(conn, view_id)?;
    let Some(table) = tables.iter().find(|t| t.name == name) else {
        return Ok(PanelTableState::Missing);
    };
    let has_rows = super::dt_tables::get_definition(conn, table.id)?.is_some_and(|def| !def.rows.is_empty());
    Ok(if has_rows {
        PanelTableState::Ready(table.id)
    } else {
        PanelTableState::Empty
    })
}

/// One line per view whose `panel.table` names no table of the view or a
/// table with no rows, for the CLI to report; the view renders without
/// that panel.
pub fn panel_table_problems(conn: &Connection) -> Result<Vec<String>, IrError> {
    let mut out = Vec::new();
    for (view_id, slug) in super::db::list_views_with_names_in_conn(conn)? {
        let Some(name) = resolve_panel_table(conn, view_id)? else {
            continue;
        };
        match panel_table_state(conn, view_id, &name)? {
            PanelTableState::Ready(_) => {}
            PanelTableState::Missing => {
                out.push(format!("view '{slug}': panel.table names no table of the view: {name:?}"))
            }
            PanelTableState::Empty => out.push(format!("view '{slug}': panel.table {name:?} has no rows")),
        }
    }
    Ok(out)
}

/// One line per finder field of a view that stores `searchable`, for the CLI
/// to report; the member is accepted and has no effect.
pub fn searchable_flags(conn: &Connection) -> Result<Vec<String>, IrError> {
    let mut out = Vec::new();
    for (view_id, slug) in super::db::list_views_with_names_in_conn(conn)? {
        let Some(json) = get::<String>(conn, view_id, &ViewConfigKey::FinderFields)? else {
            continue;
        };
        let Ok(serde_json::Value::Array(fields)) = serde_json::from_str(&json) else {
            continue;
        };
        for field in &fields {
            if field.get("searchable").is_some() {
                let id = field.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                out.push(format!(
                    "view '{slug}': finder field '{id}' carries `searchable`, which has no effect; remove it"
                ));
            }
        }
    }
    Ok(out)
}

/// The view's field definitions (`finder.fields`); absent reads as none. A
/// stored list that fails validation is an error.
pub fn resolve_finder_fields(conn: &Connection, view_id: ViewId) -> Result<Vec<super::fields::FieldDef>, IrError> {
    match get::<String>(conn, view_id, &ViewConfigKey::FinderFields)? {
        Some(json) => Ok(super::fields::parse_fields_syntax(&view_name(conn, view_id)?, &json)?),
        None => Ok(Vec::new()),
    }
}

/// The view's stored `whitespace.rules` as authored (not compiled); absent
/// reads as an empty list.
pub fn get_whitespace_rules(conn: &Connection, view_id: ViewId) -> Result<Vec<crate::config::WhitespaceRule>, IrError> {
    match get::<String>(conn, view_id, &ViewConfigKey::WhitespaceRules)? {
        Some(json) => serde_json::from_str(&json).map_err(|e| IrError::InvalidConfig(format!("whitespace.rules: {e}"))),
        None => Ok(Vec::new()),
    }
}

pub fn parse_whitespace_rules(
    conn: &Connection,
    view_id: ViewId,
    json: &str,
) -> Result<crate::processing::whitespace::WhitespaceRules, IrError> {
    Ok(parse_whitespace_rules_syntax(&view_name(conn, view_id)?, json)?)
}

pub fn view_name(conn: &Connection, view_id: ViewId) -> Result<String, IrError> {
    Ok(conn.query_row("SELECT name FROM views WHERE id = ?1", [view_id.0], |r| r.get(0))?)
}

pub fn parse_search_result_sets(
    conn: &Connection,
    view_id: ViewId,
    json: &str,
) -> Result<Vec<super::search_result_sets::ResultSet>, IrError> {
    let dimensions = super::IrDb::get_search_dimensions_in_conn(conn)?;
    Ok(super::search_result_sets::parse(&view_name(conn, view_id)?, json, &dimensions)?)
}

pub fn parse_search_unit_listing(
    conn: &Connection,
    view_id: ViewId,
    json: &str,
) -> Result<super::search_dimensions::UnitListing, IrError> {
    let dimensions = super::IrDb::get_search_dimensions_in_conn(conn)?;
    Ok(super::search_dimensions::parse_unit_listing(
        &view_name(conn, view_id)?,
        json,
        &dimensions,
    )?)
}

pub fn parse_search_scoped_filters(
    conn: &Connection,
    view_id: ViewId,
    json: &str,
) -> Result<Vec<super::search_dimensions::DimensionId>, IrError> {
    let dimensions = super::IrDb::get_search_dimensions_in_conn(conn)?;
    Ok(super::search_dimensions::parse_scoped_filters(
        &view_name(conn, view_id)?,
        json,
        &dimensions,
    )?)
}

/// Resolve the effective granularity for a specific source file in a
/// view. Reads the per-file `split_config.{source_file_id}.*` keys
/// only — granularity is a per-file concept. When a file has no
/// per-file keys (e.g. a freshly-bound file that hasn't been seeded
/// yet), this returns [`GranularityConfig::default`]
/// (`mode=per_file`, no split element, no filter).
///
/// This is the single source of truth for "what split rule applies
/// to this source file in this view" — used by the route builder.
pub fn resolve_granularity(
    conn: &Connection,
    view_id: ViewId,
    source_file_id: SourceFileId,
) -> Result<crate::config::GranularityConfig, IrError> {
    let pf_mode: Option<String> = get(conn, view_id, &ViewConfigKey::SplitConfigMode { source_file_id })?;
    let pf_split_element: Option<String> =
        get(conn, view_id, &ViewConfigKey::SplitConfigSplitElement { source_file_id })?;
    let pf_split_path: Option<String> = get(conn, view_id, &ViewConfigKey::SplitConfigSplitPath { source_file_id })?;
    let pf_split_attrs: Option<String> = get(
        conn,
        view_id,
        &ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id },
    )?;

    let mode = match pf_mode.as_deref() {
        Some("per_element") => crate::config::GranularityMode::PerElement,
        _ => crate::config::GranularityMode::PerFile,
    };
    let split_element = pf_split_element;
    let split_path = parse_split_path(pf_split_path.as_deref());
    let split_element_attributes = parse_split_attrs(pf_split_attrs.as_deref());

    Ok(crate::config::GranularityConfig { mode, split_element, split_element_attributes, split_path })
}

/// Batched variant of [`resolve_granularity`] that resolves the
/// effective granularity for *every* source file mentioned in this
/// view's `split_config.*` rows, in one SQL round trip.
///
/// The returned map contains an entry for each `SourceFileId` that has
/// at least one `split_config.{id}.*` row. Callers that iterate a list
/// of source files should fall back to [`GranularityConfig::default`]
/// for ids not present in the map — that is what [`resolve_granularity`]
/// returns when a file has no per-file keys.
///
/// This is the batched shape that eliminates the per-file `resolve_granularity` loop (an N+1
/// pattern over N bound TEI files). It uses [`read_all`] internally so
/// forward-compat handling (skip unknown keys) is inherited.
pub fn list_granularities_for_view(
    conn: &Connection,
    view_id: ViewId,
) -> Result<std::collections::HashMap<SourceFileId, crate::config::GranularityConfig>, IrError> {
    // One SELECT for the whole view; group per-file rows in Rust.
    let rows = read_all(conn, view_id)?;
    type PerFileRow = (Option<String>, Option<String>, Option<String>, Option<String>);
    let mut per_file: std::collections::HashMap<SourceFileId, PerFileRow> = std::collections::HashMap::new();
    for (key, value) in rows {
        match key {
            ViewConfigKey::SplitConfigMode { source_file_id } => {
                per_file.entry(source_file_id).or_default().0 = Some(value);
            }
            ViewConfigKey::SplitConfigSplitElement { source_file_id } => {
                per_file.entry(source_file_id).or_default().1 = Some(value);
            }
            ViewConfigKey::SplitConfigSplitPath { source_file_id } => {
                per_file.entry(source_file_id).or_default().2 = Some(value);
            }
            ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id } => {
                per_file.entry(source_file_id).or_default().3 = Some(value);
            }
            _ => {}
        }
    }

    let mut resolved: std::collections::HashMap<SourceFileId, crate::config::GranularityConfig> =
        std::collections::HashMap::new();
    for (sf_id, (pf_mode, pf_split_element, pf_split_path, pf_split_attrs)) in per_file {
        let mode = match pf_mode.as_deref() {
            Some("per_element") => crate::config::GranularityMode::PerElement,
            _ => crate::config::GranularityMode::PerFile,
        };
        let split_element = pf_split_element;
        let split_path = parse_split_path(pf_split_path.as_deref());
        let split_element_attributes = parse_split_attrs(pf_split_attrs.as_deref());
        resolved.insert(
            sf_id,
            crate::config::GranularityConfig { mode, split_element, split_element_attributes, split_path },
        );
    }
    Ok(resolved)
}

/// Resolve the effective milestone-handling config for a single kind.
///
/// Mirrors [`resolve_granularity`]: reads the three
/// `milestone_prop.{kind}.*` keys and falls back to the code-level
/// preset ([`crate::tei::milestone_propagation_preset`]) for the mode
/// when the key is absent. `carry_in` defaults `false`, `attrs` empty.
pub fn resolve_milestone_prop(
    conn: &Connection,
    view_id: ViewId,
    kind: &str,
) -> Result<crate::config::MilestonePropConfig, IrError> {
    let mode_raw: Option<String> = get(conn, view_id, &ViewConfigKey::MilestonePropMode { kind: kind.to_string() })?;
    let attrs_raw: Option<String> = get(conn, view_id, &ViewConfigKey::MilestonePropAttrs { kind: kind.to_string() })?;
    let carry_in: Option<bool> = get(conn, view_id, &ViewConfigKey::MilestonePropCarryIn { kind: kind.to_string() })?;

    Ok(crate::config::MilestonePropConfig {
        mode: resolve_prop_mode(mode_raw.as_deref(), kind),
        attrs: parse_prop_attrs(attrs_raw.as_deref()),
        carry_in: carry_in.unwrap_or(false),
    })
}

/// Batched variant of [`resolve_milestone_prop`]: resolves the config
/// for every milestone kind that has at least one `milestone_prop.*`
/// row in this view, in one SQL round trip. Kinds with no stored row do
/// not appear — callers fall back to [`resolve_milestone_prop`] (i.e.
/// the preset) for kinds absent from the map.
pub fn list_milestone_props_for_view(
    conn: &Connection,
    view_id: ViewId,
) -> Result<std::collections::HashMap<String, crate::config::MilestonePropConfig>, IrError> {
    let rows = read_all(conn, view_id)?;
    type Raw = (Option<String>, Option<String>, Option<String>);
    let mut per_kind: std::collections::HashMap<String, Raw> = std::collections::HashMap::new();
    for (key, value) in rows {
        match key {
            ViewConfigKey::MilestonePropMode { kind } => {
                per_kind.entry(kind).or_default().0 = Some(value);
            }
            ViewConfigKey::MilestonePropAttrs { kind } => {
                per_kind.entry(kind).or_default().1 = Some(value);
            }
            ViewConfigKey::MilestonePropCarryIn { kind } => {
                per_kind.entry(kind).or_default().2 = Some(value);
            }
            _ => {}
        }
    }

    let mut resolved: std::collections::HashMap<String, crate::config::MilestonePropConfig> =
        std::collections::HashMap::new();
    for (kind, (mode_raw, attrs_raw, carry_raw)) in per_kind {
        let mode = resolve_prop_mode(mode_raw.as_deref(), &kind);
        let attrs = parse_prop_attrs(attrs_raw.as_deref());
        // Match `resolve_milestone_prop`'s decode path (typed
        // `get::<bool>`): both should treat a corrupt row the same way
        // (tolerant-parse to `false`, mirroring how absent rows work).
        let carry_in = carry_raw
            .as_deref()
            .and_then(|raw| bool::from_config_value(raw).ok())
            .unwrap_or(false);
        resolved.insert(kind, crate::config::MilestonePropConfig { mode, attrs, carry_in });
    }
    Ok(resolved)
}

/// Bulk read every row for a view, parsed into typed keys.
///
/// Unknown keys (rows present in the table but not in the
/// [`ViewConfigKey`] enum) and rows whose element-name segment is
/// invalid are *logged and skipped* (forward compat — a newer binary
/// writing a key the current binary doesn't know about must not break
/// boot or read paths).
///
/// Returns `(key, raw_value)` pairs; the caller is responsible for
/// decoding the raw `String` with [`FromConfigValue`] for the
/// expected target type. This shape is what the `ViewSpec`
/// materializer consumes.
pub fn read_all(conn: &Connection, view_id: ViewId) -> Result<Vec<(ViewConfigKey, String)>, IrError> {
    let mut stmt = conn.prepare("SELECT key, value FROM view_config WHERE view_id = ?1 ORDER BY key")?;
    let rows = stmt.query_map(params![view_id.0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (dotted, value) = row?;
        match ViewConfigKey::parse(&dotted) {
            Ok(key) => out.push((key, value)),
            Err(e) => {
                tracing::warn!(
                    view_id = view_id.0,
                    key = %dotted,
                    error = %e,
                    "view_config: skipping unrecognised row (forward-compat)"
                );
            }
        }
    }
    Ok(out)
}

impl From<ParseKeyError> for IrError {
    fn from(e: ParseKeyError) -> Self {
        IrError::InvalidConfig(e.to_string())
    }
}
