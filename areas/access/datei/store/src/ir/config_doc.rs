//! Configuration document — the TOML serialisation of a project's
//! *configuration* state (the three-state model's middle layer).
//!
//! The document is the whole authored configuration, treated
//! atomically: [`export_config`] enumerates it out of an IR DB, and
//! [`apply_config`] wipes the configuration + derived tables and
//! rebuilds configuration from the document (a full replacement, not an
//! incremental merge — nothing from the prior state is carried over, so
//! a view or key absent from the document is absent after apply).
//! Derived state is *not* recomputed here; the caller runs the
//! derived-rebuild afterwards.
//!
//! Identity is keyed on stable handles, never numeric rowids: views by
//! their `name` slug (UNIQUE), source-file bindings and split rules by
//! `original_path` (UNIQUE), page-setup items by their slot's `name`.
//! So a rebuilt project gets fresh `view_id`s and the document still
//! resolves. A `[meta]` header stamps the schema version, the document
//! format version, and the source `project_id`; [`apply_config`]
//! refuses a document that does not match this build and target before
//! touching any state.
//!
//! The IR row/id types do not derive serde; this module owns plain
//! field DTOs so the wire format stays decoupled from row layout.

use std::collections::{HashMap, HashSet};

use datei_core::config::realisation::{LevelName, RealisationName};
use datei_core::ir::view_config::{parse_toggles, parse_view_realisations};
pub use datei_core::processing::realisation::ViewLevels;
use datei_core::processing::realisation::{analyse, view_report, RealisationFinding};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use super::driven_grid::DrivenBandDef;
use super::dt_tables::DtRowDef;
use super::error::IrError;
use super::fields::FieldType;
use super::image_viewer::ViewerOptions;
use super::schema::SCHEMA_VERSION;
use super::toc::TocRole;
use super::types::{PointerConfig, SourceFileId, UnreachedEntries, ViewId, WhitespaceConfig};
// ===== Split-key ⇄ field-name mapping ==================================
//
// The four per-file split leaves and their `ViewConfigKey` variants are
// mapped here in one place, in both directions, so the canonical
// spelling stays owned by `ViewConfigKey` (via `to_dotted`) rather than
// re-hardcoded at each boundary.
use super::view_config::ViewConfigKey;
use crate::config::LabelGenerator;
use crate::files::LogicalPath;
use crate::processing::definition_validate;
use crate::processing::dt_value::{parse_value_json, DtValuePart, IiifImageSpec};

/// Layout version of the TOML document itself, independent of the DB
/// `SCHEMA_VERSION`. Bump when the document structure changes in a way
/// the DB schema does not. In format 14 every file path a document holds
/// is logical, relative to the edition's root; its selectors use the
/// `tei-` and `datei-` names of the rendered edition; a view may name its
/// driving file and the project its TOCs and image maps, by logical path;
/// a whitespace rule's `unless_next` is a list of conditions; the
/// project's whitespace configuration holds `honour_xml_space`,
/// `content_model` and `override` entries; a view may list its image
/// viewers (`view.image_viewers`) and the project may set
/// `[project.image_viewer]`. Format 15 adds the project `realisation`
/// section, the view `view.realisation` key and the toggle option `levels`.
///
/// [`ConfigDoc::parse`] enforces it.
pub const CONFIG_FORMAT_VERSION: u32 = 15;

// ===== Document DTOs ===================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigDoc {
    pub meta: ConfigMeta,
    pub project: ProjectDoc,
    #[serde(default)]
    pub views: Vec<ViewDoc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigMeta {
    pub schema_version: u32,
    pub config_format_version: u32,
    pub project_id: String,
    /// The DSP Shortcode the project is published under; absent means none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcode: Option<String>,
}

/// The two version keys of `[meta]`, the only part of a document read
/// before its format is known.
#[derive(Deserialize)]
struct VersionProbe {
    meta: VersionKeys,
}

#[derive(Deserialize)]
struct VersionKeys {
    schema_version: u32,
    config_format_version: u32,
}

fn ensure_versions(schema: u32, format: u32) -> Result<(), IrError> {
    if schema != SCHEMA_VERSION || format != CONFIG_FORMAT_VERSION {
        return Err(IrError::ConfigVersionMismatch {
            found_schema: schema,
            expected_schema: SCHEMA_VERSION,
            found_format: format,
            expected_format: CONFIG_FORMAT_VERSION,
        });
    }
    Ok(())
}

/// The stored search profile alone, read before the whole document; the
/// fields are read only to be refused.
#[derive(Deserialize)]
#[allow(dead_code)]
struct ProfileProbe {
    #[serde(default)]
    project: ProfileProject,
}

#[derive(Default, Deserialize)]
#[allow(dead_code)]
struct ProfileProject {
    #[serde(default)]
    search_profile: Option<crate::ir::search_profile::SearchProfile>,
}

/// Refuse a profile with a key or rule kind this format does not define,
/// naming it and pointing to the converter, which lifts what an older format
/// held there.
fn check_profile(text: &str) -> Result<(), IrError> {
    toml::from_str::<ProfileProbe>(text).map(drop).map_err(|e| {
        IrError::InvalidConfig(format!(
            "project.search_profile: {e}; a profile written for an older format is upgraded with the configuration converter"
        ))
    })
}

impl ConfigDoc {
    /// Read a configuration document. The `[meta]` versions are checked
    /// first, so a document of another format is refused as a version
    /// mismatch; only then is the whole document read, and a key the
    /// format does not define is refused by name. Project identity
    /// ([`ConfigMeta::ensure_compatible`]) and [`validate_definitions`]
    /// are separate steps its callers run.
    pub fn parse(text: &str) -> Result<ConfigDoc, IrError> {
        let probe: VersionProbe = toml::from_str(text)?;
        ensure_versions(probe.meta.schema_version, probe.meta.config_format_version)?;
        check_profile(text)?;
        Ok(toml::from_str(text)?)
    }
}

