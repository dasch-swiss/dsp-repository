//! The writes of `ir/config_doc`; its reads are `datei_store`'s.

use std::collections::HashMap;

use datei_ports::Shortcode;
pub use datei_store::ir::config_doc::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::lifecycle::LifecycleTx;
use super::types::ViewId;
// ===== Split-key ⇄ field-name mapping ==================================
//
// The four per-file split leaves and their `ViewConfigKey` variants are
// mapped here in one place, in both directions, so the canonical
// spelling stays owned by `ViewConfigKey` (via `to_dotted`) rather than
// re-hardcoded at each boundary.
use super::view_config::ViewConfigKey;
use super::view_files::ViewFileKind;
use crate::ir::db::IrDbWrites;

/// Replace a project's configuration state from `doc` in full: refuse
/// an incompatible document, wipe every configuration and derived
/// table (loaded tables, `project_meta.created_at`, and
/// `project_meta.provenance` are kept), then
/// rebuild configuration from the document. Runs inside the caller's
/// [`LifecycleTx`]; on any error the transaction rolls back, so a failed
/// apply leaves the pre-apply state intact. The caller recomputes
/// derived state afterwards.
///
/// The wipe also removes every loaded artefact — driving files, TOCs
/// and image maps, which load from their files. They are returned, read
/// in this transaction just before the wipe, so the caller can say
/// what has to be loaded again. Search dimensions and groupings the
/// project cannot hold are left out and returned after them, beside the
/// document's realisation findings.
pub fn apply_config(tx: &mut LifecycleTx<'_>, project_id: &str, doc: &ConfigDoc) -> Result<ApplyReport, IrError> {
    doc.meta.ensure_compatible(project_id)?;
    validate_definitions(doc)?;
    let shortcode = doc
        .meta
        .shortcode
        .as_deref()
        .map(|s| {
            s.parse::<Shortcode>()
                .map_err(|e| IrError::InvalidConfig(format!("meta.shortcode: {e}")))
        })
        .transpose()?;

    let mut dropped = loaded_artefacts(tx.conn())?;
    wipe_config_and_derived(tx.conn())?;
    if let Some(shortcode) = &shortcode {
        super::IrDb::set_shortcode_in_conn(tx.conn(), shortcode)?;
    }
    dropped.extend(apply_project_meta(tx.conn(), &doc.project)?);

    for view in &doc.views {
        dropped.extend(apply_view(tx, view)?);
    }

    // Applying a configuration is not loading: mark the project restored so the extracted-reset
    // affordances (which need on-disk source assets to re-extract from) are
    // withheld. `apply_config` is never called on the load path.
    crate::ir::IrDb::set_provenance_restored_in_conn(tx.conn())?;
    Ok(ApplyReport { dropped, realisations: realisation_report(doc) })
}

/// What [`apply_config`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyReport {
    pub dropped: Vec<DroppedArtefact>,
    pub realisations: RealisationReport,
}

/// Delete every configuration and derived row while keeping the
/// loaded tables. `DELETE FROM views` CASCADE-clears all per-view
/// config and derived tables; the two project-scoped derived tables
/// hang off `nodes` (kept), so they are cleared explicitly; the config
/// keys in `project_meta` are cleared by key, leaving `created_at` and
/// `provenance`.
fn wipe_config_and_derived(conn: &Connection) -> Result<(), IrError> {
    super::db::clear_built_indexes(conn)?;
    conn.execute("DELETE FROM views", [])?;
    conn.execute("DELETE FROM ref_edges", [])?;
    conn.execute("DELETE FROM pending_pointers", [])?;
    // A TOC is project-scoped, so `DELETE FROM views` does not reach
    // it. It goes the way the driving file goes — its entries name
    // views this wipe is removing, so keeping it would leave every
    // entry pointing at nothing. Re-loading it is part of restoring a
    // project that has one, exactly as re-loading a driving file is.
    conn.execute("DELETE FROM toc", [])?;
    // An image map is project-scoped too, and goes for the same reason:
    // it is loaded from its files, never from the document.
    conn.execute("DELETE FROM image_map", [])?;
    conn.execute(
        "DELETE FROM project_meta WHERE key IN \
         ('pointer_config_json', 'whitespace_config_json', 'adopted_fonts_json', 'publisher_levels_enabled', \
         'view_filter_label', 'search_profile_toml', 'search_dimensions_json', 'registers_json', 'realisations_json', 'indexes_json', 'header_json', \
         'shortcode', 'theme_toml', 'ui_labels_json', ?1)",
        [super::image_viewer::PROJECT_OPTIONS_KEY],
    )?;
    Ok(())
}

