//! The element a request asks the page to put the reader's focus on.
//!
//! A link a reader follows names the element it was on (`focus`), so the
//! page the server answers with can focus that element again. The value is
//! only compared with the ids the page renders: it is never written into
//! the HTML and never used as a selector. Only the link or form that sets
//! the focus carries it ([`href_with`]); no carrier copies it on.

use std::collections::HashMap;

/// The query parameter that carries the focus.
pub const FOCUS_PARAM: &str = "focus";

/// The id a request names as its focus, if any.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Focus(Option<String>);

impl Focus {
    /// Read [`FOCUS_PARAM`] from a decoded query map.
    pub fn from_query_map(q: &HashMap<String, String>) -> Self {
        Self(q.get(FOCUS_PARAM).cloned())
    }

    /// Read [`FOCUS_PARAM`] from a raw query string (without `?`).
    pub fn from_raw_query(raw: &str) -> Self {
        Self(
            url::form_urlencoded::parse(raw.as_bytes())
                .find(|(key, _)| key == FOCUS_PARAM)
                .map(|(_, value)| value.into_owned()),
        )
    }

    /// Whether `id` is the element the request names.
    pub fn is(&self, id: &str) -> bool {
        self.0.as_deref() == Some(id)
    }

    /// Whether the request names an id starting with `prefix`.
    pub fn within(&self, prefix: &str) -> bool {
        self.0.as_deref().is_some_and(|id| id.starts_with(prefix))
    }
}

/// `href` naming `id` as the focus of the page it leads to.
pub fn href_with(href: &str, id: &str) -> String {
    let separator = if href.contains('?') { '&' } else { '?' };
    format!("{href}{separator}{FOCUS_PARAM}={}", urlencoding::encode(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_named_id_is_the_target_and_no_other() {
        let q = HashMap::from([(FOCUS_PARAM.to_string(), "a-b".to_string())]);
        let focus = Focus::from_query_map(&q);
        assert!(focus.is("a-b"));
        assert!(!focus.is("a"));
    }

    #[test]
    fn a_raw_query_names_its_focus_decoded() {
        let focus = Focus::from_raw_query("q=x&focus=a%20b%C3%BC&focus=c");
        assert!(focus.is("a b\u{fc}"));
        assert!(focus.within("a "));
    }

    #[test]
    fn a_href_carries_the_focus_with_the_separator_it_needs() {
        assert_eq!(href_with("/p", "a b"), "/p?focus=a%20b");
        assert_eq!(href_with("/p?x=1", "a"), "/p?x=1&focus=a");
    }
}
