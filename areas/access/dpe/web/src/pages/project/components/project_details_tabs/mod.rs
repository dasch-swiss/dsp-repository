mod attributions_section;
mod dataset_overview_section;
mod publication_tab;

use attributions_section::attributions_section;
use dataset_overview_section::dataset_overview_section;
use dpe_core::{Project, ResolvedContributor, VALID_TABS};
use maud::{html, Markup, PreEscaped};
use mosaic_tiles::icon::{Document, IconData, Info, People};
use publication_tab::publication_tab;
use shared_datastar as datastar;

use crate::RenderContext;

/// Whether the project has content for a publications tab (at least one
/// publication). The abstract lives in the Overview tab, so it does not count.
pub fn has_publications(project: &Project) -> bool {
    project.publications.as_ref().map(|p| !p.is_empty()).unwrap_or(false)
}

pub fn find_tab(project: &Project, requested: &str) -> Option<&'static str> {
    VALID_TABS
        .iter()
        .copied()
        .find(|tab| *tab == requested)
        .filter(|tab| *tab != "publications" || has_publications(project))
}

/// Render the `#project-tabs` morph-root element: the tablist plus the active
/// tab's panel. This single function is the source of truth for the tab UI,
/// used by both the full-page project view (wrapped in a Mosaic card by
/// `project_details`) and the `/dpe/projects/{id}/tab/{tab}` SSE fragment, which
/// outer-morphs `#project-tabs` with this output. Keeping one renderer prevents
/// the two paths from drifting.
///
/// NOTE (DEV-6642): a second, DPE-specific tab implementation, separate from
/// `mosaic_tiles::tabs`. Whether the two converge is the issue's question; see
/// the matching note in `modules/mosaic/tiles/src/components/tabs/mod.rs`.
pub fn project_tabs(
    proj: &Project,
    contributors: &[ResolvedContributor],
    active_tab: &str,
    has_publications_tab: bool,
    ctx: &RenderContext,
) -> Markup {
    let shortcode = &proj.shortcode;
    html! {
        div id="project-tabs" {
            div class="tabs"
                role="tablist"
                aria-label="Project details"
                aria-orientation="horizontal"
                data-on:keydown="const tabs=[...evt.currentTarget.querySelectorAll('[role=tab]')];const idx=tabs.indexOf(evt.target);if(idx<0)return;let next;if(evt.key==='ArrowRight')next=tabs[(idx+1)%tabs.length];else if(evt.key==='ArrowLeft')next=tabs[(idx-1+tabs.length)%tabs.length];else if(evt.key==='Home')next=tabs[0];else if(evt.key==='End')next=tabs[tabs.length-1];else if(evt.key===' '){evt.preventDefault();evt.target.click();return}else return;evt.preventDefault();next.focus()"
            {
                (tab_link("overview", active_tab, Info, "Overview", shortcode))
                @if has_publications_tab {
                    ({
                        tab_link(
                            "publications",
                            active_tab,
                            Document,
                            "Publications",
                            shortcode,
                        )
                    })
                }
                ({
                    tab_link(
                        "contributors",
                        active_tab,
                        People,
                        "Contributors",
                        shortcode,
                    )
                })
            }

            div id="tab-panel"
                class="tab-panel"
                style="display: block"
                role="tabpanel"
                aria-labelledby=(format!("tab-{active_tab}"))
            {
                @if active_tab == "publications" && has_publications_tab {
                    (publication_tab(proj.publications.as_deref()))
                } @else if active_tab == "contributors" { (attributions_section(contributors)) } @else {
                    (dataset_overview_section(proj, ctx))
                }
            }
        }
    }
}

