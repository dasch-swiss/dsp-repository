use cpe_core::ir::{any_facet_selected, FacetGroup, FacetOption};
use cpe_core::lang::Lang;
use cpe_core::util::{hidden_pairs_dropping, percent_encode_component};
use maud::{html, Markup};

use super::browse_form::{fetch_view, href_without};
use crate::chrome::{
    facet_empty_group_text, facet_group_remainder_text, remove_filter_label, remove_search_label, ChromeMsg,
};

pub(crate) const FACET_GROUP_COLLAPSE_THRESHOLD: usize = 16;

pub(crate) const FACET_GROUP_VISIBLE_COUNT: usize = 12;

fn split_group_options(options: &[FacetOption]) -> (&[FacetOption], &[FacetOption]) {
    if options.len() <= FACET_GROUP_COLLAPSE_THRESHOLD {
        (options, &[])
    } else {
        options.split_at(FACET_GROUP_VISIBLE_COUNT)
    }
}

pub struct FacetPanelCfg<'a> {
    pub list_id: &'a str,
    pub current_path: &'a str,
    pub current_query: Option<&'a str>,
    pub nofollow: bool,
}

pub fn render_facet_panel(groups: &[FacetGroup], cfg: &FacetPanelCfg<'_>, lang: &Lang) -> Markup {
    if groups.is_empty() {
        return html! {};
    }
    let panel_label = ChromeMsg::FacetFiltersWord.text(lang);

    html! {
        section
            .facet-panel
            .page
            id={ "facets-" (cfg.list_id) }
            aria-label=(panel_label)
            data-on:change=(fetch_view(cfg.current_path))
        {
            details
                .facet-panel__disclosure
                open[any_facet_selected(groups)]
                data-preserve-attr="open"
            {
                summary.facet-panel__toggle {
                    span.facet-panel__toggle-label { (panel_label) }
                }
                @for group in groups { (render_facet_group(cfg, group, lang)) }
            }
        }
    }
}

pub fn render_unreadable_facet_panel(facet_keys: &[&str], cfg: &FacetPanelCfg<'_>, lang: &Lang) -> Markup {
    html! {
        section
            .facet-panel
            .page
            id={ "facets-" (cfg.list_id) }
            aria-label=(ChromeMsg::FacetFiltersWord.text(lang))
        {
            p.facet-panel__empty role="alert" { (ChromeMsg::FacetsUnavailable.text(lang)) }
            @for (key, value) in hidden_pairs_dropping(cfg.current_query, &[]) {
                @if !value.is_empty() && facet_keys.contains(&key.as_str()) {
                    input type="hidden" name=(key) value=(value);
                }
            }
        }
    }
}