/// Write the project's configuration, leaving out the search dimensions
/// whose element or attribute occurs in none of its nodes; those are
/// returned.
fn apply_project_meta(conn: &Connection, project: &ProjectDoc) -> Result<Vec<DroppedArtefact>, IrError> {
    use super::IrDb;
    super::db::set_pointer_config_in_conn(conn, &project.pointer_config)?;
    super::db::set_whitespace_config_in_conn(conn, &project.whitespace_config)?;
    IrDb::set_adopted_fonts_in_conn(conn, &project.adopted_fonts)?;
    IrDb::set_publisher_levels_enabled_in_conn(conn, project.publisher_levels)?;
    if let Some(label) = &project.view_filter_label {
        IrDb::set_view_filter_label_in_conn(conn, label.trim())?;
    }
    if let Some(profile) = &project.search_profile {
        IrDb::set_search_profile_in_conn(conn, profile)?;
    }
    if let Some(theme) = &project.theme {
        IrDb::set_theme_toml_in_conn(conn, theme)?;
    }
    if let Some(table) = &project.image_viewer {
        super::image_viewer::set_project_options(conn, &super::image_viewer::options_from_table(table)?)?;
    }
    if !project.realisation.is_empty() {
        IrDb::set_realisations_in_conn(conn, &project.realisation)?;
    }
    if !project.registers.is_empty() {
        super::registers::write(conn, &project.registers)?;
    }
    if !project.header.is_empty() {
        super::header::write(conn, &project.header)?;
    }
    if let Some(labels) = &project.ui_labels {
        super::ui_labels::write(conn, labels)?;
    }
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for dimension in &project.search_dimensions {
        if occurs_in_project(conn, &dimension.condition)? {
            kept.push(dimension.clone());
        } else {
            dropped.push(DroppedArtefact::Dimension {
                id: dimension.id.as_str().to_string(),
                element: dimension.condition.element.clone(),
                attribute: dimension.condition.attr.as_ref().map(|a| a.name.clone()),
            });
        }
    }
    if !kept.is_empty() {
        IrDb::set_search_dimensions_unchecked_in_conn(conn, &kept)?;
    }
    Ok(dropped)
}

/// Remove, from a view's stored result sets and unit listing, each grouping
/// that names a dimension the project does not have, and from its
/// view-scoped search each filter that names no filter dimension of the
/// project; those are returned.
/// Edits the stored JSON as written, so whatever else it holds is judged
/// afterwards by the resolvers.
fn drop_missing_dimension_uses(
    conn: &Connection,
    view_id: ViewId,
    view: &str,
) -> Result<Vec<DroppedArtefact>, IrError> {
    let dimensions = super::IrDb::get_search_dimensions_in_conn(conn)?;
    let dropped = |listing: Option<&str>, dimension: String| DroppedArtefact::Grouping {
        view: view.to_string(),
        listing: listing.map(str::to_string),
        dimension,
    };
    let mut out = edit_stored_json(conn, view_id, &ViewConfigKey::SearchResultSets, |value| {
        let sets = value.as_array_mut().into_iter().flatten();
        sets.filter_map(|set| {
            let object = set.as_object_mut()?;
            let id = object.get("id")?.as_str()?.to_string();
            let missing = take_missing_grouping(object, &dimensions)?;
            Some(dropped(Some(&id), missing))
        })
        .collect()
    })?;
    out.extend(edit_stored_json(conn, view_id, &ViewConfigKey::SearchUnitListing, |value| {
        let missing = value
            .as_object_mut()
            .and_then(|object| take_missing_grouping(object, &dimensions));
        missing.map(|m| dropped(None, m)).into_iter().collect()
    })?);
    out.extend(edit_stored_json(conn, view_id, &ViewConfigKey::SearchScopedFilters, |value| {
        let Some(ids) = value.as_array_mut() else {
            return Vec::new();
        };
        let mut missing = Vec::new();
        ids.retain(|id| {
            let Some(id) = id.as_str() else {
                return true;
            };
            let kept = dimensions.iter().any(|d| d.id.as_str() == id && d.filter);
            if !kept {
                missing.push(DroppedArtefact::ScopedFilter { view: view.to_string(), dimension: id.to_string() });
            }
            kept
        });
        missing
    })?);
    Ok(out)
}