/// A single tab: an `<a role="tab">` whose `href` is the full-page tab URL (what a crawler
/// follows, and what a new tab or a copied link opens); a plain click fetches the tab fragment
/// over SSE instead.
fn tab_link(value: &str, active_tab: &str, icon: IconData, label: &str, shortcode: &str) -> Markup {
    let is_active = active_tab == value;
    let class = if is_active {
        "tab-label !text-primary-600 !border-primary-600"
    } else {
        "tab-label"
    };
    let fragment = datastar::get(format!("/dpe/projects/{shortcode}/tab/{value}"));
    html! {
        a   href=(format!("/dpe/projects/{shortcode}?tab={value}"))
            rel="external"
            role="tab"
            id=(format!("tab-{value}"))
            aria-selected=(is_active.to_string())
            aria-controls="tab-panel"
            tabindex=(if is_active { "0" } else { "-1" })
            data-on:click=(datastar::plain_click(fragment))
            data-indicator:_tab_loading
            class=(class)
        {
            svg class="tab-icon"
                aria-hidden="true"
                xmlns="http://www.w3.org/2000/svg"
                viewBox=[icon.view_box]
                fill="currentColor"
            { (PreEscaped(icon.data)) }
            span { (label) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_project;

    #[test]
    fn renders_morph_root_with_aria_roles() {
        let out = project_tabs(
            &sample_project(),
            &[],
            "overview",
            true,
            &crate::test_support::test_render_context(false),
        )
        .into_string();
        assert!(out.contains(r#"id="project-tabs""#), "morph root: {out}");
        assert!(out.contains(r#"role="tablist""#), "{out}");
        assert!(out.contains(r#"role="tab""#), "{out}");
        assert!(out.contains(r#"role="tabpanel""#), "{out}");
    }

    #[test]
    fn marks_active_tab_selected() {
        let out = project_tabs(
            &sample_project(),
            &[],
            "overview",
            false,
            &crate::test_support::test_render_context(false),
        )
        .into_string();
        assert!(out.contains(r#"id="tab-overview" aria-selected="true""#), "{out}");
        assert!(out.contains(r#"id="tab-contributors" aria-selected="false""#), "{out}");
    }

    #[test]
    fn publications_tab_shown_only_when_available() {
        let with = project_tabs(
            &sample_project(),
            &[],
            "overview",
            true,
            &crate::test_support::test_render_context(false),
        )
        .into_string();
        assert!(with.contains("tab-publications"), "{with}");
        let without = project_tabs(
            &sample_project(),
            &[],
            "overview",
            false,
            &crate::test_support::test_render_context(false),
        )
        .into_string();
        assert!(!without.contains("tab-publications"), "{without}");
    }

    #[test]
    fn tab_link_carries_both_the_page_href_and_datastar_get() {
        let out = project_tabs(
            &sample_project(),
            &[],
            "overview",
            false,
            &crate::test_support::test_render_context(false),
        )
        .into_string();
        assert!(
            out.contains(r#"href="/dpe/projects/0ABC?tab=contributors""#),
            "page href: {out}"
        );
        let click = datastar::plain_click(datastar::get("/dpe/projects/0ABC/tab/contributors")).to_string();
        assert!(
            out.contains(&format!(r#"data-on:click="{}""#, click.replace('&', "&amp;"))),
            "datastar get: {out}"
        );
        assert!(out.contains("data-indicator:_tab_loading"), "{out}");
    }

    #[test]
    fn find_tab_knows_only_the_tabs_the_project_has() {
        let project = sample_project();
        for tab in VALID_TABS {
            assert_eq!(find_tab(&project, tab), Some(*tab));
        }
        assert_eq!(find_tab(&project, "foo"), None);

        let bare = Project { publications: None, ..sample_project() };
        assert_eq!(find_tab(&bare, "publications"), None);
        assert_eq!(find_tab(&bare, "contributors"), Some("contributors"));
    }

    #[test]
    fn has_publications_requires_publications() {
        assert!(has_publications(&sample_project()));
        let bare = Project { abstract_text: None, publications: None, ..sample_project() };
        assert!(!has_publications(&bare));
        // The abstract now lives in the Overview tab, so an abstract alone must
        // not surface the Publications tab.
        let abstract_only = Project { publications: None, ..sample_project() };
        assert!(
            !has_publications(&abstract_only),
            "abstract without publications no longer counts"
        );
    }
}
