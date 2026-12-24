use cpe_core::lang::Lang;
use maud::{html, Markup};

use super::browse_form::fetch_view;
use crate::chrome::ChromeMsg;

const CLEAR_SEARCH_EXPR: &str = "window.cpe.clearSearch(el)";

pub struct SearchBarCfg<'a> {
    pub current_path: &'a str,
    pub current_query: Option<&'a str>,
    pub placeholder: Option<&'a str>,
    pub standalone: bool,
}

pub fn render_search_bar(cfg: &SearchBarCfg<'_>, lang: &Lang) -> Markup {
    let q = cpe_core::util::search_query_param(cfg.current_query);
    let active = !q.is_empty();
    let fetch = fetch_view(cfg.current_path);

    html! {
        div.search-row.page[cfg.standalone] role="search" {
            label.search-row__lbl for="q" { (ChromeMsg::SearchLabel.text(lang)) }
            div.search-bar data-active=[active.then_some("true")] {
                input
                    .search-bar__input
                    id="q"
                    type="search"
                    name="q"
                    value=(q)
                    placeholder=[cfg.placeholder]
                    aria-describedby=[active.then_some("browse-count")]
                    data-preserve-attr="value"
                    "data-on:input__debounce.250ms"=(fetch);
                button
                    .search-bar__clear
                    type="button"
                    title=(ChromeMsg::SearchClear.text(lang))
                    aria-label=(ChromeMsg::SearchClear.text(lang))
                    data-on:click=(fetch.after(CLEAR_SEARCH_EXPR))
                { "×" }
                button
                    .search-bar__go
                    type="submit"
                    title=(ChromeMsg::SearchSubmit.text(lang))
                    aria-label=(ChromeMsg::SearchSubmit.text(lang))
                { "→" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use cpe_core::ir::SiteConfig;
    use cpe_core::lang::resolve;

    use super::*;

    fn make_site() -> SiteConfig {
        SiteConfig {
            title: "Alice in DaSCHland".to_owned(),
            description: None,
            cover_image: None,
            image_credit: None,
            eyebrow: None,
            languages: vec!["en".to_owned()],
            default_language: "en".to_owned(),
            nav: vec![],
            chrome: vec![],
            property_labels: vec![],
            class_labels: vec![],
            theme: cpe_core::theme::ThemeKnob::default(),
            date_precision_word: false,
            data_language: None,
            footer_attribution: None,
            not_found_browse: vec![],
            narrative_companion: Default::default(),
            narrative_side: Default::default(),
            text_align: Default::default(),
        }
    }

    fn lang_en() -> Lang {
        resolve(&["en".to_owned()], &make_site())
    }

    #[test]
    fn empty_query_is_inactive() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: None,
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        assert!(
            !out.contains("data-active"),
            "empty query must not carry data-active, got: {out}"
        );
        assert!(
            out.contains("search-bar__clear"),
            "the × is always there, and CSS shows it once something is typed, got: {out}"
        );
        assert!(
            !out.contains("aria-disabled"),
            "the → submit must NOT carry aria-disabled even while empty — it \
             stays fully operable (a benign reload); dimming is CSS-only, got: {out}"
        );
        assert!(
            !out.contains("aria-describedby"),
            "empty query must not carry aria-describedby, got: {out}"
        );
    }

    #[test]
    fn active_query_shows_active_state() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: Some("q=rab"),
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        assert!(
            out.contains(r#"data-active="true""#),
            "active query must carry data-active=\"true\", got: {out}"
        );
        assert!(
            out.contains("search-bar__clear"),
            "active query must render the × clear button, got: {out}"
        );
        assert!(
            !out.contains("aria-disabled"),
            "the → submit must never carry aria-disabled, got: {out}"
        );
        assert!(
            out.contains(r#"aria-describedby="browse-count""#),
            "active query must carry aria-describedby=\"browse-count\", got: {out}"
        );
        assert!(
            out.contains(r#"value="rab""#),
            "the input must echo the decoded query value, got: {out}"
        );
    }

    #[test]
    fn typing_and_the_clear_button_send_the_form_without_a_query_of_their_own() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: Some("q=rab&role=R_01"),
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        assert!(
            out.contains(
                r#"data-on:input__debounce.250ms="@get('/alice-in-daschland/characters/_browse', {contentType: 'form'})""#
            ),
            "{out}"
        );
        assert!(
            out.contains(
                r#"data-on:click="(window.cpe.clearSearch(el), @get('/alice-in-daschland/characters/_browse', {contentType: 'form'}))""#
            ),
            "{out}"
        );
    }

    #[test]
    fn an_answer_does_not_overwrite_what_was_typed() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: Some("q=rab"),
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        assert!(out.contains(r#"data-preserve-attr="value""#), "{out}");
    }

    /// The `×` is a plain `type="button"`, so the `→` is the form's first
    /// submit button: Enter in the field submits the search instead of
    /// firing a click on the `×` and clearing it.
    #[test]
    fn clear_button_is_not_a_submit_button() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: Some("q=rab"),
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        let clear = out.find("search-bar__clear").expect("the × renders");
        let go = out.find("search-bar__go").expect("the → renders");
        let first_submit = out.find(r#"type="submit""#).expect("the → is a submit button");
        assert!(
            first_submit > clear && first_submit > go,
            "the first submit button must be the →, not the ×, got: {out}"
        );
    }

    #[test]
    fn encoded_query_value_decodes_in_rendered_value_attr() {
        // Reuses `util::search_query_param`'s wiring — a light integration
        // check that this renderer calls through to it, not a re-test of
        // that fn's own unit tests.
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: Some("q=quantum%20cat"),
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        assert!(
            out.contains(r#"value="quantum cat""#),
            "an already-percent-encoded q must decode in the rendered value, got: {out}"
        );
    }

    #[test]
    fn standalone_true_adds_page_class() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/chapters",
            current_query: None,
            placeholder: None,
            standalone: true,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        assert!(
            out.contains(r#"class="search-row page""#),
            "standalone=true must carry the .page class, got: {out}"
        );
    }

    #[test]
    fn standalone_false_omits_page_class() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: None,
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        assert!(
            out.contains(r#"class="search-row""#),
            "standalone=false must NOT carry the .page class, got: {out}"
        );
    }

    #[test]
    fn placeholder_renders_when_present() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: None,
            placeholder: Some("name or description"),
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        assert!(
            out.contains(r#"placeholder="name or description""#),
            "resolved placeholder text must render, got: {out}"
        );
    }

    // ── Snapshots ────────────────────────────────────────────────────────────

    #[test]
    fn snapshot_search_bar_inactive_standalone() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/chapters",
            current_query: None,
            placeholder: None,
            standalone: true,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        insta::assert_snapshot!(out);
    }

    #[test]
    fn snapshot_search_bar_inactive_in_browse_grid() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: None,
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        insta::assert_snapshot!(out);
    }

    #[test]
    fn snapshot_search_bar_active_with_clear() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: Some("q=rabbit"),
            placeholder: None,
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        insta::assert_snapshot!(out);
    }

    #[test]
    fn snapshot_search_bar_with_placeholder() {
        let cfg = SearchBarCfg {
            current_path: "/alice-in-daschland/characters",
            current_query: None,
            placeholder: Some("name or description"),
            standalone: false,
        };
        let out = render_search_bar(&cfg, &lang_en()).into_string();
        insta::assert_snapshot!(out);
    }
}
