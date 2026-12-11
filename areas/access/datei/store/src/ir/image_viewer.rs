//! Image-viewer configuration: a view's viewers (`view.image_viewers`,
//! [`ImageViewerDoc`]) and the project's
//! `[project.image_viewer]` options, stored in `project_meta` under
//! [`PROJECT_OPTIONS_KEY`]. The options are `shared-image-viewer`'s
//! [`ViewerOptions`]. Every writer of either validates the viewers with
//! [`validate_image_viewers`]; a reader checks what it renders again
//! ([`resolve_image_viewers`], [`merged_options`]), so a database written
//! otherwise fails loudly rather than rendering what the viewer drops.

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
pub use shared_image_viewer::{HomeFit, ViewerOptions};

use super::error::IrError;
use super::types::{ViewId, ViewerInitial};
use crate::viewer::iiif_image::{TriggerContext, TriggerViewer};

/// The `project_meta` key holding the project's options as JSON.
pub const PROJECT_OPTIONS_KEY: &str = "image_viewer_json";

/// Refuse options the viewer cannot honour, naming `owner` in the error.
pub fn validate_options(owner: &str, options: &ViewerOptions) -> Result<(), IrError> {
    options.validate().map_err(|e| IrError::InvalidConfig(format!("{owner}: {e}")))
}

/// Refuse a viewer's role list when it is empty (absent means every role)
/// or holds a blank role, naming `owner` in the error.
pub fn validate_roles(owner: &str, roles: Option<&[String]>) -> Result<(), IrError> {
    let Some(roles) = roles else {
        return Ok(());
    };
    if roles.is_empty() {
        return Err(IrError::InvalidConfig(format!(
            "{owner}: roles is empty; leave it out to show every role"
        )));
    }
    if roles.iter().any(|r| r.trim().is_empty()) {
        return Err(IrError::InvalidConfig(format!("{owner}: roles holds a blank role")));
    }
    Ok(())
}

/// The project's options from its `[project.image_viewer]` table, refused
/// when a key is unknown or a value invalid.
pub fn options_from_table(table: &toml::Table) -> Result<ViewerOptions, IrError> {
    let owner = "project.image_viewer";
    let options: ViewerOptions = toml::Value::Table(table.clone())
        .try_into()
        .map_err(|e| IrError::InvalidConfig(format!("{owner}: {e}")))?;
    validate_options(owner, &options)?;
    Ok(options)
}

/// The project's stored options; `None` when its configuration sets none.
pub fn stored_project_options(conn: &impl crate::Reads) -> Result<Option<ViewerOptions>, IrError> {
    let json: Option<String> = crate::handle::conn(conn)
        .query_row("SELECT value FROM project_meta WHERE key = ?1", [PROJECT_OPTIONS_KEY], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(json.as_deref().map(serde_json::from_str).transpose()?)
}

/// Refuse a viewer's options that are invalid over the project's, naming
/// `owner`: each set may be valid alone and the pair not
/// (`min_zoom_image_ratio` above `max_zoom_pixel_ratio`). Every writer of
/// either set and the configuration's check call it.
pub fn validate_merged(owner: &str, project: &ViewerOptions, viewer: &ViewerOptions) -> Result<(), IrError> {
    validate_options(
        &format!("{owner} over project.image_viewer"),
        &project.clone().merged(viewer.clone()),
    )
}

/// The options a viewer renders: the project's with the viewer's over
/// them, refused as [`validate_merged`] refuses them, so a database
/// written otherwise does not render options the viewer drops.
pub fn merged_options(
    conn: &impl crate::Reads,
    owner: &str,
    viewer: &ImageViewerDoc,
) -> Result<ViewerOptions, IrError> {
    let project = project_options(conn)?;
    let own = viewer.options.clone().unwrap_or_default();
    validate_merged(owner, &project, &own)?;
    Ok(project.merged(own))
}

/// The view's viewers (`view.image_viewers`), by name and roles, as a
/// thumbnail or link targets them.
pub fn trigger_context(conn: &impl crate::Reads, view_id: ViewId) -> Result<TriggerContext, IrError> {
    let viewers = resolve_image_viewers(conn, view_id)?
        .into_iter()
        .map(|viewer| TriggerViewer { name: viewer.name, roles: viewer.roles })
        .collect();
    Ok(TriggerContext { viewers })
}

/// The options every viewer of the project starts from, under its own:
/// the stored ones, or none set.
pub fn project_options(conn: &impl crate::Reads) -> Result<ViewerOptions, IrError> {
    Ok(stored_project_options(conn)?.unwrap_or_default())
}

/// Where a viewer of a view sits: the image pane beside the text, at most
/// one per view, or a modal dialog over the reading screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewerPlace {
    Pane,
    Modal,
}

