//! The finder's loading and its chips: the model (`datei_web`'s) is read once when the presenter
//! starts; a request's chips are answered by the reader search.

use std::collections::HashMap;
use std::sync::Arc;

use datei_web::ir::fields_index::{finder_fields, read_view};
use datei_web::ir::search_strings::TextFolder;
use datei_web::ir::view_config::resolve_finder;
use datei_web::ir::{IrDb, IrError, ViewId};
pub use datei_web::presenter::finder::*;
use rusqlite::Connection;

mod chips;

pub(super) use chips::evaluate_chips;

/// The finders of the published views that have a finder label; `None` when there is none.
pub fn load(conn: &Connection, published: &[(ViewId, String, String)]) -> Result<Option<ProjectFinders>, IrError> {
    let profile = Arc::new(IrDb::get_search_profile_in_conn(conn)?);
    let folder = Arc::new(TextFolder::new(&profile));
    let mut views = HashMap::new();
    for (id, name, _) in published {
        let id = *id;
        let Some(settings) = resolve_finder(conn, id)? else {
            continue;
        };
        let finder = Finder::new(
            read_view(conn, id)?,
            finder_fields(conn, id)?,
            settings,
            folder.clone(),
            profile.clone(),
        )?;
        views.insert(name.clone(), finder);
    }
    Ok(ProjectFinders::new(views))
}