/// Read a view's stored JSON at `key` and let `edit` remove from it what the
/// project cannot hold, returning what it removed; the value is written back
/// only when something was removed. A value that is not JSON is left for the
/// resolvers to refuse.
fn edit_stored_json(
    conn: &Connection,
    view_id: ViewId,
    key: &ViewConfigKey,
    edit: impl FnOnce(&mut serde_json::Value) -> Vec<DroppedArtefact>,
) -> Result<Vec<DroppedArtefact>, IrError> {
    let Some(json) = super::view_config::get::<String>(conn, view_id, key)? else {
        return Ok(Vec::new());
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&json) else {
        return Ok(Vec::new());
    };
    let removed = edit(&mut value);
    if !removed.is_empty() {
        write_view_config_raw(conn, view_id, &key.to_dotted(), &serde_json::to_string(&value)?)?;
    }
    Ok(removed)
}

fn apply_view(tx: &mut LifecycleTx<'_>, view: &ViewDoc) -> Result<Vec<DroppedArtefact>, IrError> {
    let view_id = super::db::ensure_view_with_name_in_conn(tx.conn(), &view.name, &view.label)?;
    // The document's rows replace the insert's defaults: a `file_driven`
    // view has no chunking, so the default one must not survive.
    tx.conn()
        .execute("DELETE FROM view_config WHERE view_id = ?1", params![view_id.0])?;

    // Plain view_config rows. The key is validated via
    // `ViewConfigKey::parse` (fail loud on a garbage/hand-corrupted key
    // rather than writing a row `read_all` would later silently drop),
    // then written with a raw upsert — deliberately not
    // `view_config::set`, which deletes a row whose value equals its
    // type's default (e.g. an empty string) and so would not round-trip
    // an exported value.
    for entry in &view.config {
        ViewConfigKey::parse(&entry.key)
            .map_err(|e| {
                IrError::UnresolvedConfigRef(format!(
                    "invalid view_config key '{}': {e}; a document written for an older format is upgraded with the configuration converter",
                    entry.key
                ))
            })?;
        write_view_config_raw(tx.conn(), view_id, &entry.key, &entry.value)?;
    }

    // Split rules: re-key path → source_file_id, then let the
    // reconstructed `ViewConfigKey` own the dotted spelling (single
    // source of truth via `to_dotted`).
    for entry in &view.split {
        let sfid = resolve_path(tx.conn(), &entry.original_path)?;
        let key = split_key_for(&entry.field, sfid)
            .ok_or_else(|| IrError::UnresolvedConfigRef(format!("unknown split field '{}'", entry.field)))?;
        write_view_config_raw(tx.conn(), view_id, &key.to_dotted(), &entry.value)?;
    }
    // A kind or chunking this build does not know, or a `file_based`
    // view without a chunking, is refused before anything derives from
    // it.
    let unit_model = super::view_config::resolve_unit_model(tx.conn(), view_id)?;
    // A finder belongs to a view whose units are chunks; the label needs a
    // page size.
    let finder = super::view_config::resolve_finder(tx.conn(), view_id)?;
    let finder_fields = super::view_config::resolve_finder_fields(tx.conn(), view_id)?;
    if unit_model != super::view_config::UnitModel::Chunks && (finder.is_some() || !finder_fields.is_empty()) {
        return Err(IrError::InvalidConfig(format!(
            "view {:?}: finder.label and finder.fields need a file-based view with chunks",
            view.name
        )));
    }
    // These keys qualify the finder, so each needs its label.
    if finder.is_none() {
        for key in [
            super::view_config::ViewConfigKey::FinderUnavailable,
            super::view_config::ViewConfigKey::FinderLayout,
            super::view_config::ViewConfigKey::FinderFreeText,
            super::view_config::ViewConfigKey::FinderViewOrderLabel,
            super::view_config::ViewConfigKey::FinderCountLabel,
        ] {
            if super::view_config::get::<String>(tx.conn(), view_id, &key)?
                .is_some_and(|value| !value.trim().is_empty())
            {
                return Err(IrError::InvalidConfig(format!(
                    "view {:?}: {} needs finder.label",
                    view.name,
                    key.to_dotted()
                )));
            }
        }
    }
    // A `view.unit_nav` other than `shown` or `hidden` is refused.
    super::view_config::resolve_unit_nav(tx.conn(), view_id)?;
    if super::view_config::resolve_search_scoped_label(tx.conn(), view_id)?.is_none()
        && super::view_config::resolve_search_scoped_result_name(tx.conn(), view_id)?.is_some()
    {
        return Err(IrError::InvalidConfig(format!(
            "view {:?}: search.scoped_result_name needs search.scoped_label",
            view.name
        )));
    }
    let dropped = drop_missing_dimension_uses(tx.conn(), view_id, &view.name)?;
    // Invalid search keys are refused before anything derives from them.
    super::view_config::resolve_published(tx.conn(), view_id)?;
    super::view_config::resolve_search_excluded(tx.conn(), view_id)?;
    super::view_config::resolve_search_segment_elements(tx.conn(), view_id)?;
    super::view_config::resolve_search_result_sets(tx.conn(), view_id)?;
    super::view_config::resolve_search_unit_listing(tx.conn(), view_id)?;
    super::view_config::resolve_search_scoped_filters(tx.conn(), view_id)?;
    super::view_config::resolve_whitespace_rules(tx.conn(), view_id)?;
    super::view_config::resolve_reference_rows(tx.conn(), view_id)?;
    super::view_config::resolve_toggles(tx.conn(), view_id)?;
    super::image_viewer::resolve_image_viewers(tx.conn(), view_id)?;

    // File bindings.
    for f in &view.files {
        let sfid = resolve_path(tx.conn(), &f.original_path)?;
        let kind = ViewFileKind::from_sql(&f.kind)?;
        super::view_files::bind_file(tx, view_id, sfid, kind, f.sort_index)?;
    }

    // Edited styles, in document order (fresh AUTOINCREMENT ids then
    // preserve the composer's `element, order_idx, id` sequence).
    for s in &view.edited_styles {
        super::view_edited_styles::insert(
            tx.conn(),
            view_id,
            &s.element,
            &s.selector,
            s.order_idx,
            &s.css_body,
            s.label_generator.as_ref(),
        )?;
    }

    // DaTEI Table definitions — before page setup, so slot bindings can
    // resolve their table by name.
    let mut table_name_to_id = HashMap::new();
    for table in &view.tables {
        let id = apply_dt_table(tx.conn(), view_id, table)?;
        table_name_to_id.insert(table.name.clone(), id);
    }

    // Band definitions. Written through the one save path, so a
    // restored grid is reachable and re-savable exactly like an
    // authored one. Nothing to write when the document carries none:
    // a view with no stored bands paints `driven_grid::default_grid`,
    // which is what "no bands" means everywhere else.
    //
    // Gated on the kind, as the save endpoint is and as
    // `page_setup::create_slot` gates a slot kind on this same path:
    // only a `file_driven` view has alignments for a band to paint, so
    // bands on any other kind are rows no printer reads and the Bands
    // tab does not show — orphan state, and a document is as able to
    // carry it as a guessed id was. Loud, like the `ViewConfigKey`
    // parse above: a hand-edited document naming the wrong view is a
    // mistake worth stopping on, not one to absorb.
    if !view.bands.is_empty() {
        let kind = super::view_config::resolve_display_unit_kind(tx.conn(), view_id)?;
        if kind != super::view_config::DisplayUnitKind::FileDriven {
            return Err(IrError::InvalidConfig(format!(
                "view `{}` carries band definitions but its display-unit kind \
                 is `{}` — bands apply only to a view whose alignments a \
                 driving file declares",
                view.name,
                kind.as_sql(),
            )));
        }
        let def = super::driven_grid::DrivenGridDef { bands: view.bands.clone() };

        super::driven_grid::save_definition(tx.conn(), view_id, &def)?;
    }

    // A document that carries no `page_setup` section still has to yield
    // a view with one, so restore lands on the same invariant as view
    // creation and the render path always finds a grid.
    match &view.page_setup {
        Some(ps) => apply_page_setup(tx.conn(), view_id, ps, &table_name_to_id)?,
        None => super::page_setup::seed_default(tx.conn(), view_id)?,
    }

    // These writers do not bump the view's cache generation themselves;
    // do it once after the view's config is rebuilt.
    tx.bump_view_cache_generation(view_id)?;
    Ok(dropped)
}

