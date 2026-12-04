//! The finder's free-text chips, answered for one reading request: what each
//! finds in the view, the union of the units found, and why none could be
//! answered when the request failed as a whole.

use std::sync::Arc;
use std::time::Instant;

use datei_web::ir::readonly::ReadModel;

use super::{ChipNotice, ChipOutcome};
use crate::search_service::SearchFailure;
use crate::serve::SearchTarget;

/// Answers `chips` in the view `view`. Nothing runs without chips; without
/// a search, when the search is busy or fails, or when the view is not one
/// the search covers, no unit is found.
pub(in crate::serve) async fn evaluate_chips(
    search: Option<&SearchTarget>,
    db: &Arc<ReadModel>,
    view: &str,
    chips: &[String],
    arrived: Instant,
) -> ChipOutcome {
    if chips.is_empty() {
        return ChipOutcome::none();
    }
    let Some(search) = search else {
        return ChipOutcome::failed(ChipNotice::NoSearch);
    };
    let Some(view_id) = search.project.views.iter().find(|v| v.slug == view).map(|v| v.id) else {
        return ChipOutcome::failed(ChipNotice::Failed);
    };
    let (project, chips) = (search.project.clone(), chips.to_vec());
    let answered = search
        .service
        .blocking(db.clone(), arrived, "finder chips", move |conn, deadline| {
            let label = datei_web::ir::db::list_views_with_slug_and_label_in_conn(conn)?
                .into_iter()
                .find(|(id, _, _)| *id == view_id)
                .map(|(_, _, label)| label);
            match label {
                Some(label) => {
                    crate::search_service::chip_hits(&project, conn, view_id, &label, &chips, deadline).map(Some)
                }
                None => Ok(None),
            }
        })
        .await;
    match answered {
        Ok(Some(answers)) => ChipOutcome::of(answers),
        Ok(None) | Err(SearchFailure::Internal) => ChipOutcome::failed(ChipNotice::Failed),
        Err(SearchFailure::Busy) => ChipOutcome::failed(ChipNotice::Busy),
    }
}
