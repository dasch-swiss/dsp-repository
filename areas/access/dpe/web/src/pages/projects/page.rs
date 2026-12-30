use maud::{html, Markup};
use mosaic_tiles::card::{card, card_body, CardVariant};

use super::components::mobile_filters_button::mobile_filters_button;
use super::components::project_filters::{project_filters, CLOSE_PANEL_ON_ESCAPE, FILTERS_OPEN_SIGNAL};
use super::components::project_results::{project_results, project_results_count};
use super::components::project_search_input::project_search_input;
use crate::domain::ProjectQuery;
use crate::RenderContext;

/// Projects index page.
///
/// Resolved synchronously from the in-memory project cache. The `query` is
/// parsed from the URL query string by the route handler and carries the
/// active search/filter/pagination state. The facets are one GET form, rendered
/// once: the sidebar at `lg`, the slide-in panel below it.
pub fn projects_page(query: &ProjectQuery, ctx: &RenderContext) -> Markup {
    let search_bar_inner = html! {
        div class="flex gap-4" {
            div class="flex-1 min-w-0" { (project_search_input(query)) }
            div class="lg:hidden" { (mobile_filters_button()) }
        }
    };

    html! {
        div class="flex gap-4"
            data-signals=(FILTERS_OPEN_SIGNAL)
            data-on:keydown__window=(CLOSE_PANEL_ON_ESCAPE)
        {
            (project_filters(query, ctx))
            div class="flex-1 min-w-0 flex flex-col gap-2" {
                ({
                    card(card_body(search_bar_inner))
                        .variant(CardVariant::Bordered)
                        .class("overflow-visible")
                })
                (project_results_count(query, ctx))
                (project_results(query, ctx))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_render_context;

    #[test]
    fn renders_filter_sidebar_and_search() {
        // Facets read the committed test corpus; the static page structure
        // renders regardless.
        let out = projects_page(&ProjectQuery::default(), &test_render_context(false)).into_string();
        assert!(out.contains("Filters"), "{out}");
        assert!(out.contains(r#"aria-label="Search projects""#), "{out}");
        assert!(out.contains("Access Rights"), "{out}");
    }

    #[test]
    fn the_search_box_is_the_only_field_with_the_applied_search() {
        let query = ProjectQuery::from_query_str("search=basel");
        let out = projects_page(&query, &test_render_context(false)).into_string();
        assert!(
            out.contains(r#"<input type="search" name="search" form="project-filters" value="basel""#),
            "{out}"
        );
        assert_eq!(out.matches(r#"name="search""#).count(), 1, "{out}");
    }

    /// Every `href` on the page that carries a facet parameter.
    fn filter_hrefs(out: &str) -> Vec<String> {
        out.match_indices(r#"href=""#)
            .map(|(i, _)| {
                let rest = &out[i + 6..];
                rest[..rest.find('"').unwrap()].to_string()
            })
            .filter(|href| {
                [
                    "ongoing=",
                    "finished=",
                    "type_of_data=",
                    "data_language=",
                    "access_rights=",
                ]
                .iter()
                .any(|p| href.contains(p))
            })
            .collect()
    }

    #[test]
    fn unfiltered_page_has_no_link_carrying_a_facet() {
        for raw in ["", "page=2"] {
            let out = projects_page(&ProjectQuery::from_query_str(raw), &test_render_context(false)).into_string();
            assert_eq!(filter_hrefs(&out), Vec::<String>::new(), "{raw}");
        }
    }

    #[test]
    fn filtered_page_links_carry_facets_only_in_nofollow_pagination() {
        let ctx = test_render_context(false);
        let out = projects_page(&ProjectQuery::from_query_str("ongoing=true"), &ctx).into_string();
        for (i, _) in out.match_indices(r#"href="/dpe/projects?"#) {
            let tag_start = out[..i].rfind('<').unwrap();
            let tag = &out[tag_start..i + out[i..].find('>').unwrap()];
            assert!(tag.contains(r#"rel="nofollow""#), "{tag}");
        }
    }

    #[test]
    fn renders_the_facet_form_once_with_the_trigger_and_panel() {
        let ctx = test_render_context(false);
        let out = projects_page(&ProjectQuery::default(), &ctx).into_string();
        assert_eq!(out.matches(r#"<form id="project-filters""#).count(), 1, "{out}");
        assert!(
            out.contains(r#"aria-controls="project-filters-panel" aria-expanded="false""#),
            "{out}"
        );
        assert!(out.contains(r#"id="project-filters-panel""#), "{out}");
    }

    #[test]
    fn seeds_the_panel_signal_closed_and_closes_on_escape_only_when_open() {
        let ctx = test_render_context(false);
        let closed = projects_page(&ProjectQuery::default(), &ctx).into_string();
        assert!(closed.contains(r#"data-signals="{_filters_open: false}""#), "{closed}");
        assert!(
            closed.contains(r#"data-on:keydown__window="evt.key === 'Escape' &amp;&amp; $_filters_open &amp;&amp; ("#),
            "{closed}"
        );
    }

    #[test]
    fn renders_the_count_outside_the_results_region() {
        let out = projects_page(&ProjectQuery::default(), &test_render_context(false)).into_string();
        let count = out.find(r#"id="project-results-count""#).expect("count");
        let results = out.find(r#"id="project-results""#).expect("results");
        assert!(count < results, "{out}");
    }
}
