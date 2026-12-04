//! Per-request highlighting: which nodes to mark, and whether to mark them.
//!
//! Highlighting is **view state, not configuration** — it is per-request
//! and never touches `view_config` or any IR table. Both surfaces parse
//! it from their own query params and pass it in as plain data, the same
//! way `value_variants` reaches the render path, so the viewer stays
//! free of `axum` and of app state.
//!
//! The marker class this produces is [`HIGHLIGHT_CLASS`]; the matching
//! itself lives in [`crate::ir::query::list_highlight_matches`], called
//! by `render_chunk` where the node range is known.

use std::collections::HashMap;

pub use crate::prefix::HIGHLIGHT_CLASS;

/// What to select, and whether to highlight it.
///
/// `elem` selects by TEI local name (case-insensitive). `attr` +
/// `attr_value` select by attribute pair, and are only meaningful
/// together. `highlight` folds "absent" and `hi=false` into one state:
/// both render exactly as if no params were given.
#[derive(Debug, Default, Clone)]
pub struct HighlightSpec {
    pub elem: Option<String>,
    pub attr: Option<String>,
    pub attr_value: Option<String>,
    pub highlight: bool,
}

impl HighlightSpec {
    /// Build a spec from a decoded query string.
    ///
    /// Takes a string map rather than a `Deserialize` struct on purpose.
    /// `serde_urlencoded` — what axum's typed `Query` uses — errors on
    /// anything but `true`/`false` for a `bool`, so `?hi=1`, `?hi=TRUE`
    /// and a bare `?hi` would reject the **whole** request and cost the
    /// reader the page. Deserializing into `Result<Query<T>, _>` is no
    /// better: the rejection covers every field, so a malformed `hi`
    /// would discard a perfectly good selection along with it.
    ///
    /// Only `"true"` enables highlighting. Absent, `hi=false` and any
    /// unparseable value all mean "off" — one branch, so the three
    /// URL states cannot drift into three behaviours. `hi=false` still
    /// keeps the selection in the URL, so a toggle can flip the intent
    /// without losing what was selected.
    pub fn from_query_map(q: &HashMap<String, String>) -> Self {
        Self {
            elem: q.get("elem").cloned(),
            attr: q.get("attr").cloned(),
            attr_value: q.get("attr-value").cloned(),
            highlight: q.get("hi").is_some_and(|v| v == "true"),
        }
    }

    /// Whether this spec names something the matcher can look up.
    ///
    /// Not "any field set": `attr` and `attr_value` are only a selection
    /// as a pair, so a lone one of either is no criterion. An empty
    /// value is no criterion either — `?elem=` would otherwise run a
    /// scan that cannot match.
    ///
    /// `render_chunk` guards the match query on this together with
    /// `highlight`, which is what keeps the no-params path byte-identical
    /// to a render with no spec at all.
    pub fn has_criterion(&self) -> bool {
        fn present(v: &Option<String>) -> bool {
            v.as_deref().is_some_and(|s| !s.is_empty())
        }
        present(&self.elem) || (present(&self.attr) && present(&self.attr_value))
    }

