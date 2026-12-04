//! A request's hidden names: the witnesses a reader has hidden (`hide`)
//! and the slots they have hidden (`hide-slot`).
//!
//! Both are comma-separated lists of names that never contain a comma:
//! witness ids are `xml:id`s (NCNames) and a slot name matches
//! `[a-z0-9]+(-[a-z0-9]+)*`. They are reading state of the request, not
//! configuration. [`HiddenNames::canonical`] gives the form every link
//! writes: the view's own order (the union column axis, the hideable
//! slots in grid order), names the view does not have dropped.

use std::collections::{HashMap, HashSet};

/// The names a request hides under one query key, without repeats.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HiddenNames(Vec<String>);

impl HiddenNames {
    /// Read `key` from a decoded query map.
    pub fn from_query_map(q: &HashMap<String, String>, key: &str) -> Self {
        Self::parse(q.get(key).map(String::as_str).unwrap_or(""))
    }

    /// Comma-separated names: items trimmed, empty items and repeats
    /// dropped, the rest in first-seen order.
    pub fn parse(raw: &str) -> Self {
        let mut seen: HashSet<&str> = HashSet::new();
        let names = raw
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty() && seen.insert(name))
            .map(str::to_string)
            .collect();
        Self(names)
    }

    /// The selection as the view names it: in the order of `known`, names
    /// that are not in it dropped.
    pub fn canonical(&self, known: &[String]) -> HiddenNames {
        Self(known.iter().filter(|name| self.contains(name)).cloned().collect())
    }

    /// The names in a fixed order: shorter first, then alphabetical. For
    /// all-digit names that is numeric order; other names only get a
    /// stable order.
    pub fn sorted(mut self) -> Self {
        self.0.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        self
    }

    /// The names with `name` added, when it is not one already.
    pub fn with(&self, name: &str) -> Self {
        let mut names = self.0.clone();
        if !self.contains(name) {
            names.push(name.to_string());
        }
        Self(names)
    }

    /// The names without `name`.
    pub fn without(&self, name: &str) -> Self {
        Self(self.0.iter().filter(|n| *n != name).cloned().collect())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.iter().any(|hidden| hidden == name)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The names as the value `a,b`, unencoded: for a form's hidden input,
    /// which the browser encodes on submit. Never for a URL.
    pub fn to_value(&self) -> String {
        self.0.join(",")
    }

    /// The names as the value `a,b` for a URL: each name percent-encoded,
    /// the commas between them not.
    pub fn to_query_value(&self) -> String {
        let names: Vec<_> = self.0.iter().map(|name| urlencoding::encode(name)).collect();
        names.join(",")
    }

    /// The names space-separated, for `data-hidden-slots`.
    pub fn to_attribute_value(&self) -> String {
        self.0.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(h: &HiddenNames) -> Vec<&str> {
        h.0.iter().map(String::as_str).collect()
    }

    fn known(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn absent_hides_nothing() {
        assert!(HiddenNames::from_query_map(&HashMap::new(), "hide").is_empty());
        assert!(HiddenNames::parse("").is_empty());
    }

    #[test]
    fn items_are_trimmed_deduplicated_and_keep_first_seen_order() {
        let q = HashMap::from([("hide".to_string(), "a,,b, a ,c".to_string())]);
        let h = HiddenNames::from_query_map(&q, "hide");
        assert_eq!(names(&h), ["a", "b", "c"]);
        assert!(h.contains("b"));
        assert!(!h.contains("d"));
    }

    #[test]
    fn canonical_follows_the_known_order_not_the_requests() {
        let h = HiddenNames::parse("c,a");
        assert_eq!(names(&h.canonical(&known(&["a", "b", "c"]))), ["a", "c"]);
    }

    #[test]
    fn canonical_drops_unknown_names() {
        let h = HiddenNames::parse("a,zzz,b");
        assert_eq!(names(&h.canonical(&known(&["a", "b"]))), ["a", "b"]);
        let none = HiddenNames::parse("x,y").canonical(&known(&["a"]));
        assert_eq!(none, HiddenNames::default());
    }

    #[test]
    fn the_query_value_encodes_each_name_and_keeps_the_commas() {
        let h = HiddenNames(vec!["a'b".into(), "c\"d".into(), "</e&f g>".into(), "wé".into()]);
        let value = h.to_query_value();
        for bad in ['\'', '"', '<', '>', '/', '&', ' ', 'é'] {
            assert!(!value.contains(bad), "{bad:?} leaked into {value}");
        }
        assert_eq!(value.matches(',').count(), 3);
        let decoded: Vec<String> = value
            .split(',')
            .map(|name| urlencoding::decode(name).unwrap().into_owned())
            .collect();
        assert_eq!(decoded, h.0);
    }

    #[test]
    fn values_render_for_the_query_and_the_attribute() {
        let h = HiddenNames::parse("toc,notes");
        assert_eq!(h.to_value(), "toc,notes");
        assert_eq!(h.to_attribute_value(), "toc notes");
    }
}
