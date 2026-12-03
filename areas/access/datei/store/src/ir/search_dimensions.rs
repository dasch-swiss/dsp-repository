//! The project's search dimensions: named sets of entities whose labels are
//! values readers filter results by and listings group their entries by. The
//! list is stored in `project_meta.search_dimensions_json`; a unit listing's
//! grouping lives in the view's `search.unit_listing`, the filters of its
//! view-scoped search in `search.scoped_filters`. All are read at query time
//! and are not part of the index fingerprint.

pub use datei_core::ir::search_dimensions::*;
use rusqlite::Connection;

use super::view_config::ViewConfigKey;
use super::IrError;

/// Refuse a dimension list that leaves out a dimension still named as the
/// grouping of a stored result set or unit listing, in any view, or that
/// leaves out, or makes no filter, a dimension a view-scoped search offers
/// as a filter. The refusal names the dimension and each place that uses
/// it.
pub(crate) fn refuse_orphaned_dimension_uses(conn: &Connection, dimensions: &[Dimension]) -> Result<(), IrError> {
    let sets_key = ViewConfigKey::SearchResultSets.to_dotted();
    let listing_key = ViewConfigKey::SearchUnitListing.to_dotted();
    let mut stmt = conn.prepare(
        "SELECT v.name, c.key, c.value FROM view_config c JOIN views v ON v.id = c.view_id \
         WHERE c.key IN (?1, ?2) ORDER BY v.id, c.key",
    )?;
    // (dimension, where it is used), in the order stored.
    let mut uses: Vec<(String, String)> = Vec::new();
    let rows = stmt.query_map([&sets_key, &listing_key], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    })?;
    for row in rows {
        let (view, key, json) = row?;
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
            continue;
        };
        let named =
            |object: &serde_json::Value| -> Option<String> { object.get("grouping")?.as_str().map(str::to_string) };
        if key == sets_key {
            for set in value.as_array().into_iter().flatten() {
                if let Some(grouping) = named(set) {
                    let id = set.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                    uses.push((grouping, format!("listing {id:?} of view {view:?}")));
                }
            }
        } else if let Some(grouping) = named(&value) {
            uses.push((grouping, format!("the unit listing of view {view:?}")));
        }
    }
    for (dimension, _) in &uses {
        if dimensions.iter().any(|d| d.id.as_str() == dimension) {
            continue;
        }
        let places: Vec<&str> = uses
            .iter()
            .filter(|(d, _)| d == dimension)
            .map(|(_, place)| place.as_str())
            .collect();
        return Err(invalid_dimensions(format!(
            "dimension {dimension:?} cannot be removed: it is the grouping of {}",
            places.join(", ")
        )));
    }
    let scoped_key = ViewConfigKey::SearchScopedFilters.to_dotted();
    let mut stmt = conn.prepare(
        "SELECT v.name, c.value FROM view_config c JOIN views v ON v.id = c.view_id \
         WHERE c.key = ?1 ORDER BY v.id",
    )?;
    let rows = stmt.query_map([&scoped_key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    // (dimension, view), in the order stored.
    let mut offered: Vec<(String, String)> = Vec::new();
    for row in rows {
        let (view, json) = row?;
        let Ok(ids) = serde_json::from_str::<Vec<String>>(&json) else {
            continue;
        };
        offered.extend(ids.into_iter().map(|id| (id, view.clone())));
    }
    for (dimension, _) in &offered {
        if dimensions.iter().any(|d| d.id.as_str() == dimension && d.filter) {
            continue;
        }
        let views: Vec<String> = offered
            .iter()
            .filter(|(d, _)| d == dimension)
            .map(|(_, view)| format!("{view:?}"))
            .collect();
        return Err(invalid_dimensions(format!(
            "dimension {dimension:?} must stay a filter: the view-scoped search of view {} \
             offers it",
            views.join(", ")
        )));
    }
    Ok(())
}

fn invalid_dimensions(problem: String) -> IrError {
    datei_core::ir::search_dimensions::invalid(problem).into()
}