/// Raw upsert of one `view_config` row, bypassing `view_config::set`'s
/// is-default deletion so any exported value round-trips verbatim.
fn write_view_config_raw(conn: &Connection, view_id: ViewId, dotted_key: &str, value: &str) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3) \
         ON CONFLICT (view_id, key) DO UPDATE SET value = excluded.value",
        params![view_id.0, dotted_key, value],
    )?;
    Ok(())
}

/// Rebuild one table definition from its document: create the stable
/// `dt_tables` row, re-key the file set `original_path` → fresh
/// `source_file_id`, and persist rows/cells via the one save path.
fn apply_dt_table(conn: &Connection, view_id: ViewId, doc: &DtTableDoc) -> Result<super::types::DtTableId, IrError> {
    use super::dt_file_selection::DtFileSelection;
    use super::dt_tables::{self, DtTableDef};
    let selection = match &doc.files {
        None => DtFileSelection::None,
        // Only `{ all = true }` is the All sentinel. `{ all = false }` is a
        // contradiction (there is no "not all" state — that is None or a
        // subset), so reject it rather than silently reading it as All.
        Some(DtFilesDoc::All { all: true }) => DtFileSelection::All,
        Some(DtFilesDoc::All { all: false }) => {
            return Err(IrError::UnresolvedConfigRef(format!(
                "table `{}`: `files = {{ all = false }}` is not a valid file set \
                 — use `{{ all = true }}`, a `{{ paths = [...] }}` subset, or omit \
                 `files` for none",
                doc.name
            )));
        }
        Some(DtFilesDoc::Paths { paths }) => {
            let ids = paths.iter().map(|p| resolve_path(conn, p)).collect::<Result<Vec<_>, _>>()?;
            DtFileSelection::Ids(ids)
        }
    };
    let file_ids_json = selection.to_json();

    let def = DtTableDef {
        name: doc.name.clone(),
        containment_path: doc.containment_path.clone(),
        file_ids_json,
        restrict_to_current_chunk: doc.restrict_to_current_chunk,
        condition: doc.condition.clone(),
        style_json: doc.style_json.clone(),
        rows: doc.rows.clone(),
    };

    let id = dt_tables::create_table(conn, view_id, &doc.name)?;
    dt_tables::save_definition(conn, id, &def)?;
    Ok(id)
}

