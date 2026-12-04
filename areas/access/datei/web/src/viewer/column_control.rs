//! The reader's column control: a `<details>` of one toggle form per
//! witness of a file-driven view.
//!
//! Each form is a GET to the current unit that keeps the rest of the
//! reading state in hidden inputs; its button sets `hide` to the list with
//! that witness toggled and names itself in `focus`, so the page the server
//! answers with opens the list and puts the focus on that button again.

use maud::{html, Markup};

use super::carried_query::CarriedQuery;
use super::focus::{Focus, FOCUS_PARAM};
use crate::ir::driven_grid_read::{column_label, heading_generator, union_axis};
use crate::ir::view_config::resolve_column_control_label;
use crate::ir::{IrError, ViewId};
use crate::prefix::{datei_class, datei_name, DRIVEN_COLUMNS_OPTION_PREFIX};
use crate::ReadHandle;

/// One empty rule per class the markup uses, as a seed for the operator's CSS.
pub const COLUMN_CONTROL_CSS_SKELETON: &str = concat!(
    ".",
    datei_name!("driven-columns"),
    " {}\n.",
    datei_name!("driven-columns-button"),
    " {}\n.",
    datei_name!("driven-columns-option"),
    " {}\n.",
    datei_name!("driven-columns-list"),
    " {}\n"
);

/// The id of the button that toggles `witness`: the witness id is
/// percent-encoded and `-` escaped, so two witnesses never share an id and
/// the id never carries a character the encoding leaves ambiguous.
fn option_id(witness: &str) -> String {
    format!(
        "{DRIVEN_COLUMNS_OPTION_PREFIX}{}",
        urlencoding::encode(witness).replace('-', "%2D")
    )
}

/// `None` when the view has no label configured or no witnesses to list.
/// `inputs` yields the hidden inputs of a form that keeps the reading
/// state apart from the one key it is given: the control's own `hide`.
#[allow(clippy::type_complexity)]
pub fn render_column_control(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    action: &str,
    carried: &CarriedQuery,
    inputs: &dyn Fn(Option<&str>) -> Vec<(String, String)>,
    focus: &Focus,
) -> Result<Option<Markup>, IrError> {
    let Some(label) = resolve_column_control_label(conn, view_id)? else {
        return Ok(None);
    };
    let axis = union_axis(conn, view_id)?;
    if axis.is_empty() {
        return Ok(None);
    }
    let generator = heading_generator(conn, view_id)?;
    let hidden = carried.hidden_columns().canonical(&axis);
    let inputs = inputs(Some("hide"));
    let summary_id = datei_name!("driven-columns-button");
    let markup = html! {
        details
            class=(datei_class("driven-columns"))
            open[focus.within(DRIVEN_COLUMNS_OPTION_PREFIX)]
        {
            summary id=(summary_id) class=(datei_class("driven-columns-button")) { (label) }
            div class=(datei_class("driven-columns-list")) role="group" aria-labelledby=(summary_id) {
                @for col_id in &axis {
                    @let heading = column_label(conn, view_id, col_id, &generator)?
                        .unwrap_or_else(|| col_id.clone());
                    @let id = option_id(col_id);
                    @let toggled = axis
                        .iter()
                        .filter(|other| (other.as_str() == col_id) != hidden.contains(other))
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(",");
                    form method="get" action=(action) {
                        @for (name, value) in &inputs {
                            input type="hidden" name=(name) value=(value);
                        }
                        input type="hidden" name=(FOCUS_PARAM) value=(id);
                        button
                            class=(datei_class("driven-columns-option"))
                            type="submit"
                            id=(id)
                            name="hide"
                            value=(toggled)
                            aria-pressed=(if hidden.contains(col_id) { "false" } else { "true" })
                            autofocus[focus.is(&id)]
                        { (heading) }
                    }
                }
            }
        }
    };
    Ok(Some(markup))
}
