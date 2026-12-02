use maud::{html, Markup};

use super::project_filters_content::project_filters_content;
use crate::domain::ProjectQuery;
use crate::RenderContext;

/// The `id` of the filter panel, which the mobile trigger controls.
pub const FILTER_PANEL_ID: &str = "project-filters-panel";

/// The client-only signal that opens the panel below `lg`; seeded closed by the page
/// (`FILTERS_OPEN_SIGNAL`).
const HIDE_UNLESS_OPEN: &str = "{'max-lg:hidden': !$_filters_open}";

/// Close the panel and give focus back to the trigger.
const CLOSE_PANEL: &str = "$_filters_open = false; document.getElementById('project-filters-trigger').focus()";

/// Escape closes the panel only while it is open, so it changes nothing otherwise.
pub const CLOSE_PANEL_ON_ESCAPE: &str = "evt.key === 'Escape' && $_filters_open && ($_filters_open = false, document.getElementById('project-filters-trigger').focus())";

/// The `data-signals` value that seeds `_filters_open`: the panel starts closed.
pub const FILTERS_OPEN_SIGNAL: &str = "{_filters_open: false}";

/// The one container of the facet form: the static sidebar card at `lg`, a fixed slide-in
/// panel with a backdrop below `lg`, both hidden there until `_filters_open` toggles
/// `max-lg:hidden` off. The panel is a non-modal disclosure: no focus trap, the backdrop
/// only dims and takes a click, and Close neither submits nor fetches.
pub fn project_filters(query: &ProjectQuery, ctx: &RenderContext) -> Markup {
    html! {
        div id="project-filters-backdrop"
            aria-hidden="true"
            class="fixed inset-0 bg-black/40 z-40 lg:hidden max-lg:hidden"
            data-class=(HIDE_UNLESS_OPEN)
            data-on:click=(CLOSE_PANEL) {}
        div id=(FILTER_PANEL_ID)
            role="region"
            aria-labelledby="project-filters-heading"
            tabindex="-1"
            class="max-lg:hidden max-lg:fixed max-lg:right-0 max-lg:top-0 max-lg:bottom-0 max-lg:w-full md:max-lg:w-96 max-lg:z-50 max-lg:overflow-y-auto bg-white lg:w-72 2xl:w-80 lg:shrink-0"
            data-class=(HIDE_UNLESS_OPEN)
        {
            div class="relative lg:rounded-lg lg:border lg:border-neutral-200 dpe-small p-4 text-gray-700 w-full"
            {
                button
                    type="button"
                    aria-label="Close filters"
                    data-on:click=(CLOSE_PANEL)
                    class="btn btn-ghost size-8 justify-center rounded-full p-0 absolute right-2 top-2 cursor-pointer lg:hidden"
                { "✕" }
                (project_filters_content(query, ctx))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_render_context;

    fn render(raw: &str) -> String {
        project_filters(&ProjectQuery::from_query_str(raw), &test_render_context(false)).into_string()
    }

    #[test]
    fn closed_panel_and_backdrop_render_hidden_below_lg() {
        let out = render("");
        assert!(out.contains(r#"<div id="project-filters-backdrop" aria-hidden="true" class="fixed inset-0 bg-black/40 z-40 lg:hidden max-lg:hidden""#), "{out}");
        assert!(out.contains(r#"tabindex="-1" class="max-lg:hidden "#), "{out}");
        assert!(!out.contains("autofocus"), "{out}");
    }

    #[test]
    fn renders_the_form_once_and_no_link_to_a_filtered_url() {
        let out = render("type_of_data=T");
        assert_eq!(out.matches(r#"<form id="project-filters""#).count(), 1, "{out}");
        assert!(!out.contains(r#"href="/dpe/projects?"#), "{out}");
        assert!(!out.contains("outline-none"), "{out}");
    }

    #[test]
    fn panel_and_backdrop_toggle_on_the_client_signal() {
        let out = render("");
        assert_eq!(
            out.matches(r#"data-class="{'max-lg:hidden': !$_filters_open}""#).count(),
            2,
            "{out}"
        );
        assert!(
            out.contains(
                r#"data-on:click="$_filters_open = false; document.getElementById('project-filters-trigger').focus()""#
            ),
            "{out}"
        );
        assert!(
            out.contains(r#"<button type="button" aria-label="Close filters""#),
            "Close neither submits nor fetches: {out}"
        );
    }
}