fn render_facet_group(cfg: &FacetPanelCfg<'_>, group: &FacetGroup, lang: &Lang) -> Markup {
    let has_selection = group.options.iter().any(|option| option.selected);
    let (visible, rest) = split_group_options(&group.options);
    html! {
        section.facet-group role="group" aria-label=(group.label) {
            div.facet-group__titlerow {
                h2.facet-group__title { (group.label) }
                @if has_selection {
                    a   .facet-group__clear
                        href=({
                            href_without(
                                cfg.current_path,
                                cfg.current_query,
                                |key, _| key == group.property,
                            )
                        })
                        rel=[cfg.nofollow.then_some("nofollow")]
                    { (ChromeMsg::FacetGroupClearLabel.text(lang)) }
                }
            }
            @if group.options.is_empty() {
                p.facet-panel__empty { (facet_empty_group_text(&group.label.to_lowercase(), lang)) }
            } @else {
                ul.facet-options {
                    @for option in visible {
                        (render_facet_option(cfg.list_id, &group.property, option))
                    }
                }
                @if !rest.is_empty() {
                    details.facet-group__more open[has_selection] data-preserve-attr="open" {
                        summary.facet-group__more-toggle {
                            span.facet-group__more-label {
                                (facet_group_remainder_text(rest.len(), lang))
                            }
                        }
                        ul.facet-options.facet-options--rest {
                            @for option in rest {
                                (render_facet_option(cfg.list_id, &group.property, option))
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_facet_option(list_id: &str, property: &str, option: &FacetOption) -> Markup {
    let id = format!(
        "facet:{list_id}:{}:{}",
        percent_encode_component(property),
        percent_encode_component(&option.value)
    );
    html! {
        li.facet-option {
            label.facet-option__toggle {
                input
                    .facet-option__box
                    id=(id)
                    type="checkbox"
                    name=(property)
                    value=(option.value)
                    checked[option.selected];
                span.facet-option__label { (option.label) }
                span.facet-option__count { (option.count) }
            }
        }
    }
}

pub fn render_active_filters(
    groups: &[FacetGroup],
    cfg: &FacetPanelCfg<'_>,
    lang: &Lang,
    query: Option<&str>,
) -> Markup {
    let href = |drop: &dyn Fn(&str, &str) -> bool| href_without(cfg.current_path, cfg.current_query, drop);
    let query = query.map(|q| format!("\"{q}\""));
    html! {
        div.filterbar id={ "filters-" (cfg.list_id) } aria-live="polite" aria-atomic="true" {
            @if query.is_some() || any_facet_selected(groups) {
                span.filterbar__lbl { (ChromeMsg::FacetFiltersWord.text(lang)) }
                @if let Some(q) = &query {
                    a   .filterchip
                        .filterchip--query
                        href=(href(&|key, _| key == "q"))
                        rel=[cfg.nofollow.then_some("nofollow")]
                        aria-label=(remove_search_label(lang, q))
                    {
                        span.q { (q) }
                        span.filterchip__x aria-hidden="true" { "×" }
                    }
                }
                @for group in groups {
                    @for option in group.options.iter().filter(|option| option.selected) {
                        a   .filterchip
                            href=({
                                href(
                                    &|key, value| key == group.property && value == option.value,
                                )
                            })
                            rel=[cfg.nofollow.then_some("nofollow")]
                            aria-label=(remove_filter_label(lang, &option.label))
                        {
                            (option.label)
                            span.filterchip__x aria-hidden="true" { "×" }
                        }
                    }
                }
                a   .filterbar__clear
                    href=({
                        clear_all_href(
                            &group_keys(groups),
                            cfg.current_path,
                            cfg.current_query,
                        )
                    })
                    rel=[cfg.nofollow.then_some("nofollow")]
                { (ChromeMsg::FacetClearAllLabel.text(lang)) }
            }
        }
    }
}

pub fn group_keys(groups: &[FacetGroup]) -> Vec<&str> {
    groups.iter().map(|group| group.property.as_str()).collect()
}

pub fn clear_all_href(facet_keys: &[&str], path: &str, query: Option<&str>) -> String {
    href_without(path, query, |key, _| key == "q" || facet_keys.contains(&key))
}

#[cfg(test)]
mod tests {
    use cpe_core::ir::{FacetKind, FacetOption};

    use super::*;

    // ── Test helpers ──────────────────────────────────────────────────────────

    fn make_lang(code: &str) -> Lang {
        use cpe_core::ir::SiteConfig;
        let site = SiteConfig {
            title: "Test".to_owned(),
            description: None,
            cover_image: None,
            image_credit: None,
            eyebrow: None,
            languages: vec!["en".to_owned(), "de".to_owned(), "fr".to_owned(), "it".to_owned()],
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
        };
        cpe_core::lang::resolve(&[code.to_owned()], &site)
    }

    fn make_cfg<'a>(list_id: &'a str, current_path: &'a str, current_query: Option<&'a str>) -> FacetPanelCfg<'a> {
        FacetPanelCfg { list_id, current_path, current_query, nofollow: false }
    }

    fn make_group(property: &str, label: &str, options: Vec<FacetOption>) -> FacetGroup {
        FacetGroup {
            property: property.to_owned(),
            label: label.to_owned(),
            kind: FacetKind::List,
            options,
        }
    }

    fn make_option(value: &str, label: &str, count: usize, selected: bool) -> FacetOption {
        FacetOption {
            value: value.to_owned(),
            label: label.to_owned(),
            count,
            selected,
        }
    }

    /// `n` unselected options in **descending count** order — the order
    /// `query::list_facet_values` already returns (`ORDER BY cnt DESC, label,
    /// target_id`), so index 0..12 really is the "12 densest" prefix the
    /// split takes.
    fn make_options(n: usize) -> Vec<FacetOption> {
        (0..n)
            .map(|i| make_option(&format!("V_{i:03}"), &format!("Option {i}"), 1000 - i, false))
            .collect()
    }

    /// `(options rendered before the per-group `<details>`, options inside it)`
    /// for a **single-group** panel. A plain page-wide `li.facet-option` count
    /// is blind to the collapse — every remainder option is still in the DOM,
    /// just inside the disclosure — so the split is what has to be asserted.
    fn rendered_split(out: &str) -> (usize, usize) {
        const OPT: &str = "<li class=\"facet-option\">";
        match out.find("<details class=\"facet-group__more\"") {
            Some(i) => (out[..i].matches(OPT).count(), out[i..].matches(OPT).count()),
            None => (out.matches(OPT).count(), 0),
        }
    }

    // ── Layer-1: empty branches ────────────────────────────────────────────────

    /// `groups` is empty — `render_facet_panel` renders literally
    /// nothing (no rail, no placeholder section, no `.page`). The "no rail"
    /// composition itself lives in `render_body` (`dsp-incubator cpe/web`'s `page` module); this
    /// tests the raw render function's own defensive fallback.
    #[test]
    fn empty_branch_no_groups_renders_nothing() {
        let cfg = make_cfg("character-list", "/alice/characters", None);
        let lang = make_lang("en");
        let out = render_facet_panel(&[], &cfg, &lang).into_string();
        assert_eq!(out, "", "E3b (no groups) must render nothing, got: {out}");
    }

    /// Groups present but all have zero options — root still carries `.page`.
    #[test]
    fn empty_branch_groups_no_options_has_page_class() {
        let groups = vec![make_group("role", "Role", vec![])];
        let cfg = make_cfg("character-list", "/alice/characters", None);
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();

        assert!(
            out.contains("class=\"facet-panel page\""),
            "empty-branch (E3a) root must carry class=\"facet-panel page\", got: {out}"
        );
        // Heading still appears.
        assert!(
            out.contains("Role"),
            "group heading must appear even with no options, got: {out}"
        );
        // Group-specific note appears (not a bare empty <ul>).
        assert!(
            out.contains("No role are recorded for this class."),
            "group with no options must show the group-specific empty-state note, got: {out}"
        );
    }

    /// DE empty-state message (German uses the non-inflecting fallback).
    #[test]
    fn empty_branch_de_message() {
        let groups = vec![make_group("role", "Rolle", vec![])];
        let cfg = make_cfg("character-list", "/alice/characters", None);
        let lang = make_lang("de");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        assert!(
            out.contains("Für diese Klasse sind keine Werte erfasst."),
            "DE empty-state must appear, got: {out}"
        );
    }

    /// Panel id is `facets-{list_id}` on a populated panel.
    #[test]
    fn panel_id_is_facets_prefix_plus_list_id() {
        let groups = vec![make_group("role", "Role", vec![])];
        let cfg = make_cfg("character-list", "/alice/characters", None);
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        assert!(
            out.contains("id=\"facets-character-list\""),
            "panel id must be 'facets-character-list', got: {out}"
        );
    }

    // ── Layer-3: insta snapshots ──────────────────────────────────────────────

    /// (a) Populated multi-group panel with some options selected.
    #[test]
    fn snapshot_facet_panel_populated_multi_group() {
        let groups = vec![
            make_group(
                "role",
                "Role",
                vec![
                    make_option("R_01", "Main character", 12, true),
                    make_option("R_02", "Secondary character", 28, false),
                    make_option("R_03", "Minor character", 14, false),
                ],
            ),
            make_group(
                "keyword",
                "Keyword",
                vec![
                    make_option("K_001", "Wonderland", 18, false),
                    make_option("K_002", "Adventure", 22, true),
                    make_option("K_003", "Tea party", 5, false),
                ],
            ),
        ];
        let cfg = make_cfg(
            "character-list",
            "/alice-in-daschland/characters",
            Some("lang=en&role=R_01&keyword=K_002"),
        );
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        insta::assert_snapshot!(out);
    }

    /// (b) Single-group panel (no active selection).
    #[test]
    fn snapshot_facet_panel_single_group() {
        let groups = vec![make_group(
            "location-type",
            "Location Type",
            vec![
                make_option("lt-wonderland", "Wonderland", 20, false),
                make_option("lt-real-world", "Real world", 12, false),
            ],
        )];
        let cfg = make_cfg("location-list", "/alice-in-daschland/locations", Some("lang=en"));
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        insta::assert_snapshot!(out);
    }

    /// (c) No groups — renders nothing (empty string).
    #[test]
    fn snapshot_facet_panel_empty_no_groups() {
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", None);
        let lang = make_lang("en");
        let out = render_facet_panel(&[], &cfg, &lang).into_string();
        insta::assert_snapshot!(out);
    }

    /// (d) Group present but zero options.
    #[test]
    fn snapshot_facet_panel_empty_group_no_options() {
        let groups = vec![make_group("role", "Role", vec![])];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", None);
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        insta::assert_snapshot!(out);
    }

    /// (e) A group ABOVE `FACET_GROUP_COLLAPSE_THRESHOLD`, collapsed.
    ///
    /// Built from **36** options on purpose: 36 is Alice's real distinct
    /// `keyword` list-node count on `/alice-in-daschland/characters` (281
    /// `keyword` rows over 54 Characters in
    /// `projects/alice-in-daschland/data.sql`), the one live
    /// surface this engine-wide threshold changes. The synthetic fixtures are
    /// never built from Alice's data, so without this pin the collapse of a
    /// real browse would be a silent consequence. Summary must read "24 more options".
    #[test]
    fn snapshot_facet_panel_group_above_threshold_collapsed() {
        let groups = vec![make_group("keyword", "Keyword", make_options(36))];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", Some("lang=en"));
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        insta::assert_snapshot!(out);
    }

    // ── Layer-2: per-group disclosure split ────────────────────────────────

    /// The 94-option season group: 12 visible, 82 behind the `<details>`.
    #[test]
    fn facet_group_94_options_renders_12_visible_and_82_hidden() {
        let groups = vec![make_group("season", "Season", make_options(94))];
        let cfg = make_cfg("perf-list", "/hdm/performances", Some("lang=en"));
        let out = render_facet_panel(&groups, &cfg, &make_lang("en")).into_string();
        assert_eq!(
            rendered_split(&out),
            (12, 82),
            "94 options must render 12 visible + 82 in the disclosure, got: {out}"
        );
        assert!(
            out.contains("Show 82 more options"),
            "summary must name the remainder, got: {out}"
        );
        assert!(
            !out.contains("<details class=\"facet-group__more\" open"),
            "no selection in this group → the disclosure is closed, got: {out}"
        );
    }

    /// 13 options (the `Jahrzehnt` decade group) render flat — this is
    /// exactly why the threshold (16) and the visible count (12) are two
    /// different numbers.
    #[test]
    fn facet_group_13_options_renders_flat_no_disclosure() {
        let groups = vec![make_group("decade", "Decade", make_options(13))];
        let cfg = make_cfg("perf-list", "/hdm/performances", Some("lang=en"));
        let out = render_facet_panel(&groups, &cfg, &make_lang("en")).into_string();
        assert_eq!(rendered_split(&out), (13, 0), "got: {out}");
        assert!(!out.contains("facet-group__more"), "got: {out}");
    }

    /// 16 options — exactly AT the threshold — still render flat.
    #[test]
    fn facet_group_16_options_at_threshold_renders_flat() {
        let groups = vec![make_group("category", "Category", make_options(16))];
        let cfg = make_cfg("perf-list", "/hdm/performances", Some("lang=en"));
        let out = render_facet_panel(&groups, &cfg, &make_lang("en")).into_string();
        assert_eq!(rendered_split(&out), (16, 0), "got: {out}");
        assert!(!out.contains("facet-group__more"), "got: {out}");
    }

    /// 17 options — one over the threshold — collapse to 12 + 5.
    #[test]
    fn facet_group_17_options_renders_12_plus_5() {
        let groups = vec![make_group("category", "Category", make_options(17))];
        let cfg = make_cfg("perf-list", "/hdm/performances", Some("lang=en"));
        let out = render_facet_panel(&groups, &cfg, &make_lang("en")).into_string();
        assert_eq!(rendered_split(&out), (12, 5), "got: {out}");
        assert!(out.contains("Show 5 more options"), "got: {out}");
    }

    #[test]
    fn a_selected_option_keeps_its_place_and_opens_its_disclosure() {
        let mut options = make_options(94);
        options[3].selected = true;
        options[89].selected = true;
        let groups = vec![make_group("season", "Season", options)];
        let cfg = make_cfg("perf-list", "/hdm/performances", Some("season=V_003&season=V_089"));
        let out = render_facet_panel(&groups, &cfg, &make_lang("en")).into_string();
        assert_eq!(rendered_split(&out), (12, 82), "{out}");
        assert!(
            out.contains(r#"<details class="facet-group__more" open data-preserve-attr="open">"#),
            "{out}"
        );
        assert!(out.find("facet-group__more").unwrap() < out.find("Option 89").unwrap());
        assert_eq!(out.matches(" checked>").count(), 2, "{out}");
    }

    #[test]
    fn a_visitor_keeps_the_disclosures_they_opened() {
        let groups = vec![make_group("season", "Season", make_options(94))];
        let out = render_facet_panel(&groups, &make_cfg("l", "/x/l", None), &make_lang("en")).into_string();
        assert_eq!(out.matches("<details").count(), 2);
        assert_eq!(out.matches(r#"data-preserve-attr="open""#).count(), 2, "{out}");
    }

    #[test]
    fn a_panel_without_a_selection_has_no_link() {
        let groups = vec![make_group("role", "Role", make_options(94))];
        let cfg = make_cfg("l", "/x/l", Some("sort=name"));
        let out = render_facet_panel(&groups, &cfg, &make_lang("en")).into_string();
        assert!(!out.contains("href"), "{out}");
    }

    #[test]
    fn a_value_with_special_characters_is_a_plain_field_and_its_chip_removes_only_it() {
        let value = "a&b=c+d é";
        let groups = vec![make_group(
            "role",
            "Role",
            vec![make_option(value, "Odd", 1, true), make_option("a", "Plain", 1, true)],
        )];
        let cfg = make_cfg("l", "/x/l", Some("role=a%26b%3Dc%2Bd+%C3%A9&role=a"));
        let panel = render_facet_panel(&groups, &cfg, &make_lang("en")).into_string();
        assert!(
            panel.contains(
                r#"id="facet:l:role:a%26b%3Dc%2Bd%20%C3%A9" type="checkbox" name="role" value="a&amp;b=c+d é" checked>"#
            ),
            "{panel}"
        );
        let chips = render_active_filters(&groups, &cfg, &make_lang("en"), None).into_string();
        assert!(
            chips.contains(r#"href="/x/l?role=a" aria-label="Remove filter: Odd""#),
            "{chips}"
        );
        assert!(
            chips.contains(r#"href="/x/l?role=a%26b%3Dc%2Bd%20%C3%A9" aria-label="Remove filter: Plain""#),
            "{chips}"
        );
    }

    #[test]
    fn chips_and_clears_carry_nofollow_only_when_asked() {
        let groups = vec![make_group("role", "Role", vec![make_option("R_01", "Main", 1, true)])];
        for (nofollow, expected) in [(true, 4), (false, 0)] {
            let cfg = FacetPanelCfg { nofollow, ..make_cfg("l", "/x/l", Some("q=rab&role=R_01")) };
            let lang = make_lang("en");
            let out = render_facet_panel(&groups, &cfg, &lang).into_string()
                + &render_active_filters(&groups, &cfg, &lang, Some("rab")).into_string();
            assert_eq!(out.matches("href=").count(), 4, "{out}");
            assert_eq!(out.matches(r#" rel="nofollow""#).count(), expected, "{out}");
        }
    }

    #[test]
    fn options_that_share_a_value_have_ids_of_their_own() {
        let groups = vec![
            make_group("role", "Role", vec![make_option("x", "X", 1, false)]),
            make_group("keyword", "Keyword", vec![make_option("x", "X", 1, false)]),
        ];
        let out = render_facet_panel(&groups, &make_cfg("l", "/x/l", None), &make_lang("en")).into_string();
        assert!(
            out.contains(r#"id="facet:l:role:x""#) && out.contains(r#"id="facet:l:keyword:x""#),
            "{out}"
        );
    }

    // ── Layer-1: per-group clear presence ─────────────────────────────────────

    /// Per-group clear link appears only for a group with ≥1 selected option.
    #[test]
    fn per_group_clear_present_only_for_selected_group() {
        let groups = vec![
            make_group("role", "Role", vec![make_option("R_01", "Main", 12, true)]),
            make_group("keyword", "Keyword", vec![make_option("K_001", "Wonderland", 18, false)]),
        ];
        let cfg = make_cfg("character-list", "/alice/characters", Some("role=R_01"));
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        let clear_count = out.matches("class=\"facet-group__clear\"").count();
        assert_eq!(
            clear_count, 1,
            "exactly one group (Role) has a selection, so exactly one \
             .facet-group__clear must appear, got {clear_count} in: {out}"
        );
    }

    /// Per-group clear is absent entirely when no group has a selection.
    #[test]
    fn per_group_clear_absent_when_no_selection() {
        let groups = vec![make_group("role", "Role", vec![make_option("R_01", "Main", 12, false)])];
        let cfg = make_cfg("character-list", "/alice/characters", None);
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        assert!(
            !out.contains("facet-group__clear"),
            "no group has a selection, so no .facet-group__clear must appear, got: {out}"
        );
    }

    /// Each group heading is wrapped in `.facet-group__titlerow`.
    #[test]
    fn group_heading_wrapped_in_titlerow() {
        let groups = vec![make_group("role", "Role", vec![make_option("R_01", "Main", 12, false)])];
        let cfg = make_cfg("character-list", "/alice/characters", None);
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        assert!(
            out.contains("class=\"facet-group__titlerow\""),
            "group heading must be wrapped in .facet-group__titlerow, got: {out}"
        );
    }

    #[test]
    fn facet_panel_root_has_no_aria_live() {
        let groups = vec![make_group("role", "Role", vec![make_option("R_01", "Main", 12, false)])];
        let cfg = make_cfg("character-list", "/alice/characters", None);
        let lang = make_lang("en");
        let out = render_facet_panel(&groups, &cfg, &lang).into_string();
        assert!(
            !out.contains("aria-live"),
            "facet-panel root must NOT carry aria-live, got: {out}"
        );
    }

    // ── Layer-1: render_active_filters ────────────────────────────────────────

    /// Empty (childless) `div.filterbar` with the id when nothing is selected.
    #[test]
    fn active_filters_empty_when_nothing_selected() {
        let groups = vec![make_group("role", "Role", vec![make_option("R_01", "Main", 12, false)])];
        let cfg = make_cfg("character-list", "/alice/characters", None);
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, None).into_string();
        assert_eq!(
            out, r#"<div class="filterbar" id="filters-character-list" aria-live="polite" aria-atomic="true"></div>"#,
            "filterbar must be a childless stable morph target when nothing \
             is selected, got: {out}"
        );
    }

    /// One chip per selected option, with the remove aria-label, the
    /// decorative aria-hidden "×", and a toggle-off href; plus "Clear all".
    #[test]
    fn active_filters_one_chip_per_selected_option() {
        let groups = vec![
            make_group("role", "Role", vec![make_option("R_01", "Main", 12, true)]),
            make_group(
                "keyword",
                "Keyword",
                vec![
                    make_option("K_001", "Wonderland", 18, false),
                    make_option("K_002", "Adventure", 22, true),
                ],
            ),
        ];
        let cfg = make_cfg("character-list", "/alice/characters", Some("role=R_01&keyword=K_002"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, None).into_string();

        let chip_count = out.matches("class=\"filterchip\"").count();
        assert_eq!(
            chip_count, 2,
            "exactly 2 options selected → 2 chips, got {chip_count} in: {out}"
        );
        assert!(
            out.contains(r#"aria-label="Remove filter: Main""#),
            "chip must carry the remove aria-label, got: {out}"
        );
        assert!(
            out.contains(r#"aria-label="Remove filter: Adventure""#),
            "chip must carry the remove aria-label, got: {out}"
        );
        assert!(
            out.contains(r#"<span class="filterchip__x" aria-hidden="true">×</span>"#),
            "chip must contain the decorative aria-hidden × glyph, got: {out}"
        );
        // Toggle-off href for the Role chip: removes role=R_01, keeps keyword=K_002.
        assert!(
            out.contains(r#"href="/alice/characters?keyword=K_002""#),
            "Role chip href must toggle role=R_01 OFF (keeping keyword=K_002), got: {out}"
        );
        assert!(
            out.contains("class=\"filterbar__clear\""),
            "Clear all link must be present, got: {out}"
        );
        assert!(
            out.contains(">Clear all<"),
            "Clear all link text must read 'Clear all', got: {out}"
        );
    }

    /// filterbar id is always `filters-{list_id}`, populated or empty.
    #[test]
    fn active_filters_id_is_filters_prefix_plus_list_id() {
        let groups = vec![make_group("role", "Role", vec![make_option("R_01", "Main", 12, true)])];
        let cfg = make_cfg("character-list", "/alice/characters", Some("role=R_01"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, None).into_string();
        assert!(
            out.contains(r#"id="filters-character-list""#),
            "filterbar id must be 'filters-character-list', got: {out}"
        );
    }

    // ── Layer-3: insta snapshots — render_active_filters ──────────────────────

    /// Populated filterbar: two chips (from two groups) + Clear all.
    #[test]
    fn snapshot_active_filters_populated() {
        let groups = vec![
            make_group("role", "Role", vec![make_option("R_01", "Main character", 12, true)]),
            make_group("keyword", "Keyword", vec![make_option("K_002", "Adventure", 22, true)]),
        ];
        let cfg = make_cfg(
            "character-list",
            "/alice-in-daschland/characters",
            Some("lang=en&role=R_01&keyword=K_002"),
        );
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, None).into_string();
        insta::assert_snapshot!(out);
    }

    /// Empty filterbar: no option selected anywhere.
    #[test]
    fn snapshot_active_filters_empty() {
        let groups = vec![make_group(
            "role",
            "Role",
            vec![make_option("R_01", "Main character", 12, false)],
        )];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", Some("lang=en"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, None).into_string();
        insta::assert_snapshot!(out);
    }

    // ── Layer-1/3: query chip ────────────────────────

    #[test]
    fn active_filters_non_empty_with_query_only_no_facets_selected() {
        let groups = vec![make_group(
            "role",
            "Role",
            vec![make_option("R_01", "Main character", 12, false)],
        )];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", Some("q=rab"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, Some("rab")).into_string();
        assert!(
            out.contains(r#"class="filterchip filterchip--query""#),
            "an active query with no facet selected must still render the \
             query chip, got: {out}"
        );
        assert!(
            !out.contains(
                r#"<div class="filterbar" id="filters-character-list" aria-live="polite" aria-atomic="true"></div>"#
            ),
            "the filterbar must NOT be the empty childless stable target when \
             a query is active, got: {out}"
        );
    }

    /// `query: None` (no active search) preserves the pre-step-9 empty-bar
    /// behaviour exactly — no query chip.
    #[test]
    fn active_filters_no_query_chip_when_query_none() {
        let groups = vec![make_group("role", "Role", vec![make_option("R_01", "Main", 12, true)])];
        let cfg = make_cfg("character-list", "/alice/characters", Some("role=R_01"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, None).into_string();
        assert!(
            !out.contains("filterchip--query"),
            "query: None must render no query chip at all, got: {out}"
        );
    }

    /// Query chip renders BEFORE the facet chips.
    #[test]
    fn active_filters_query_chip_renders_before_facet_chips() {
        let groups = vec![make_group(
            "role",
            "Role",
            vec![make_option("R_01", "Main character", 12, true)],
        )];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", Some("q=rab&role=R_01"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, Some("rab")).into_string();
        let query_chip_pos = out.find("filterchip--query").expect("query chip must be present");
        let facet_chip_pos = out
            .find(r#"aria-label="Remove filter: Main character""#)
            .expect("facet chip must be present");
        assert!(
            query_chip_pos < facet_chip_pos,
            "the query chip must render before the facet chips, got: {out}"
        );
    }

    /// "Clear all"'s href in `render_active_filters` drops `q`, the facet
    /// key, and `page`, leaving the bare path when nothing else remains.
    #[test]
    fn active_filters_clear_all_href_drops_query_and_facet() {
        let groups = vec![make_group("role", "Role", vec![make_option("R_01", "Main", 12, true)])];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", Some("q=rab&role=R_01"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, Some("rab")).into_string();
        assert!(
            out.contains(r#"class="filterbar__clear" href="/alice-in-daschland/characters">"#),
            "Clear all must drop both q and role, leaving the bare path, got: {out}"
        );
    }

    /// A `<script>`-bearing query renders escaped inside the chip's `.q`
    /// span (reflected-input safety — never `PreEscaped`).
    #[test]
    fn active_filters_query_chip_escapes_hostile_query() {
        let groups: Vec<FacetGroup> = vec![];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", Some("q=%3Cscript%3E"));
        let lang = make_lang("en");
        let hostile_q = "<script>alert(1)</script>";
        let out = render_active_filters(&groups, &cfg, &lang, Some(hostile_q)).into_string();
        assert!(
            !out.contains("<script>alert(1)</script>"),
            "a hostile query must never render as raw, unescaped markup, got: {out}"
        );
        assert!(
            out.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "the hostile query must render HTML-escaped inside the chip, got: {out}"
        );
    }

    // ── Layer-3: insta snapshots — query chip ─────────────────────────────────

    /// Query chip alone (no facet selected).
    #[test]
    fn snapshot_active_filters_query_chip_only() {
        let groups = vec![make_group(
            "role",
            "Role",
            vec![make_option("R_01", "Main character", 12, false)],
        )];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", Some("q=rab"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, Some("rab")).into_string();
        insta::assert_snapshot!(out);
    }

    /// Query chip + a selected facet chip side by side.
    #[test]
    fn snapshot_active_filters_query_and_facet_chips() {
        let groups = vec![make_group(
            "role",
            "Role",
            vec![make_option("R_01", "Main character", 12, true)],
        )];
        let cfg = make_cfg("character-list", "/alice-in-daschland/characters", Some("q=rab&role=R_01"));
        let lang = make_lang("en");
        let out = render_active_filters(&groups, &cfg, &lang, Some("rab")).into_string();
        insta::assert_snapshot!(out);
    }
}
