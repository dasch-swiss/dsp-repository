use cpe_core::util::{canonical_param_order, hidden_pairs_dropping, percent_encode_component};
use maud::{html, Markup};
use shared_datastar as datastar;

pub const BROWSE_FRAGMENT_SEGMENT: &str = "_browse";

const NAVIGATE_EXPR: &str = "window.cpe.navigateToView(el)";

pub(crate) fn fetch_view(page_path: &str) -> datastar::Get {
    datastar::get(format!("{}/{BROWSE_FRAGMENT_SEGMENT}", page_path.trim_end_matches('/'))).form()
}

pub fn href_without(path: &str, query: Option<&str>, drop: impl Fn(&str, &str) -> bool) -> String {
    let mut pairs: Vec<String> = hidden_pairs_dropping(query, &["page"])
        .iter()
        .filter(|(key, value)| !drop(key, value))
        .map(|(key, value)| format!("{}={}", percent_encode_component(key), percent_encode_component(value)))
        .collect();
    canonical_param_order(&mut pairs);
    if pairs.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", pairs.join("&"))
    }
}

pub struct BrowseFormCfg<'a> {
    pub list_id: &'a str,
    pub current_path: &'a str,
    pub current_query: Option<&'a str>,
    pub faceted: bool,
}

pub fn render_browse_form(cfg: &BrowseFormCfg<'_>, content: &Markup) -> Markup {
    let lang = hidden_pairs_dropping(cfg.current_query, &[])
        .into_iter()
        .find_map(|(key, value)| (key == "lang" && !value.is_empty()).then_some(value));
    html! {
        form
            .browse-form
            .browse[cfg.faceted]
            .page[cfg.faceted]
            id={ "browse-form-" (cfg.list_id) }
            method="get"
            action=(cfg.current_path)
            autocomplete="off"
            data-on:submit=(NAVIGATE_EXPR)
        {
            @if let Some(lang) = &lang {
                input type="hidden" name="lang" value=(lang);
            }
            (content)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(current_query: Option<&str>, faceted: bool) -> String {
        let cfg = BrowseFormCfg {
            list_id: "books",
            current_path: "/x/books",
            current_query,
            faceted,
        };
        render_browse_form(
            &cfg,
            &html! {
                p { "content" }
            },
        )
        .into_string()
    }

    #[test]
    fn the_form_carries_the_language_and_no_other_pair() {
        for (query, fields) in [
            (Some("q=cat&role=R_01&sort=name&view=grid&page=3&datastar=1&lang=de"), 1),
            (Some("elements=1&checkValidity=1&submit=1&lang=de"), 1),
            (Some("elements=1&checkValidity=1&lang="), 0),
            (None, 0),
        ] {
            let out = form(query, true);
            assert_eq!(out.matches("<input").count(), fields, "{out}");
            assert_eq!(
                out.matches(r#"<input type="hidden" name="lang" value="de">"#).count(),
                fields,
                "{out}"
            );
        }
    }

    #[test]
    fn the_form_navigates_to_the_page_and_restores_nothing_on_back() {
        let out = form(None, false);
        assert!(
            out.starts_with(
                r#"<form class="browse-form" id="browse-form-books" method="get" action="/x/books" autocomplete="off" data-on:submit="window.cpe.navigateToView(el)">"#
            ),
            "{out}"
        );
        assert!(form(None, true).contains(r#"class="browse-form browse page""#));
    }

    #[test]
    fn every_page_has_one_request_for_every_view() {
        assert_eq!(
            fetch_view("/x/books").to_string(),
            "@get('/x/books/_browse', {contentType: 'form'})"
        );
        assert_eq!(fetch_view("/x/").to_string(), "@get('/x/_browse', {contentType: 'form'})");
    }

    #[test]
    fn a_link_drops_the_named_pairs_and_the_page_and_keeps_the_rest() {
        let query = Some("lang=de&role=R_01&role=R_02&view=grid&page=3&q=quantum%20cat");
        let href = |drop: &dyn Fn(&str, &str) -> bool| href_without("/x/books", query, drop);
        assert_eq!(
            href(&|k, v| k == "role" && v == "R_01"),
            "/x/books?role=R_02&q=quantum%20cat&view=grid&lang=de"
        );
        assert_eq!(href(&|k, _| k == "role" || k == "q"), "/x/books?view=grid&lang=de");
        assert_eq!(href(&|_, _| true), "/x/books");
        assert_eq!(href_without("/x/books", None, |_, _| false), "/x/books");
    }

    #[test]
    fn a_link_compares_and_encodes_decoded_pairs() {
        let query = Some("role=a%26b%3Dc%2Bd%20%C3%A9%23&role=a");
        assert_eq!(
            href_without("/x/books", query, |k, v| k == "role" && v == "a&b=c+d é#"),
            "/x/books?role=a"
        );
        assert_eq!(
            href_without("/x/books", query, |k, v| k == "role" && v == "a"),
            "/x/books?role=a%26b%3Dc%2Bd%20%C3%A9%23"
        );
    }
}
