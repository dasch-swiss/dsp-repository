//! The writes of `ir/image_viewer`; its reads are `datei_store`'s.

pub use datei_store::ir::image_viewer::*;
use rusqlite::{params, Connection};

use super::error::IrError;

/// Store the project's options, validated alone and under every stored
/// viewer's options.
pub fn set_project_options(conn: &Connection, options: &ViewerOptions) -> Result<(), IrError> {
    validate_options("project.image_viewer", options)?;
    let mut views =
        conn.prepare("SELECT v.name, c.value FROM view_config c JOIN views v ON v.id = c.view_id WHERE c.key = ?1")?;
    let key = super::view_config::ViewConfigKey::ViewImageViewers.to_dotted();
    let rows = views.query_map([key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (view, json) = row?;
        validate_image_viewers(&view, &json, options)?;
    }
    conn.execute(
        "INSERT INTO project_meta(key, value) VALUES(?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![PROJECT_OPTIONS_KEY, serde_json::to_string(options)?],
    )?;
    Ok(())
}
