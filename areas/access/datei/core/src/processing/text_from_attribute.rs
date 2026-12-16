//! Per-view `text.from_attribute` rules: an element that carries the named
//! attribute shows the attribute's value as its whole content.
//!
//! [`apply`] runs before the whitespace rules, which then decide on the
//! rendered text.

use std::collections::HashSet;

use crate::config::TextFromAttributeRule;
use crate::ir::{NodeId, RenderEvent};

/// Replace the content of every element a rule names and whose `attrs`
/// carry the rule's attribute with one [`RenderEvent::Text`] holding the
/// value (none for an empty value).
///
/// - `Open` and `Close` stay.
/// - The `Text` carries the id of the first dropped text node.
/// - An element without a text node stays as in the source.
/// - The returned set holds the elements emptied by an empty value, which the whitespace rules look
///   past.
/// - The stream stays balanced.
pub fn apply(events: Vec<RenderEvent>, rules: &[TextFromAttributeRule]) -> (Vec<RenderEvent>, HashSet<NodeId>) {
    let mut emptied = HashSet::new();
    if rules.is_empty() {
        return (events, emptied);
    }
    let mut out = Vec::with_capacity(events.len());
    let mut iter = events.into_iter();
    while let Some(event) = iter.next() {
        let RenderEvent::Open { node_id, name, attrs, .. } = &event else {
            out.push(event);
            continue;
        };
        let value = rules
            .iter()
            .find(|r| &r.element == name)
            .and_then(|r| attrs.iter().find(|(key, _)| key == &r.attribute))
            .map(|(_, value)| value.clone());
        let element_id = *node_id;
        out.push(event);
        let Some(value) = value else {
            continue;
        };
        let mut content = take_content(&mut iter);
        let close = content.pop();
        let first_text = content.iter().find_map(|e| match e {
            RenderEvent::Text { node_id, .. } => Some(*node_id),
            _ => None,
        });
        match first_text {
            None => out.extend(content),
            Some(_) if value.is_empty() => {
                emptied.insert(element_id);
            }
            Some(node_id) => out.push(RenderEvent::Text { node_id, text: value }),
        }
        out.extend(close);
    }
    (out, emptied)
}

/// The events up to and including the `Close` matching the `Open` just read.
fn take_content(iter: &mut impl Iterator<Item = RenderEvent>) -> Vec<RenderEvent> {
    let mut depth = 1_usize;
    let mut content = Vec::new();
    for event in iter {
        match event {
            RenderEvent::Open { .. } => depth += 1,
            RenderEvent::Close { .. } => depth -= 1,
            _ => {}
        }
        content.push(event);
        if depth == 0 {
            break;
        }
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(element: &str, attribute: &str) -> TextFromAttributeRule {
        TextFromAttributeRule { element: element.into(), attribute: attribute.into() }
    }

    fn open(id: i64, name: &str, attrs: &[(&str, &str)]) -> RenderEvent {
        RenderEvent::Open {
            node_id: NodeId(id),
            name: name.into(),
            namespace: None,
            xml_id: None,
            durable_id: None,
            datei_attrs: vec![],
            attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }

    fn close(name: &str) -> RenderEvent {
        RenderEvent::Close { name: name.into(), namespace: None }
    }

    fn text(id: i64, text: &str) -> RenderEvent {
        RenderEvent::Text { node_id: NodeId(id), text: text.into() }
    }

    fn norm() -> Vec<TextFromAttributeRule> {
        vec![rule("w", "norm")]
    }

    #[test]
    fn the_value_replaces_the_content_including_child_elements() {
        let events = vec![
            open(1, "w", &[("norm", "und")]),
            text(2, "v"),
            open(3, "unclear", &[]),
            text(4, "n"),
            close("unclear"),
            text(5, "d"),
            close("w"),
        ];
        let (out, emptied) = apply(events, &norm());
        assert_eq!(out, vec![open(1, "w", &[("norm", "und")]), text(2, "und"), close("w")]);
        assert!(emptied.is_empty());
    }

    #[test]
    fn an_empty_value_leaves_the_element_without_content() {
        let events = vec![open(1, "w", &[("norm", "")]), text(2, "schaften"), close("w")];
        let (out, emptied) = apply(events, &norm());
        assert_eq!(out, vec![open(1, "w", &[("norm", "")]), close("w")]);
        assert_eq!(emptied, HashSet::from([NodeId(1)]));
    }

    #[test]
    fn an_element_without_the_attribute_keeps_its_events() {
        let events = vec![
            open(1, "w", &[("lemma", "x")]),
            text(2, "y"),
            close("w"),
            open(3, "pc", &[("norm", "z")]),
            text(4, ","),
            close("pc"),
        ];
        let (out, emptied) = apply(events.clone(), &norm());
        assert_eq!(out, events);
        assert!(emptied.is_empty());
    }

    #[test]
    fn siblings_and_surrounding_nodes_keep_their_order() {
        let events = vec![
            open(1, "p", &[]),
            text(2, "a "),
            open(3, "w", &[("norm", "B")]),
            text(4, "b"),
            close("w"),
            text(5, " c "),
            open(6, "w", &[("norm", "D")]),
            text(7, "d"),
            close("w"),
            close("p"),
        ];
        let (out, _) = apply(events, &norm());
        assert_eq!(
            out,
            vec![
                open(1, "p", &[]),
                text(2, "a "),
                open(3, "w", &[("norm", "B")]),
                text(4, "B"),
                close("w"),
                text(5, " c "),
                open(6, "w", &[("norm", "D")]),
                text(7, "D"),
                close("w"),
                close("p"),
            ]
        );
    }

    #[test]
    fn a_ruled_element_inside_a_ruled_element_goes_with_its_parent() {
        let events = vec![
            open(1, "w", &[("norm", "outer")]),
            open(2, "w", &[("norm", "inner")]),
            text(3, "x"),
            close("w"),
            close("w"),
        ];
        let (out, _) = apply(events, &norm());
        assert_eq!(out, vec![open(1, "w", &[("norm", "outer")]), text(3, "outer"), close("w")]);
    }

    #[test]
    fn no_rules_leave_the_events_identical() {
        let events = vec![open(1, "w", &[("norm", "x")]), text(2, "y"), close("w")];
        let (out, emptied) = apply(events.clone(), &[]);
        assert_eq!(out, events);
        assert!(emptied.is_empty());
    }

    #[test]
    fn an_element_without_a_text_node_keeps_its_events() {
        let events = vec![open(7, "w", &[("norm", "x")]), close("w")];
        let (out, emptied) = apply(events.clone(), &norm());
        assert_eq!(out, events);
        assert!(emptied.is_empty());
    }

    #[test]
    fn a_replaced_elements_end_gap_goes_with_its_content_and_its_start_gap_stays() {
        let events = vec![
            open(1, "p", &[]),
            text(2, "a"),
            RenderEvent::Space,
            open(3, "w", &[("norm", "X")]),
            text(4, "x"),
            RenderEvent::Space,
            close("w"),
            close("p"),
        ];
        let (out, _) = apply(events, &norm());
        assert_eq!(
            out,
            vec![
                open(1, "p", &[]),
                text(2, "a"),
                RenderEvent::Space,
                open(3, "w", &[("norm", "X")]),
                text(4, "X"),
                close("w"),
                close("p"),
            ]
        );
    }
}
