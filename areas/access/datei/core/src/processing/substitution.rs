//! Substitution: where a view opts in, an element that carries the selected
//! level's form as an attribute shows that form in place of its text.
//!
//! [`substitute`] runs before the whitespace rules, which then decide on the
//! rendered text.

use std::collections::{HashMap, HashSet};

use crate::config::realisation::{PlaceKind, RealisationName, ViewRealisations, TEXT_LEVEL};
use crate::ir::{NodeId, RenderEvent};
use crate::prefix::{SUBSTITUTED_LEVEL_ATTR, SUBSTITUTED_REALISATION_ATTR, SUBSTITUTED_TEXT_ATTR};
use crate::processing::realisation::{Declaration, SelectedLevels};

/// Elements whose subtrees survive inside a substituted element.
const KEPT_ELEMENTS: [&str; 8] = ["lb", "pb", "cb", "milestone", "gb", "anchor", "note", "ptr"];

/// What substitution reads for one request: the analysed declaration, the level each realisation
/// shows and the view's settings. Built once per request; the default substitutes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RealisationRender {
    decl: Declaration,
    selected: SelectedLevels,
    view: ViewRealisations,
}

impl RealisationRender {
    pub fn new(decl: Declaration, selected: SelectedLevels, view: ViewRealisations) -> Self {
        Self { decl, selected, view }
    }

    /// The level each realisation shows.
    pub fn selected(&self) -> &SelectedLevels {
        &self.selected
    }

    /// [`substitute`] with this request's declaration, levels and view settings.
    pub fn apply(&self, events: Vec<RenderEvent>) -> (Vec<RenderEvent>, HashSet<NodeId>) {
        substitute(events, &self.decl, &self.selected, &self.view)
    }
}

/// What substitution does to one element name.
struct Rule<'a> {
    realisation: &'a RealisationName,
    attribute: &'a str,
    level: &'a str,
}

/// The value places of the realisations the view opts in on, by element
/// name, for the level each shows; a realisation that shows no level, shows
/// `text`, or shows a level no value place carries is absent.
fn rules<'a>(
    decl: &'a Declaration,
    selected: &'a SelectedLevels,
    view: &ViewRealisations,
) -> HashMap<&'a str, Vec<Rule<'a>>> {
    let mut by_element: HashMap<&str, Vec<Rule<'_>>> = HashMap::new();
    for realisation in &decl.realisations {
        if !view.get(realisation.name()).is_some_and(|v| v.substitute) {
            continue;
        }
        let Some(level) = selected.level_of(realisation.name()) else {
            continue;
        };
        if level.as_str() == TEXT_LEVEL {
            continue;
        }
        for place in realisation.places() {
            let PlaceKind::Value { attribute } = place.kind() else {
                continue;
            };
            if attribute.as_str() != level.as_str() {
                continue;
            }
            by_element.entry(place.element().as_str()).or_default().push(Rule {
                realisation: realisation.name(),
                attribute: attribute.as_str(),
                level: level.as_str(),
            });
        }
    }
    by_element
}

/// Replace the text of every element a value place names, where the view
/// opts in and the realisation shows a level other than `text`, with the
/// element's attribute of that level.
///
/// - An element without the attribute stays as in the source.
/// - The text and the text-bearing inline markup are replaced by one [`RenderEvent::Text`] holding
///   the form, keyed to the first replaced text node, or to the element when it had none.
/// - Milestones, `note`, `ptr` (whole subtrees), labels and images stay, after the form, in source
///   order.
/// - An empty form leaves the element without text; the returned set holds such elements, which the
///   whitespace rules look past.
/// - The element carries `datei_attrs` naming the realisation, the level and the replaced text.
pub fn substitute(
    events: Vec<RenderEvent>,
    decl: &Declaration,
    selected: &SelectedLevels,
    view: &ViewRealisations,
) -> (Vec<RenderEvent>, HashSet<NodeId>) {
    let mut emptied = HashSet::new();
    let rules = rules(decl, selected, view);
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
        let found = rules.get(name.as_str()).and_then(|candidates| {
            candidates.iter().find_map(|rule| {
                attrs
                    .iter()
                    .find(|(key, _)| key == rule.attribute)
                    .map(|(_, value)| (rule, value.clone()))
            })
        });
        let Some((rule, form)) = found else {
            out.push(event);
            continue;
        };
        let element_id = *node_id;
        let mut open = event;
        let mut content = take_content(&mut iter);
        let close = content.pop();

        let (kept, replaced, first_text) = split_content(content);
        if let RenderEvent::Open { datei_attrs, .. } = &mut open {
            datei_attrs.push((SUBSTITUTED_REALISATION_ATTR.to_string(), rule.realisation.as_str().to_string()));
            datei_attrs.push((SUBSTITUTED_LEVEL_ATTR.to_string(), rule.level.to_string()));
            datei_attrs.push((SUBSTITUTED_TEXT_ATTR.to_string(), replaced));
        }
        out.push(open);
        if form.is_empty() {
            emptied.insert(element_id);
        } else {
            out.push(RenderEvent::Text { node_id: first_text.unwrap_or(element_id), text: form });
        }
        out.extend(kept);
        out.extend(close);
    }
    (out, emptied)
}

