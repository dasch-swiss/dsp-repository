//! The writes of `ir/search_index/status`; its reads are `datei_store`'s.

pub use datei_store::ir::search_index::status::*;
use rusqlite::Connection;

use crate::ir::error::IrError;
use crate::ir::search_query::{project_dimension_problems, scoped_filters_without_values, DimensionProblem};

/// [`status`] and, with an index, the dimensions' conditions, read in one
/// snapshot.
pub fn report(conn: &Connection) -> Result<StatusReport, IrError> {
    in_savepoint(conn, "search_index_report", |conn| {
        let index = status(conn)?;
        let (dimension_problems, scoped_filters_without_values, dimension_error) = match &index {
            IndexStatus::Missing => (Vec::new(), Vec::new(), None),
            IndexStatus::Current(_) | IndexStatus::OutOfDate { .. } => {
                match project_dimension_problems(conn, None)
                    .and_then(|problems| Ok((problems, scoped_filters_without_values(conn)?)))
                {
                    Ok((problems, without)) => (problems, without, None),
                    Err(e) => (Vec::new(), Vec::new(), Some(e.to_string())),
                }
            }
        };
        Ok(StatusReport {
            index,
            dimension_problems,
            scoped_filters_without_values,
            dimension_error,
        })
    })
}

/// What publishing the project's published views must not ship: an
/// out-of-date index is [`IrError::SearchIndexOutOfDate`]; with a current
/// index, the dimension problems of those views. A project without an
/// index is exempt from the dimension checks: it has no filter UI.
pub fn publish_dimension_problems(conn: &Connection) -> Result<Vec<DimensionProblem>, IrError> {
    in_savepoint(conn, "search_index_publish", |conn| match status(conn)? {
        IndexStatus::OutOfDate { causes, .. } => Err(IrError::SearchIndexOutOfDate { causes }),
        IndexStatus::Missing => Ok(Vec::new()),
        IndexStatus::Current(_) => {
            let views: Vec<String> = crate::ir::db::published_views_in_conn(conn)?
                .into_iter()
                .map(|(_, name, _)| name)
                .collect();
            project_dimension_problems(conn, Some(&views))
        }
    })
}