fn apply_page_setup(
    conn: &Connection,
    view_id: ViewId,
    ps: &PageSetupDoc,
    table_name_to_id: &HashMap<String, super::types::DtTableId>,
) -> Result<(), IrError> {
    use super::page_setup;
    use super::types::SlotKind;

    page_setup::ensure_grid(conn, view_id)?;

    // Create slots; map the document's slot name → new SlotId.
    let mut name_to_slot_id = HashMap::new();
    for slot in &ps.slots {
        let flags = page_setup::SlotFlags {
            ignore_chunk_boundaries: slot.ignore_chunk_boundaries,
            dom_equivalent: slot.dom_equivalent,
            keep_only_targets_of_chunk_refs: slot.keep_only_targets_of_chunk_refs,
            keep_only_sources_linking_to_chunk: slot.keep_only_sources_linking_to_chunk,
            unreached_entries: slot.unreached_entries,
        };
        let kind = SlotKind::from_sql(&slot.kind)?;
        let id = page_setup::create_slot(
            conn,
            view_id,
            &slot.name,
            kind,
            flags,
            &slot.picker_element,
            slot.picker_attributes_json.as_deref(),
        )?;
        // `set_slot_kind` here binds the table; the kind came from
        // `create_slot`, which gates it.
        if slot.dt_table.is_some() {
            let table_id = slot
                .dt_table
                .as_ref()
                .map(|name| {
                    table_name_to_id.get(name).copied().ok_or_else(|| {
                        IrError::UnresolvedConfigRef(format!("page-setup slot references unknown table '{name}'"))
                    })
                })
                .transpose()?;
            page_setup::set_slot_kind(conn, id, kind, table_id)?;
        }
        name_to_slot_id.insert(slot.name.clone(), id);
    }

    // Rebuild the grid one item per exported item. The grid mutation
    // API only produces even partitions and single-column border
    // shifts, so items are created as placeholders and their exact
    // `col_start`/`col_span` are written directly.
    for item in &ps.items {
        let item_id = insert_grid_item_raw(conn, view_id, item)?;
        if let Some(slot_name) = &item.slot_name {
            let slot_id = name_to_slot_id.get(slot_name).ok_or_else(|| {
                IrError::UnresolvedConfigRef(format!("page-setup item references unknown slot '{slot_name}'"))
            })?;
            page_setup::bind_item_to_slot(conn, item_id, Some(*slot_id))?;
        }
    }
    Ok(())
}

/// Insert one grid item at exact coordinates. The public page-setup API
/// cannot set arbitrary `col_start`/`col_span` in one call (it only
/// even-partitions and shifts borders by one), so the row is written
/// directly for an exact round-trip.
fn insert_grid_item_raw(
    conn: &Connection,
    view_id: ViewId,
    item: &ItemDoc,
) -> Result<super::types::GridItemId, IrError> {
    conn.execute(
        "INSERT INTO page_setup_grid_items \
         (view_id, row_index, col_start, col_span, row_span, slot_id, hideable, toggle_label) \
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7)",
        params![
            view_id.0,
            item.row_index,
            item.col_start,
            item.col_span,
            item.row_span,
            item.hideable,
            item.toggle_label.trim()
        ],
    )?;
    Ok(super::types::GridItemId(conn.last_insert_rowid()))
}
