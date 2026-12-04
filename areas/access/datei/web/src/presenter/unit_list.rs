//! The unit filter's list: `/{project}/{view}/units?q=…`, the fragment the
//! filter's input requests as the reader focuses or types in it.

use maud::{html, Markup};

use super::distinct_labels;
use super::project_root::ProjectRoot;
use super::reading_state::ReadingState;

/// A link to each unit whose distinct label contains `typed`, in display
/// order; all of them for blank text. The unit on screen is the current one.
pub fn unit_links(
    root: &ProjectRoot,
    view: &str,
    reading: &ReadingState,
    labels: &[String],
    window_ids: &[String],
    typed: &str,
) -> Markup {
    let needle = typed.to_lowercase();
    html! {
        @for (i, label) in distinct_labels(labels).iter().enumerate() {
            @if label.to_lowercase().contains(&needle) {
                @let href = reading
                    .href(root, view, i, window_ids.get(i).map(String::as_str));
                @if i == reading.n {
                    a.toc-entry.toc-current href=(href) aria-current="page" { (label) }
                } @else {
                    a.toc-entry href=(href) { (label) }
                }
            }
        }
    }
}

/// The id of the element the fragment patches.
pub const LIST_ID: &str = "unit-select-list";

/// The query parameter holding the text typed into the filter.
pub const TEXT_PARAM: &str = "q";