    /// The set params as raw `(key, value)` pairs, the single source of the
    /// `hi` spelling rule: a form's hidden inputs and [`Self::to_query_suffix`]
    /// both read it. Empty when nothing is set.
    pub fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut out: Vec<(&'static str, String)> = Vec::new();
        for (key, value) in [
            ("elem", &self.elem),
            ("attr", &self.attr),
            ("attr-value", &self.attr_value),
        ] {
            if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
                out.push((key, value.to_string()));
            }
        }
        // Emit the intent explicitly in BOTH states whenever there is a
        // selection to qualify. `hi=false` renders identically to an absent
        // `hi` (pinned by `absent_and_explicit_false_render_identically`), but
        // it makes the URL self-describing: a dismissed highlight is visibly
        // "off for this selection" rather than indistinguishable from "no
        // highlight was ever asked for", so a toggle can flip it back.
        if !out.is_empty() || self.highlight {
            out.push(("hi", self.highlight.to_string()));
        }
        out
    }

    /// The params as URL query pairs, ready to append to a URL that
    /// already carries at least one param.
    ///
    /// Round-trips [`Self::from_query_map`]: every navigation link that
    /// should preserve a highlight re-emits the spec through this. Values
    /// are percent-encoded — an `attr-value` legitimately contains `#`,
    /// which would otherwise truncate the URL at the fragment.
    ///
    /// Empty when nothing is set, so a link for a plain request is
    /// byte-identical to one built without a spec at all.
    pub fn to_query_suffix(&self) -> String {
        self.pairs()
            .into_iter()
            .map(|(key, value)| format!("&{key}={}", urlencoding::encode(&value)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn only_the_exact_string_true_enables_highlighting() {
        assert!(HighlightSpec::from_query_map(&q(&[("hi", "true")])).highlight);
        // Everything else is "off" — one branch, so absent, explicit
        // false and malformed cannot drift into three behaviours.
        for value in ["false", "1", "0", "TRUE", "True", "yes", ""] {
            assert!(
                !HighlightSpec::from_query_map(&q(&[("hi", value)])).highlight,
                "`hi={value}` must not enable highlighting"
            );
        }
        assert!(!HighlightSpec::from_query_map(&q(&[])).highlight);
    }

    /// The point of parsing a map by hand: a malformed intent must not
    /// take a valid selection down with it.
    #[test]
    fn a_malformed_hi_keeps_the_selection() {
        let spec = HighlightSpec::from_query_map(&q(&[("elem", "persname"), ("hi", "1")]));
        assert_eq!(spec.elem.as_deref(), Some("persname"));
        assert!(!spec.highlight);
        assert!(spec.has_criterion());
    }

    #[test]
    fn hi_false_keeps_the_selection_so_a_toggle_can_flip_back() {
        let spec = HighlightSpec::from_query_map(&q(&[("elem", "persname"), ("hi", "false")]));
        assert_eq!(spec.elem.as_deref(), Some("persname"));
        assert!(!spec.highlight);
    }

    #[test]
    fn attr_and_value_are_a_criterion_only_as_a_pair() {
        let pair = HighlightSpec::from_query_map(&q(&[("attr", "ref"), ("attr-value", "#K")]));
        assert!(pair.has_criterion());

        for lone in [
            q(&[("attr", "ref")]),
            q(&[("attr-value", "#K")]),
            q(&[("hi", "true")]),
            q(&[]),
        ] {
            assert!(
                !HighlightSpec::from_query_map(&lone).has_criterion(),
                "not a selection: {lone:?}"
            );
        }
    }

    /// A dismissed highlight must stay self-describing: the selection
    /// survives and the intent reads `false`, so a toggle can flip it back
    /// and the URL is distinguishable from "no highlight was ever asked for".
    #[test]
    fn a_dismissed_selection_emits_an_explicit_false() {
        let on = HighlightSpec {
            elem: Some("persname".into()),
            highlight: true,
            ..HighlightSpec::default()
        };
        assert_eq!(on.to_query_suffix(), "&elem=persname&hi=true");

        let off = HighlightSpec { highlight: false, ..on.clone() };
        assert_eq!(off.to_query_suffix(), "&elem=persname&hi=false");

        // Round-trips: parsing the dismissed URL keeps the selection and
        // reads the intent as off.
        let reparsed = HighlightSpec::from_query_map(&q(&[("elem", "persname"), ("hi", "false")]));
        assert_eq!(reparsed.elem.as_deref(), Some("persname"));
        assert!(!reparsed.highlight);
        assert!(reparsed.has_criterion());
    }

    /// With no selection there is nothing to qualify, so a bare request must
    /// stay byte-identical — nav links for a plain reader are unchanged.
    #[test]
    fn no_selection_emits_no_intent_at_all() {
        assert_eq!(HighlightSpec::default().to_query_suffix(), "");
        let hi_only = HighlightSpec { highlight: true, ..HighlightSpec::default() };
        assert_eq!(hi_only.to_query_suffix(), "&hi=true");
    }

    #[test]
    fn the_hyphenated_key_is_read_as_attr_value() {
        let spec = HighlightSpec::from_query_map(&q(&[("attr-value", "#KELLER.G")]));
        assert_eq!(spec.attr_value.as_deref(), Some("#KELLER.G"));
    }
}