/// One viewer of a view's `view.image_viewers`. A trigger addresses it by
/// `name`, which is unique in its view and safe in a URL; `label` is its
/// accessible name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageViewerDoc {
    pub name: String,
    pub place: ViewerPlace,
    pub label: String,
    /// The image roles it shows; absent shows every role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<Vec<String>>,
    #[serde(default)]
    pub initial: ViewerInitial,
    /// Its behaviour options, over the project's `[project.image_viewer]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<ViewerOptions>,
}

/// Parse and validate a view's `view.image_viewers`: every name passes the
/// name rule and is unique, at most one viewer is the pane, every label is
/// set, and roles and options are valid alone. Every refusal names the
/// view, and the viewer where one is at fault. A writer calls
/// [`validate_image_viewers`], which also checks the options over the
/// project's.
fn parse_image_viewers(view: &str, json: &str) -> Result<Vec<ImageViewerDoc>, IrError> {
    let owner = format!("view `{view}`: view.image_viewers");
    let viewers: Vec<ImageViewerDoc> =
        serde_json::from_str(json).map_err(|e| IrError::InvalidConfig(format!("{owner}: {e}")))?;
    let mut pane: Option<&str> = None;
    for (i, viewer) in viewers.iter().enumerate() {
        let name = viewer.name.as_str();
        if let Some(message) = crate::ir::page_setup::name_error("viewer", name) {
            return Err(IrError::InvalidConfig(format!("{owner}: {message}")));
        }
        if viewers[..i].iter().any(|v| v.name == name) {
            return Err(IrError::InvalidConfig(format!(
                "{owner}: two viewers are named `{name}`; a viewer's name is unique in its view"
            )));
        }
        let viewer_owner = format!("{owner}, viewer `{name}`");
        if viewer.label.trim().is_empty() {
            return Err(IrError::InvalidConfig(format!("{viewer_owner}: label is empty")));
        }
        if viewer.place == ViewerPlace::Pane {
            if let Some(first) = pane {
                return Err(IrError::InvalidConfig(format!(
                    "{owner}: viewers `{first}` and `{name}` are both the pane; a view has at most one"
                )));
            }
            pane = Some(name);
        }
        validate_roles(&viewer_owner, viewer.roles.as_deref())?;
        if let Some(options) = &viewer.options {
            validate_options(&viewer_owner, options)?;
        }
    }
    Ok(viewers)
}

/// The view `view`'s `view.image_viewers` `json`, parsed and validated as
/// [`parse_image_viewers`] does and each viewer's options over `project`'s
/// ([`validate_merged`]). Every writer of the viewers or of the project's
/// options calls it.
pub fn validate_image_viewers(view: &str, json: &str, project: &ViewerOptions) -> Result<Vec<ImageViewerDoc>, IrError> {
    let viewers = parse_image_viewers(view, json)?;
    for viewer in &viewers {
        if let Some(options) = &viewer.options {
            let owner = format!("view `{view}`: view.image_viewers, viewer `{}`", viewer.name);
            validate_merged(&owner, project, options)?;
        }
    }
    Ok(viewers)
}

/// The view's viewers (`view.image_viewers`); absent reads as none.
pub fn resolve_image_viewers(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<ImageViewerDoc>, IrError> {
    let conn = crate::handle::conn(conn);
    match super::view_config::get::<String>(conn, view_id, &super::view_config::ViewConfigKey::ViewImageViewers)? {
        Some(json) => parse_image_viewers(&super::view_config::view_name(conn, view_id)?, &json),
        None => Ok(Vec::new()),
    }
}