impl ConfigMeta {
    /// Refuse a document that does not match this build's schema /
    /// document format, or that was exported from a different project.
    /// Called before any state is touched — a restore runs it before the
    /// irreversible snapshot file-swap so a mismatched TOML aborts while
    /// the live DB is still intact.
    pub fn ensure_compatible(&self, target_project_id: &str) -> Result<(), IrError> {
        ensure_versions(self.schema_version, self.config_format_version)?;
        if self.project_id != target_project_id {
            return Err(IrError::ConfigProjectMismatch {
                found: self.project_id.clone(),
                expected: target_project_id.to_string(),
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDoc {
    pub pointer_config: PointerConfig,
    pub whitespace_config: WhitespaceConfig,
    #[serde(default)]
    pub adopted_fonts: Vec<String>,
    pub publisher_levels: bool,
    /// The heading of the search's built-in view filter; absent means "View".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_filter_label: Option<String>,
    /// The stored search profile; absent means the shipped default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_profile: Option<crate::ir::search_profile::SearchProfile>,
    /// The project's search dimensions, in list order; absent means none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_dimensions: Vec<crate::ir::search_dimensions::Dimension>,
    /// The project's registers; absent means none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub registers: Vec<crate::ir::registers::Register>,
    /// The project's realisations; absent means none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub realisation: Vec<datei_core::config::realisation::Realisation>,
    /// The edition header's links, in order; absent means the presenter's
    /// default header.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header: Vec<crate::ir::header::HeaderEntry>,
    /// The project's TOCs; absent means none. Each names the logical path
    /// of its file, a loaded artefact under the project's `files/`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tocs: Vec<TocDoc>,
    /// The project's image maps; absent means none. Each names the logical
    /// path of its map file, a loaded artefact like a TOC.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_maps: Vec<ImageMapDoc>,
    /// The project's image-viewer options (`[project.image_viewer]`), kept
    /// as a raw table and read into `ViewerOptions` by
    /// [`validate_definitions`], which refuses an unknown key or an invalid
    /// value; a view viewer's own `options` go over them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_viewer: Option<toml::Table>,
    /// The project's chrome theme (`[project.theme]`), kept as a raw table
    /// so a malformed field never fails the parse of the whole
    /// configuration; `chrome_theme::validate` checks it field by field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<toml::Table>,
    /// The words of the presenter's controls (`[project.ui_labels]`);
    /// absent means the English defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_labels: Option<crate::ir::ui_labels::UiLabels>,
}

/// One TOC the project names: its handle, where it shows, and the
/// logical path of its file under the project's `files/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TocDoc {
    pub name: String,
    pub role: TocRole,
    #[serde(with = "crate::files::logical_path_serde")]
    pub path: LogicalPath,
}

/// One image map the project names: its handle and the logical path of
/// its file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageMapDoc {
    pub name: String,
    #[serde(with = "crate::files::logical_path_serde")]
    pub path: LogicalPath,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewDoc {
    /// On-disk slug (`views.name`, UNIQUE) — the view's stable handle.
    pub name: String,
    pub label: String,
    /// The logical path of the driving file this file-driven view uses,
    /// a loaded artefact under the project's `files/`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::files::logical_path_serde::option"
    )]
    pub driving_file: Option<LogicalPath>,
    /// Non-split `view_config` rows as `(dotted-key, raw-value)`.
    #[serde(default)]
    pub config: Vec<ConfigEntryDoc>,
    /// Per-file split rules, keyed by `original_path` instead of the
    /// volatile `source_file_id` the DB key embeds.
    #[serde(default)]
    pub split: Vec<SplitEntryDoc>,
    #[serde(default)]
    pub files: Vec<FileBindingDoc>,
    #[serde(default)]
    pub edited_styles: Vec<EditedStyleDoc>,
    /// DaTEI Table definitions. Applied before `page_setup` so slot
    /// bindings can resolve their table by name.
    #[serde(default)]
    pub tables: Vec<DtTableDoc>,
    /// Band definitions for a `file_driven` view — how it paints the
    /// alignments its driving file declares.
    ///
    /// The view's `driving_file` names the artefact by logical path; its
    /// bytes are a loaded artefact (the Configurator's `state-model.md`, dsp-incubator), and the
    /// grid it produces is a function of (artefact x corpus). What an operator
    /// authored *about* that grid is configuration, and is what this
    /// carries.
    ///
    /// A band's per-column entries are positional, against an axis the
    /// driving file sizes — so they restore against whatever axis the
    /// re-loaded file declares, exactly as they behave across a
    /// re-load. Empty for every other view kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<DrivenBandDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_setup: Option<PageSetupDoc>,
    /// Every chunk's label and order, as the operator left them. Layer B
    /// is derived, but a relabel or a reorder is an edit no preset
    /// reproduces, so it travels here and is reapplied after the derived
    /// rebuild (`pipeline::reapply_chunk_state`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chunks: Vec<ChunkDoc>,
}

/// One chunk's label and order, keyed by its root node's durable id
/// within its file — handles a reload and a restore both keep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChunkDoc {
    pub original_path: String,
    pub durable_id: String,
    pub order_index: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigEntryDoc {
    pub key: String,
    pub value: String,
}

/// A `split_config.<source_file_id>.<field>` row, re-keyed on the
/// file's `original_path`. `field` is one of `mode`, `split_element`,
/// `split_path`, `split_element_attributes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplitEntryDoc {
    pub original_path: String,
    pub field: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileBindingDoc {
    pub original_path: String,
    pub kind: String,
    pub sort_index: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditedStyleDoc {
    pub element: String,
    pub selector: String,
    pub order_idx: i64,
    pub css_body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_generator: Option<LabelGenerator>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageSetupDoc {
    #[serde(default)]
    pub slots: Vec<SlotDoc>,
    #[serde(default)]
    pub items: Vec<ItemDoc>,
}

/// A table's data-source file set in the document — the tri-state
/// [`DtFileSelection`](super::dt_file_selection::DtFileSelection),
/// re-keyed on `original_path` for the subset case.
///
/// TOML shapes: absent = None; `files = { all = true }` = All; `files =
/// { paths = ["a.xml", …] }` = subset. Untagged so `{ all = true }` and
/// `{ paths = [...] }` distinguish themselves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DtFilesDoc {
    All { all: bool },
    Paths { paths: Vec<String> },
}

/// A DaTEI Table definition, keyed on its `name` (UNIQUE per view) —
/// the stable handle slot bindings and re-application resolve against
/// (rowids are fresh after apply). File references are re-keyed on
/// `original_path`, mirroring [`FileBindingDoc`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DtTableDoc {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containment_path: Option<String>,
    /// The table's data-source file set. Absent = None (no files);
    /// `{ all = true }` = every bound TEI file; `{ paths = [...] }` = a
    /// subset by `original_path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<DtFilesDoc>,
    pub restrict_to_current_chunk: bool,
    pub condition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_json: Option<String>,
    /// Rows are the storage type: only the table's own file references
    /// need re-keying on `original_path`, and nothing below the table
    /// carries an id, so the definition types serialise unchanged into
    /// the document.
    #[serde(default)]
    pub rows: Vec<DtRowDef>,
}

fn default_slot_kind() -> String {
    "text".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlotDoc {
    /// Local key within the view — item bindings reference this.
    pub name: String,
    /// The `page_setup_slots.kind` value.
    #[serde(default = "default_slot_kind")]
    pub kind: String,
    /// For a `table`-kind slot: the referenced table's `name` (rowids
    /// are fresh after apply, so the doc carries the stable handle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dt_table: Option<String>,
    pub ignore_chunk_boundaries: bool,
    pub dom_equivalent: bool,
    pub keep_only_targets_of_chunk_refs: bool,
    pub keep_only_sources_linking_to_chunk: bool,
    #[serde(default)]
    pub unreached_entries: UnreachedEntries,
    pub picker_element: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picker_attributes_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemDoc {
    pub row_index: u32,
    pub col_start: u32,
    pub col_span: u32,
    #[serde(default = "default_row_span", skip_serializing_if = "is_one")]
    pub row_span: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_name: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hideable: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub toggle_label: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn default_row_span() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

/// The document field name for a split-config key, or `None` if `key`
/// is not a `SplitConfig*` variant.
fn split_field_name(key: &ViewConfigKey) -> Option<&'static str> {
    match key {
        ViewConfigKey::SplitConfigMode { .. } => Some("mode"),
        ViewConfigKey::SplitConfigSplitElement { .. } => Some("split_element"),
        ViewConfigKey::SplitConfigSplitPath { .. } => Some("split_path"),
        ViewConfigKey::SplitConfigSplitElementAttributes { .. } => Some("split_element_attributes"),
        _ => None,
    }
}

/// The `ViewConfigKey` variant for a document split field, or `None` if
/// `field` is not a recognised split leaf. Inverse of
/// [`split_field_name`].
pub fn split_key_for(field: &str, source_file_id: SourceFileId) -> Option<ViewConfigKey> {
    match field {
        "mode" => Some(ViewConfigKey::SplitConfigMode { source_file_id }),
        "split_element" => Some(ViewConfigKey::SplitConfigSplitElement { source_file_id }),
        "split_path" => Some(ViewConfigKey::SplitConfigSplitPath { source_file_id }),
        "split_element_attributes" => Some(ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id }),
        _ => None,
    }
}

// ===== Export ==========================================================

/// Enumerate a project's configuration state into a [`ConfigDoc`].
/// Read-only.
///
/// `view_config` rows whose key `ViewConfigKey::parse` does not
/// recognise are skipped (`read_all` logs and drops them), so an
/// unrecognised key is not carried into the document — and therefore
/// would be absent after a subsequent apply.
pub fn export_config(conn: &Connection, project_id: &str) -> Result<ConfigDoc, IrError> {
    let meta = ConfigMeta {
        schema_version: SCHEMA_VERSION,
        config_format_version: CONFIG_FORMAT_VERSION,
        project_id: project_id.to_string(),
        shortcode: super::IrDb::get_shortcode_in_conn(conn)?.map(|s| s.to_string()),
    };

    use super::IrDb;
    let project = ProjectDoc {
        pointer_config: IrDb::get_pointer_config_in_conn(conn)?,
        whitespace_config: IrDb::get_whitespace_config_in_conn(conn)?,
        adopted_fonts: IrDb::get_adopted_fonts_in_conn(conn)?,
        publisher_levels: IrDb::get_publisher_levels_enabled_in_conn(conn)?,
        view_filter_label: IrDb::get_view_filter_label_in_conn(conn)?,
        search_profile: IrDb::get_stored_search_profile_in_conn(conn)?,
        search_dimensions: IrDb::get_search_dimensions_in_conn(conn)?,
        registers: super::registers::read(conn)?,
        realisation: IrDb::get_realisations_in_conn(conn)?,
        header: super::header::read(conn)?,
        tocs: export_tocs(conn)?,
        image_maps: super::image_map::list(conn)?
            .into_iter()
            .map(|m| Ok(ImageMapDoc { name: m.name, path: LogicalPath::new(&m.original_path)? }))
            .collect::<Result<_, IrError>>()?,
        image_viewer: super::image_viewer::stored_project_options(conn)?
            .map(toml::Table::try_from)
            .transpose()?,
        theme: IrDb::get_theme_toml_in_conn(conn)?
            .map(|theme| toml::from_str(&theme))
            .transpose()?,
        ui_labels: Some(super::ui_labels::read(conn)?).filter(|labels| *labels != Default::default()),
    };

    let id_to_path = source_file_id_to_path(conn)?;

    let mut views = Vec::new();
    for (view_id, name, label) in list_views_with_name(conn)? {
        views.push(export_view(conn, view_id, name, label, &id_to_path)?);
    }

    Ok(ConfigDoc { meta, project, views })
}

fn export_view(
    conn: &Connection,
    view_id: ViewId,
    name: String,
    label: String,
    id_to_path: &HashMap<i64, String>,
) -> Result<ViewDoc, IrError> {
    let mut config = Vec::new();
    let mut split = Vec::new();
    for (key, value) in super::view_config::read_all(conn, view_id)? {
        match split_entry_from_key(&key, &value, id_to_path)? {
            Some(entry) => split.push(entry),
            None => config.push(ConfigEntryDoc { key: key.to_dotted(), value }),
        }
    }

    let files = super::view_files::list_bindings(conn, view_id)?
        .into_iter()
        .map(|b| {
            let original_path = path_for_id(id_to_path, b.source_file_id)?;
            Ok(FileBindingDoc {
                original_path,
                kind: b.kind.as_sql().to_string(),
                sort_index: b.sort_index,
            })
        })
        .collect::<Result<Vec<_>, IrError>>()?;

    let edited_styles = super::view_edited_styles::list_for_view(conn, view_id)?
        .into_iter()
        .map(|s| EditedStyleDoc {
            element: s.element,
            selector: s.selector,
            order_idx: s.order_idx,
            css_body: s.css_body,
            label_generator: s.label_generator,
        })
        .collect();

    let tables = export_dt_tables(conn, view_id, id_to_path)?;
    let page_setup = export_page_setup(conn, view_id)?;
    // Only what the operator saved. A view with no stored bands paints
    // `driven_grid::default_grid`, and writing that into the document
    // would make the default indistinguishable from a choice to match
    // it — the same reason `get_definition` returns `None` rather than
    // the default.
    let bands = super::driven_grid::get_definition(conn, view_id)?
        .map(|def| def.bands)
        .unwrap_or_default();
    let chunks = export_chunks(conn, view_id)?;
    let driving_file = super::driving_file::get_registry(conn, view_id)?
        .map(|row| LogicalPath::new(&row.original_path))
        .transpose()?;

    Ok(ViewDoc {
        name,
        label,
        driving_file,
        config,
        split,
        files,
        edited_styles,
        tables,
        bands,
        page_setup,
        chunks,
    })
}

/// Every loaded TOC, by name, with where it shows and the logical path
/// it was loaded from.
fn export_tocs(conn: &Connection) -> Result<Vec<TocDoc>, IrError> {
    let mut stmt = conn.prepare("SELECT name, role = 'landing', original_path FROM toc ORDER BY name")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (name, landing, path) = row?;
        let role = if landing { TocRole::Landing } else { TocRole::Panel };
        out.push(TocDoc { name, role, path: LogicalPath::new(&path)? });
    }
    Ok(out)
}

/// Every chunk's order and label, in the view's order. A chunk whose
/// root has no durable id has no handle that survives the restore, so
/// it is left out.
fn export_chunks(conn: &Connection, view_id: ViewId) -> Result<Vec<ChunkDoc>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT sf.original_path, n.durable_id, o.order_index, l.label \
         FROM chunk_orders o \
         JOIN nodes n ON n.id = o.root_node_id \
         JOIN source_files sf ON sf.id = n.source_file_id \
         LEFT JOIN chunk_labels l \
           ON l.view_id = o.view_id AND l.root_node_id = o.root_node_id \
         WHERE o.view_id = ?1 AND n.durable_id IS NOT NULL \
         ORDER BY o.order_index",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| {
        Ok(ChunkDoc {
            original_path: r.get(0)?,
            durable_id: r.get(1)?,
            order_index: r.get(2)?,
            label: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn export_dt_tables(
    conn: &Connection,
    view_id: ViewId,
    id_to_path: &HashMap<i64, String>,
) -> Result<Vec<DtTableDoc>, IrError> {
    let mut out = Vec::new();
    for table in super::dt_tables::list_tables(conn, view_id)? {
        let def = super::dt_tables::get_definition(conn, table.id)?
            .ok_or(IrError::Invariant("dt_tables row vanished during export"))?;

        // Re-key the file set on `original_path` (rowids are volatile).
        // Tri-state: None → absent, All → `{ all = true }`, subset → paths.
        use super::dt_file_selection::DtFileSelection;
        let files = match DtFileSelection::from_json(def.file_ids_json.as_deref()) {
            DtFileSelection::None => None,
            DtFileSelection::All => Some(DtFilesDoc::All { all: true }),
            DtFileSelection::Ids(ids) => Some(DtFilesDoc::Paths {
                paths: ids
                    .into_iter()
                    .map(|id| path_for_id(id_to_path, id))
                    .collect::<Result<Vec<_>, _>>()?,
            }),
        };

        out.push(DtTableDoc {
            name: def.name,
            containment_path: def.containment_path,
            files,
            restrict_to_current_chunk: def.restrict_to_current_chunk,
            condition: def.condition,
            style_json: def.style_json,
            rows: def.rows,
        });
    }
    Ok(out)
}

/// If `key` is a `SplitConfig*` variant, produce a path-keyed
/// [`SplitEntryDoc`]; otherwise `None` (the caller keeps it as a plain
/// dotted entry).
fn split_entry_from_key(
    key: &super::view_config::ViewConfigKey,
    value: &str,
    id_to_path: &HashMap<i64, String>,
) -> Result<Option<SplitEntryDoc>, IrError> {
    let Some(field) = split_field_name(key) else {
        return Ok(None);
    };
    // Every SplitConfig* variant carries a source_file_id; recover it.
    let sfid = split_source_file_id(key).expect("split key carries a source_file_id");
    Ok(Some(SplitEntryDoc {
        original_path: path_for_id(id_to_path, sfid)?,
        field: field.to_string(),
        value: value.to_string(),
    }))
}

/// The `source_file_id` carried by a `SplitConfig*` key, or `None`.
fn split_source_file_id(key: &ViewConfigKey) -> Option<SourceFileId> {
    match key {
        ViewConfigKey::SplitConfigMode { source_file_id }
        | ViewConfigKey::SplitConfigSplitElement { source_file_id }
        | ViewConfigKey::SplitConfigSplitPath { source_file_id }
        | ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id } => Some(*source_file_id),
        _ => None,
    }
}

fn export_page_setup(conn: &Connection, view_id: ViewId) -> Result<Option<PageSetupDoc>, IrError> {
    if super::page_setup::get_grid(conn, view_id)?.is_none() {
        return Ok(None);
    }
    let slots = super::page_setup::list_slots(conn, view_id)?;
    // Re-key item bindings on the stable slot name.
    let slot_id_to_name: HashMap<i64, String> = slots.iter().map(|s| (s.id.0, s.name.clone())).collect();
    // Re-key table bindings on the stable table name.
    let table_id_to_name: HashMap<i64, String> = super::dt_tables::list_tables(conn, view_id)?
        .into_iter()
        .map(|t| (t.id.0, t.name))
        .collect();

    let slot_docs = slots
        .into_iter()
        .map(|s| SlotDoc {
            name: s.name,
            kind: s.kind.as_sql().to_string(),
            dt_table: s.dt_table_id.and_then(|tid| table_id_to_name.get(&tid.0).cloned()),
            ignore_chunk_boundaries: s.ignore_chunk_boundaries,
            dom_equivalent: s.dom_equivalent,
            keep_only_targets_of_chunk_refs: s.keep_only_targets_of_chunk_refs,
            keep_only_sources_linking_to_chunk: s.keep_only_sources_linking_to_chunk,
            unreached_entries: s.unreached_entries,
            picker_element: s.picker_element,
            picker_attributes_json: s.picker_attributes_json,
        })
        .collect();

    let items = super::page_setup::list_grid_items(conn, view_id)?
        .into_iter()
        .map(|it| ItemDoc {
            row_index: it.row_index,
            col_start: it.col_start,
            col_span: it.col_span,
            row_span: it.row_span,
            slot_name: it.slot_id.and_then(|sid| slot_id_to_name.get(&sid.0).cloned()),
            hideable: it.hideable,
            toggle_label: it.toggle_label,
        })
        .collect();

    Ok(Some(PageSetupDoc { slots: slot_docs, items }))
}

// ===== Apply (wipe-and-rebuild) ========================================

/// What a configuration's realisation declaration leaves wanting, and the
/// levels diplomatic search finds in each realisation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RealisationReport {
    pub findings: Vec<RealisationFinding>,
    pub diplomatic: Vec<(RealisationName, Vec<LevelName>)>,
    /// The level each view shows per realisation with no toggle deciding:
    /// the view's setting, else the project's, else none.
    pub levels_without_toggles: Vec<(String, ViewLevels)>,
}

/// Analyse the document's realisations. Pure over the parsed document, so
/// a restore reports the same findings an apply does.
pub fn realisation_report(doc: &ConfigDoc) -> RealisationReport {
    let declaration = analyse(&doc.project.realisation);
    let diplomatic = declaration
        .realisations
        .iter()
        .map(|r| (r.name().clone(), r.diplomatic().to_vec()))
        .collect();
    let mut findings = Vec::new();
    let mut levels_without_toggles = Vec::new();
    for view in &doc.views {
        let value_of = |key: ViewConfigKey| view.config.iter().find(|e| e.key == key.to_dotted()).map(|e| &e.value);
        // Malformed JSON reads as absent here: apply refuses it before a
        // report is made.
        let settings = value_of(ViewConfigKey::ViewRealisation)
            .and_then(|json| parse_view_realisations(&view.name, json).ok())
            .unwrap_or_default();
        let toggles = value_of(ViewConfigKey::ViewToggles).and_then(|json| parse_toggles(&view.name, json).ok());
        let (view_findings, levels) = view_report(&declaration, &view.name, &settings, toggles.as_deref());
        findings.extend(view_findings);
        if !declaration.realisations.is_empty() {
            levels_without_toggles.push((view.name.clone(), levels));
        }
    }
    let mut all = declaration.findings;
    all.extend(findings);
    RealisationReport { findings: all, diplomatic, levels_without_toggles }
}

/// Refuse a document whose table or band definitions the authoring
/// surface would refuse.
///
/// Pure over the parsed document — no `Connection` — so a restore runs
/// it beside [`ConfigMeta::ensure_compatible`], ahead of its snapshot
/// file-swap. [`apply_config`] calls it too.
pub fn validate_definitions(doc: &ConfigDoc) -> Result<(), IrError> {
    super::search_dimensions::validate(&doc.project.search_dimensions)?;
    if let Some(label) = &doc.project.view_filter_label {
        let label = label.trim();
        if label.is_empty() {
            return Err(IrError::InvalidConfig("project: view_filter_label is empty".into()));
        }
        for d in &doc.project.search_dimensions {
            if d.name.trim().eq_ignore_ascii_case(label) {
                return Err(IrError::InvalidConfig(format!(
                    "search dimensions: dimension {:?}: name {:?} is the configured \
                     view_filter_label",
                    d.id.as_str(),
                    d.name
                )));
            }
        }
    }
    datei_core::processing::realisation::validate(&doc.project.realisation).map_err(IrError::RealisationInvalid)?;
    let views: Vec<&str> = doc.views.iter().map(|v| v.name.as_str()).collect();
    super::registers::validate(&doc.project.registers, &views)?;
    let header_views: Vec<(&str, bool)> = doc
        .views
        .iter()
        .map(|v| {
            let published = v
                .config
                .iter()
                .any(|e| e.key == ViewConfigKey::ViewPublished.to_dotted() && e.value == "true");
            (v.name.as_str(), published)
        })
        .collect();
    super::header::validate(&doc.project.header, &header_views)?;
    if let Some(labels) = &doc.project.ui_labels {
        super::ui_labels::validate(labels)?;
    }
    // Each field id and the first view that gave it a type.
    let mut field_types: HashMap<String, (FieldType, &str)> = HashMap::new();
    let mut toc_names: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut landing: Option<&str> = None;
    for toc in &doc.project.tocs {
        if !toc_names.insert(toc.name.as_str()) {
            return Err(IrError::InvalidConfig(format!("toc `{}`: two tocs share this name", toc.name)));
        }
        if toc.role == TocRole::Landing {
            if let Some(first) = landing {
                return Err(IrError::InvalidConfig(format!(
                    "tocs `{first}` and `{}` both have role landing; a project has at most one",
                    toc.name
                )));
            }
            landing = Some(toc.name.as_str());
        }
    }
    let project_viewer_options = match &doc.project.image_viewer {
        Some(table) => super::image_viewer::options_from_table(table)?,
        None => ViewerOptions::default(),
    };
    let mut image_map_names = std::collections::HashSet::new();
    for map in &doc.project.image_maps {
        if !image_map_names.insert(map.name.as_str()) {
            return Err(IrError::InvalidConfig(format!(
                "image map `{}`: two image maps share this name",
                map.name
            )));
        }
    }
    for view in &doc.views {
        if view.driving_file.is_some() {
            let file_driven = view.config.iter().any(|e| {
                e.key == ViewConfigKey::ViewDisplayUnitKind.to_dotted()
                    && e.value == super::view_config::DisplayUnitKind::FileDriven.as_sql()
            });
            if !file_driven {
                return Err(IrError::InvalidConfig(format!(
                    "view `{}`: a driving_file needs view.display_unit_kind = file_driven",
                    view.name
                )));
            }
        }
        let mut toggles = Vec::new();
        let mut view_realisations = datei_core::config::realisation::ViewRealisations::new();
        let mut viewers = Vec::new();
        // A grouping naming a dimension the project lacks is dropped on
        // apply; one that is not well-formed is refused.
        for entry in &view.config {
            if entry.key == ViewConfigKey::SearchResultSets.to_dotted() {
                super::search_result_sets::parse_syntax(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::SearchUnitListing.to_dotted() {
                super::search_dimensions::parse_unit_listing_syntax(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::WhitespaceRules.to_dotted() {
                super::view_config::parse_whitespace_rules_syntax(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::LinksEntities.to_dotted() {
                super::view_config::parse_entity_link_elements_syntax(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::ViewPopoverSlots.to_dotted() {
                super::view_config::parse_popover_slots(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::ViewImageViewers.to_dotted() {
                viewers =
                    super::image_viewer::validate_image_viewers(&view.name, &entry.value, &project_viewer_options)?;
            } else if entry.key == ViewConfigKey::ViewToggles.to_dotted() {
                toggles = super::view_config::parse_toggles(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::ViewRealisation.to_dotted() {
                view_realisations = super::view_config::parse_view_realisations(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::ViewColumnControlCss.to_dotted() {
                crate::processing::css_root_url::ensure_none(&entry.value)
                    .map_err(|e| IrError::InvalidConfig(format!("view `{}`: column control CSS {e}", view.name)))?;
            } else if entry.key == ViewConfigKey::LinksReferences.to_dotted() {
                super::view_config::parse_reference_rows_syntax(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::SearchScopedFilters.to_dotted() {
                super::search_dimensions::parse_scoped_filters_syntax(&view.name, &entry.value)?;
            } else if entry.key == ViewConfigKey::FinderFields.to_dotted() {
                let fields = super::fields::parse_fields_syntax(&view.name, &entry.value)?;
                for field in fields {
                    match field_types.get(&field.id) {
                        Some((first_type, first_view)) if *first_type != field.field_type => {
                            return Err(IrError::InvalidConfig(format!(
                                "field {:?} has type {} in view {first_view:?} and type {} \
                                 in view {:?}: one id has one type across views",
                                field.id, first_type, field.field_type, view.name
                            )));
                        }
                        Some(_) => {}
                        None => {
                            field_types.insert(field.id, (field.field_type, view.name.as_str()));
                        }
                    }
                }
            }
        }
        super::view_config::check_realisation_bindings(
            &view.name,
            &doc.project.realisation,
            &toggles,
            &view_realisations,
        )?;
        for style in &view.edited_styles {
            crate::processing::toggles::split_state_prefix(&toggles, &style.selector).map_err(|e| {
                IrError::InvalidConfig(format!("view `{}`, selector `{}`: {e}", view.name, style.selector))
            })?;
            crate::processing::css_root_url::ensure_none(&style.css_body).map_err(|e| {
                IrError::InvalidConfig(format!("view `{}`, selector `{}`: {e}", view.name, style.selector))
            })?;
        }
        // The whole view's tables in one call: a duplicate name is found
        // across the set.
        //
        // The document's own shape, before the file set is re-keyed —
        // expressions and names, which the re-keying does not touch.
        let defs: Vec<super::dt_tables::DtTableDef> = view
            .tables
            .iter()
            .map(|table| super::dt_tables::DtTableDef {
                name: table.name.clone(),
                containment_path: table.containment_path.clone(),
                file_ids_json: None,
                restrict_to_current_chunk: table.restrict_to_current_chunk,
                condition: table.condition.clone(),
                style_json: table.style_json.clone(),
                rows: table.rows.clone(),
            })
            .collect();
        let findings = definition_validate::dt_validate_tables(&defs);
        if let Some(first) = findings.first() {
            let name = defs.get(first.table_index).map(|d| d.name.as_str()).unwrap_or_default();
            return Err(IrError::InvalidConfig(format!(
                "table `{}`: {}",
                name,
                definition_validate::summarise(findings.iter().map(|f| f.message.clone())),
            )));
        }

        if !view.bands.is_empty() {
            let def = super::driven_grid::DrivenGridDef { bands: view.bands.clone() };
            let findings = definition_validate::driven_validate_bands(&def);
            if !findings.is_empty() {
                return Err(IrError::InvalidConfig(format!(
                    "view `{}`: {}",
                    view.name,
                    definition_validate::summarise(findings.into_iter().map(|f| f.message)),
                )));
            }
        }

        validate_image_specs(view, &viewers)?;
        if let Some(ps) = &view.page_setup {
            for slot in &ps.slots {
                super::page_setup::validate_name("slot", &slot.name)?;
            }
            validate_grid_spans(&view.name, &ps.items)?;
        }
    }
    Ok(())
}

/// Refuse an element field `elements.{name}.iiif_image` that does not parse
/// or that its spec refuses, and a thumbnail or link of such a field, a
/// table cell or a band that targets a viewer the view lacks, naming the
/// view and the viewer. A target is resolved within its view's
/// `view.image_viewers` ([`crate::viewer::iiif_image::TriggerContext`]), so
/// a name none of them carries would only ever paint plain links.
fn validate_image_specs(view: &ViewDoc, declared: &[super::image_viewer::ImageViewerDoc]) -> Result<(), IrError> {
    let viewers: HashSet<&str> = declared.iter().map(|viewer| viewer.name.as_str()).collect();
    let cells = view
        .tables
        .iter()
        .flat_map(|table| &table.rows)
        .flat_map(|row| &row.cells)
        .chain(view.bands.iter().flat_map(|band| band.cells.iter().chain(&band.default_cell)));
    for entry in &view.config {
        if let Ok(ViewConfigKey::ElementScalar { name, field }) = ViewConfigKey::parse(&entry.key) {
            if field == super::view_config::ELEMENT_IIIF_IMAGE_FIELD {
                let spec = super::view_config::parse_element_iiif_image(&view.name, &name, &entry.value)?;
                refuse_unknown_viewer(&view.name, &spec, &viewers)?;
            }
        }
    }
    for cell in cells {
        let Some(parts) = cell.value_json.as_deref().and_then(|json| parse_value_json(json).ok()) else {
            continue;
        };
        for part in &parts {
            if let DtValuePart::IiifImage(spec) = part {
                refuse_unknown_viewer(&view.name, spec, &viewers)?;
            }
        }
    }
    Ok(())
}

fn refuse_unknown_viewer(view_name: &str, spec: &IiifImageSpec, viewers: &HashSet<&str>) -> Result<(), IrError> {
    match spec.viewer() {
        Some(name) if !viewers.contains(name) => Err(IrError::InvalidConfig(format!(
            "view `{view_name}`: a thumbnail or link targets the viewer `{name}`, which the view does not have"
        ))),
        _ => Ok(()),
    }
}

/// Refuse a grid that breaks the coverage rule, naming the view.
fn validate_grid_spans(view_name: &str, items: &[ItemDoc]) -> Result<(), IrError> {
    let cells: Vec<_> = items
        .iter()
        .map(|i| (i.row_index, i.col_start, i.col_span, i.row_span))
        .collect();
    super::page_setup::check_coverage(&cells)
        .map_err(|msg| IrError::InvalidConfig(format!("view `{view_name}`: {msg}")))
}

/// What [`apply_config`] removed. A loaded artefact is loaded from its
/// file, never from the document (see the Configurator's `state-model.md`, dsp-incubator),
/// so an apply that wipes the views takes it with it; the caller reports
/// it so the operator can load it again. A search dimension or grouping
/// the project cannot hold is dropped from the document as it is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DroppedArtefact {
    /// A view's driving file, as its registry row recorded it:
    /// `original_path` is its logical path under the project's `files/`.
    DrivingFile { view: String, original_path: String, content_hash: String },
    /// A table of contents, under the name it was loaded as; `landing`
    /// when it was the project's landing TOC. `original_path` is its
    /// logical path under the project's `files/`.
    Toc {
        name: String,
        landing: bool,
        original_path: String,
        content_hash: String,
    },
    /// An image map, under the name it was loaded as. `original_path` is
    /// its logical path; `content_hash` covers it and its tables.
    ImageMap { name: String, original_path: String, content_hash: String },
    /// A search dimension whose element, or whose attribute on that element,
    /// occurs in none of the project's loaded nodes.
    Dimension { id: String, element: String, attribute: Option<String> },
    /// A grouping naming a dimension the project does not have; `listing` is
    /// the result set's id, `None` for the view's unit listing.
    Grouping { view: String, listing: Option<String>, dimension: String },
    /// A filter of a view-scoped search naming a dimension that is not a
    /// filter dimension of the project.
    ScopedFilter { view: String, dimension: String },
}

impl DroppedArtefact {
    /// Whether the operator loads this artefact again, as opposed to
    /// configuring the project anew.
    pub fn needs_loading(&self) -> bool {
        match self {
            DroppedArtefact::DrivingFile { .. } | DroppedArtefact::Toc { .. } | DroppedArtefact::ImageMap { .. } => {
                true
            }
            DroppedArtefact::Dimension { .. }
            | DroppedArtefact::Grouping { .. }
            | DroppedArtefact::ScopedFilter { .. } => false,
        }
    }
}

/// Every loaded artefact the project holds, driving files in view
/// order, then TOCs by name, then image maps by name.
pub fn loaded_artefacts(conn: &Connection) -> Result<Vec<DroppedArtefact>, IrError> {
    let mut out = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT v.name, r.original_path, r.content_hash \
         FROM driving_file_registry r JOIN views v ON v.id = r.view_id \
         ORDER BY v.id",
    )?;
    for row in stmt.query_map([], |r| {
        Ok(DroppedArtefact::DrivingFile {
            view: r.get(0)?,
            original_path: r.get(1)?,
            content_hash: r.get(2)?,
        })
    })? {
        out.push(row?);
    }
    let mut stmt = conn.prepare("SELECT name, role = 'landing', original_path, content_hash FROM toc ORDER BY name")?;
    for row in stmt.query_map([], |r| {
        Ok(DroppedArtefact::Toc {
            name: r.get(0)?,
            landing: r.get(1)?,
            original_path: r.get(2)?,
            content_hash: r.get(3)?,
        })
    })? {
        out.push(row?);
    }
    out.extend(super::image_map::list(conn)?.into_iter().map(|m| DroppedArtefact::ImageMap {
        name: m.name,
        original_path: m.original_path,
        content_hash: m.content_hash,
    }));
    Ok(out)
}

/// Whether the condition can match somewhere in the project: an element of
/// that name, with the attribute (and value) the predicate asks for, below
/// an ancestor element of the ancestor's name. An `xml:id` reads as the query
/// path reads it, a collided id as its source value.
pub fn occurs_in_project(
    conn: &Connection,
    condition: &super::search_result_sets::EntityCondition,
) -> Result<bool, IrError> {
    let mut clauses = vec!["n.element_name = ?1".to_string()];
    let mut args: Vec<&str> = vec![&condition.element];
    if let Some(attr) = &condition.attr {
        let equals = attr.equals.as_deref();
        clauses.push(if attr.name == "xml:id" {
            match equals {
                None => "n.xml_id IS NOT NULL".to_string(),
                Some(value) => {
                    args.push(value);
                    format!(
                        "n.xml_id = ?{} || CASE WHEN n.xml_id_collision != 0 \
                         THEN '__dup' || n.xml_id_collision ELSE '' END",
                        args.len()
                    )
                }
            }
        } else {
            args.push(&attr.name);
            let mut sub = format!(
                "EXISTS (SELECT 1 FROM attributes a WHERE a.node_id = n.id AND a.name = ?{}",
                args.len()
            );
            if let Some(value) = equals {
                args.push(value);
                sub.push_str(&format!(" AND a.value = ?{}", args.len()));
            }
            sub + ")"
        });
    }
    if let Some(ancestor) = &condition.ancestor {
        args.push(ancestor);
        clauses.push(format!(
            "EXISTS (SELECT 1 FROM nodes d INDEXED BY idx_nodes_source_doc_order \
             WHERE d.source_file_id = n.source_file_id AND d.doc_order < n.doc_order \
             AND d.subtree_end >= n.doc_order AND d.element_name IS NOT NULL \
             AND d.element_name = ?{})",
            args.len()
        ));
    }
    let sql = format!("SELECT EXISTS(SELECT 1 FROM nodes n WHERE {})", clauses.join(" AND "));
    Ok(conn.query_row(&sql, rusqlite::params_from_iter(args), |r| r.get(0))?)
}

/// The grouping an object names that is not one of `dimensions`, taken out
/// of it.
pub fn take_missing_grouping(
    object: &mut serde_json::Map<String, serde_json::Value>,
    dimensions: &[super::search_dimensions::Dimension],
) -> Option<String> {
    let grouping = object.get("grouping")?.as_str()?;
    if dimensions.iter().any(|d| d.id.as_str() == grouping) {
        return None;
    }
    match object.remove("grouping")? {
        serde_json::Value::String(missing) => Some(missing),
        _ => None,
    }
}

// ===== Raw helpers =====================================================

/// `source_file_id` → `original_path` for every registered file.
fn source_file_id_to_path(conn: &Connection) -> Result<HashMap<i64, String>, IrError> {
    let mut stmt = conn.prepare("SELECT id, original_path FROM source_files")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut map = HashMap::new();
    for row in rows {
        let (id, path) = row?;
        map.insert(id, path);
    }
    Ok(map)
}

/// Export-side id → path lookup. A miss is an [`IrError::Invariant`],
/// **intentionally** distinct from [`resolve_path`]'s
/// [`IrError::UnresolvedConfigRef`] (apply-side): here a config row
/// points at a `source_files` row that does not exist in the *same* DB
/// — a broken FK / corrupt-state invariant, not a
/// document-references-a-missing-file condition. Do not unify the two.
fn path_for_id(id_to_path: &HashMap<i64, String>, id: SourceFileId) -> Result<String, IrError> {
    id_to_path
        .get(&id.0)
        .cloned()
        .ok_or_else(|| IrError::Invariant("source_file_id referenced by config has no source_files row"))
}

/// `(ViewId, name, label)` for every view, ordered by id.
fn list_views_with_name(conn: &Connection) -> Result<Vec<(ViewId, String, String)>, IrError> {
    let mut stmt = conn.prepare("SELECT id, name, label FROM views ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        Ok((ViewId(r.get::<_, i64>(0)?), r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Resolve an `original_path` to a `SourceFileId`, or fail loudly — the
/// document references a file the current loaded state lacks.
pub fn resolve_path(conn: &Connection, original_path: &str) -> Result<SourceFileId, IrError> {
    super::db::lookup_source_file_id_by_path(conn, original_path)?.ok_or_else(|| {
        IrError::UnresolvedConfigRef(format!(
            "config references source file '{original_path}' absent from loaded state"
        ))
    })
}