/// The content of a substituted element split into the events that stay,
/// the text that goes (in source order) and the first text node that goes.
fn split_content(content: Vec<RenderEvent>) -> (Vec<RenderEvent>, String, Option<NodeId>) {
    let mut kept = Vec::new();
    let mut replaced = String::new();
    let mut first_text = None;
    let mut keep_depth = 0_usize;
    for event in content {
        if keep_depth > 0 {
            match &event {
                RenderEvent::Open { .. } => keep_depth += 1,
                RenderEvent::Close { .. } => keep_depth -= 1,
                _ => {}
            }
            kept.push(event);
            continue;
        }
        match event {
            RenderEvent::Open { ref name, .. } if KEPT_ELEMENTS.contains(&name.as_str()) => {
                keep_depth = 1;
                kept.push(event);
            }
            RenderEvent::Text { node_id, text } => {
                first_text.get_or_insert(node_id);
                replaced.push_str(&text);
            }
            RenderEvent::LabelInsert { .. } | RenderEvent::IiifImages { .. } => kept.push(event),
            RenderEvent::Open { .. } | RenderEvent::Close { .. } | RenderEvent::Space => {}
        }
    }
    (kept, replaced, first_text)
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
    use crate::config::realisation::{LevelSelector, ViewRealisation};
    use crate::processing::realisation::{analyse, select_levels};

    fn declaration() -> Declaration {
        #[derive(serde::Deserialize)]
        struct Doc {
            realisation: Vec<crate::config::realisation::Realisation>,
        }
        let doc: Doc = toml::from_str(
            "[[realisation]]\nname = \"spelling\"\nplaces = [ { element = \"w\", attribute = \"norm\" } ]\n",
        )
        .expect("realisation list");
        analyse(&doc.realisation)
    }

    fn view(level: &str, substitute: bool) -> ViewRealisations {
        let name = RealisationName::try_from("spelling".to_string()).unwrap();
        let level = LevelSelector::try_from(level.to_string()).unwrap();
        ViewRealisations::from([(name, ViewRealisation { level: Some(level), substitute })])
    }

    fn run(events: Vec<RenderEvent>, level: &str, substitute_on: bool) -> (Vec<RenderEvent>, HashSet<NodeId>) {
        let decl = declaration();
        let v = view(level, substitute_on);
        let selected = select_levels(&decl, &v, &[]);
        substitute(events, &decl, &selected, &v)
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

    fn marked(id: i64, name: &str, attrs: &[(&str, &str)], replaced: &str, level: &str) -> RenderEvent {
        let RenderEvent::Open { node_id, name, namespace, xml_id, durable_id, attrs, .. } = open(id, name, attrs)
        else {
            unreachable!()
        };
        RenderEvent::Open {
            node_id,
            name,
            namespace,
            xml_id,
            durable_id,
            attrs,
            datei_attrs: vec![
                (SUBSTITUTED_REALISATION_ATTR.into(), "spelling".into()),
                (SUBSTITUTED_LEVEL_ATTR.into(), level.into()),
                (SUBSTITUTED_TEXT_ATTR.into(), replaced.into()),
            ],
        }
    }

    fn close(name: &str) -> RenderEvent {
        RenderEvent::Close { name: name.into(), namespace: None }
    }

    fn text(id: i64, text: &str) -> RenderEvent {
        RenderEvent::Text { node_id: NodeId(id), text: text.into() }
    }

    fn label(text: &str) -> RenderEvent {
        RenderEvent::LabelInsert { text: text.into() }
    }

    #[test]
    fn test_substitute_without_attribute_at_norm_unchanged() {
        let events = vec![open(1, "w", &[("lemma", "x")]), text(2, "y"), close("w")];
        let (out, emptied) = run(events.clone(), "norm", true);
        assert_eq!(out, events);
        assert!(emptied.is_empty());
    }

    #[test]
    fn test_substitute_unchanged_when_not_applicable() {
        let events = vec![open(1, "w", &[("norm", "n")]), text(2, "y"), close("w")];
        for (level, on) in [("text", true), ("norm", false)] {
            let (out, emptied) = run(events.clone(), level, on);
            assert_eq!(out, events, "level {level}, substitute {on}");
            assert!(emptied.is_empty());
        }
    }

    #[test]
    fn test_substitute_with_markup_replaces_text_and_marks_element() {
        let events = vec![
            open(1, "w", &[("norm", "und")]),
            text(2, " v"),
            open(3, "unclear", &[]),
            text(4, "n "),
            close("unclear"),
            close("w"),
        ];
        let (out, emptied) = run(events, "norm", true);
        assert_eq!(
            out,
            vec![
                marked(1, "w", &[("norm", "und")], " vn ", "norm"),
                text(2, "und"),
                close("w")
            ]
        );
        assert!(emptied.is_empty());
    }

    #[test]
    fn test_substitute_keeps_note_after_the_text() {
        let events = vec![
            open(1, "w", &[("norm", "N")]),
            text(2, "a"),
            open(3, "note", &[]),
            text(4, "inner"),
            open(5, "hi", &[]),
            close("hi"),
            close("note"),
            text(6, "b"),
            close("w"),
        ];
        let (out, _) = run(events, "norm", true);
        assert_eq!(
            out,
            vec![
                marked(1, "w", &[("norm", "N")], "ab", "norm"),
                text(2, "N"),
                open(3, "note", &[]),
                text(4, "inner"),
                open(5, "hi", &[]),
                close("hi"),
                close("note"),
                close("w"),
            ]
        );
    }

    #[test]
    fn test_substitute_keeps_milestone_inside() {
        let events = vec![
            open(1, "w", &[("norm", "N")]),
            text(2, "a"),
            open(3, "pb", &[]),
            close("pb"),
            text(4, "b"),
            close("w"),
        ];
        let (out, _) = run(events, "norm", true);
        assert_eq!(
            out,
            vec![
                marked(1, "w", &[("norm", "N")], "ab", "norm"),
                text(2, "N"),
                open(3, "pb", &[]),
                close("pb"),
                close("w"),
            ]
        );
    }

    #[test]
    fn test_substitute_keeps_label_insert_after_the_text() {
        let events = vec![open(1, "w", &[("norm", "N")]), label("L"), text(2, "a"), close("w")];
        let (out, _) = run(events, "norm", true);
        assert_eq!(
            out,
            vec![
                marked(1, "w", &[("norm", "N")], "a", "norm"),
                text(2, "N"),
                label("L"),
                close("w")
            ]
        );
    }

    #[test]
    fn test_substitute_empty_form_empties_element() {
        let events = vec![open(1, "w", &[("norm", "")]), text(2, "schaften"), close("w")];
        let (out, emptied) = run(events, "norm", true);
        assert_eq!(out, vec![marked(1, "w", &[("norm", "")], "schaften", "norm"), close("w")]);
        assert_eq!(emptied, HashSet::from([NodeId(1)]));
    }

    #[test]
    fn test_substitute_element_without_text_keys_form_to_element() {
        let events = vec![open(7, "w", &[("norm", "x")]), close("w")];
        let (out, emptied) = run(events, "norm", true);
        assert_eq!(
            out,
            vec![marked(7, "w", &[("norm", "x")], "", "norm"), text(7, "x"), close("w")]
        );
        assert!(emptied.is_empty());
    }

    #[test]
    fn test_substitute_preserves_whitespace_of_replaced_text() {
        let events = vec![open(1, "w", &[("norm", "x")]), text(2, "  a\n b "), close("w")];
        let (out, _) = run(events, "norm", true);
        assert_eq!(out[0], marked(1, "w", &[("norm", "x")], "  a\n b ", "norm"));
    }
}
