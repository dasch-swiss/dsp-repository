//! Substitution: where a view opts in, an element that carries the selected
//! level's form as an attribute shows that form in place of its text.
//!
//! [`RealisationRender::apply_displayed`] runs before the whitespace rules, which then decide on
//! the rendered text.

use std::collections::{HashMap, HashSet};

use crate::config::realisation::{PlaceKind, RealisationName, ViewRealisations, TEXT_LEVEL};
use crate::ir::{NodeId, RenderEvent};
use crate::prefix::{SUBSTITUTED_LEVEL_ATTR, SUBSTITUTED_REALISATION_ATTR, SUBSTITUTED_TEXT_ATTR};
use crate::processing::hidden_forms::{merge_gaps, not_displayed};
use crate::processing::realisation::{hiding, places_of, Declaration, Hiding, Parent, SelectedLevels};

/// The one place deciding which nested elements survive a substitution; everything else is
/// text-bearing inline markup replaced by the form.
pub const KEPT_ELEMENTS: [&str; 8] = ["lb", "pb", "cb", "milestone", "gb", "anchor", "note", "ptr"];

/// Whether substitution keeps element `name` whole inside a substituted element: its text is not
/// the substituted element's.
pub fn is_kept(name: &str) -> bool {
    KEPT_ELEMENTS.contains(&name)
}

/// What substitution reads for one request: the level each realisation shows and the rules by
/// element name. Built once per request; the default substitutes nothing.
#[derive(Debug, Clone, Default)]
pub struct RealisationRender {
    decl: Declaration,
    selected: SelectedLevels,
    rules: HashMap<String, Vec<Rule>>,
    /// The elements a place of the declaration names, as the element hosting it or as one of its
    /// forms.
    named: HashSet<String>,
}

impl RealisationRender {
    pub fn new(decl: Declaration, selected: SelectedLevels, view: ViewRealisations) -> Self {
        let named = names_of(&decl);
        let found = substituting(&decl, &selected, &view);
        if found.is_empty() {
            return Self { decl, selected, named, ..Self::default() };
        }
        let mut rules: HashMap<String, Vec<Rule>> = HashMap::new();
        for (element, rule) in found {
            rules.entry(element).or_default().push(rule);
        }
        Self { decl, selected, rules, named }
    }

    /// The level each realisation shows.
    pub fn selected(&self) -> &SelectedLevels {
        &self.selected
    }

    /// Whether `element` is named by a place of the declaration, as the element hosting it or as
    /// one of its forms: only such elements need their attributes and children in an [`Above`].
    pub fn names_place(&self, element: &str) -> bool {
        self.named.contains(element)
    }

    /// The place element whose form the page does not display as text for a text node, read from
    /// the elements above the node, nearest first; `None` when the page shows the node's own text.
    /// `sequence` is the token sequence the hit lies in.
    ///
    /// - A form child of a pair place that is not at the selected level hides its text: the place
    ///   element is the host. So does an optional element at level `none`: it is its own host.
    /// - An element a view substitutes replaces its text with the value: the element is the host.
    /// - A node that stands for a value place's attribute ([`Self::attribute_form`]) has the
    ///   element carrying that attribute as host, as its text is the source's, not the attribute's.
    /// - The outermost host wins; the walk ends at an element substitution keeps ([`is_kept`]),
    ///   whose text is not the outer element's.
    pub fn host_of(&self, above: &[Above<'_>], sequence: TokenSequence) -> Option<Hosted> {
        let above = Self::reached(above);
        let children = Self::children_of(above);
        let parent_of = |i: usize| parent_at(above, &children, i);

        let hidden = above
            .iter()
            .enumerate()
            .filter_map(
                |(i, a)| match hiding(&self.decl, &self.selected, a.element, &children[i], parent_of(i))? {
                    Hiding::Form => Some(i + 1),
                    Hiding::Itself => Some(i),
                },
            )
            .max();
        // On a tie the later wins: a hidden form over a replaced text over an attribute.
        let host = [
            self.attribute_form(above, sequence).map(|(at, _)| Hosted::Whole(at)),
            self.replacement(above)
                .map(|(at, value)| Hosted::Replaced { at, chars: value.chars().count() }),
            hidden.map(Hosted::Whole),
        ];
        host.into_iter().flatten().max_by_key(|h| h.at())
    }

    /// The element the view substitutes that holds a text node, read from the elements above it
    /// (nearest first): its position and the value it shows in place of its text. The outermost
    /// such element wins; the walk ends at an element substitution keeps ([`is_kept`]).
    pub fn replacement<'a>(&self, above: &[Above<'a>]) -> Option<(usize, &'a str)> {
        let mut found = None;
        for (i, a) in Self::reached(above).iter().enumerate() {
            if let Some((_, value)) = replacing(&self.rules, a.element, a.attributes) {
                found = Some((i, value));
            }
        }
        found
    }

    /// The element whose attribute a text node of `sequence` stands for, read from the elements
    /// above it (nearest first): its position and the attribute's value; the outermost wins.
    ///
    /// An element hosting a value place whose attribute it carries gives its attribute to one
    /// token sequence and its text to the other: the normalised sequence holds the attribute where
    /// diplomatic search finds the `text` level, and the source sequence holds it where diplomatic
    /// search finds the attribute's level but not `text`. Where it finds both, the source sequence
    /// holds the text and the attribute alike, and a hit there is taken for the text.
    pub fn attribute_form<'a>(&self, above: &[Above<'a>], sequence: TokenSequence) -> Option<(usize, &'a str)> {
        let above = Self::reached(above);
        let children = Self::children_of(above);
        let mut found = None;
        for (i, a) in above.iter().enumerate() {
            let places = places_of(&self.decl, a.element, &children[i], parent_at(above, &children, i));
            let value_place = places.iter().find_map(|m| match m.place.kind() {
                PlaceKind::Value { attribute } => carried(a, attribute.as_str()).map(|value| (m, attribute, value)),
                _ => None,
            });
            let Some((m, attribute, value)) = value_place else {
                continue;
            };
            let Some(realisation) = self.decl.get(m.realisation) else {
                continue;
            };
            let text = realisation.finds(TEXT_LEVEL);
            let stands_for = match sequence {
                TokenSequence::Normalised => text,
                TokenSequence::Source => !text && realisation.finds(attribute.as_str()),
            };
            if stands_for {
                found = Some((i, value));
            }
        }
        found
    }

    /// The elements above a text node up to and including the first one substitution keeps.
    fn reached<'s, 'a>(above: &'s [Above<'a>]) -> &'s [Above<'a>] {
        let end = above
            .iter()
            .position(|a| is_kept(a.element))
            .map_or(above.len(), |kept| kept + 1);
        &above[..end]
    }

    fn children_of<'s>(above: &'s [Above<'_>]) -> Vec<Vec<&'s str>> {
        above.iter().map(|a| a.children.iter().map(String::as_str).collect()).collect()
    }

    /// Replace the text of every element a value place names, where the view opts in and the
    /// realisation shows a level other than `text`, with the element's attribute of that level.
    ///
    /// - An element without the attribute stays as in the source.
    /// - The text and the text-bearing inline markup are replaced by one [`RenderEvent::Text`]
    ///   holding the form, keyed to the first replaced text node, or to the element when it had
    ///   none.
    /// - Milestones, `note`, `ptr` (whole subtrees, substituted in turn), labels and images stay,
    ///   after the form, in source order.
    /// - An empty form leaves the element without text; the returned set holds such elements, which
    ///   the whitespace rules look past.
    /// - The element carries `datei_attrs` naming the realisation, the level and the replaced text.
    /// - A stream that ends inside a substituted element passes through unchanged.
    fn apply(&self, events: Vec<RenderEvent>) -> (Vec<RenderEvent>, HashSet<NodeId>) {
        let mut emptied = HashSet::new();
        if self.rules.is_empty() {
            return (events, emptied);
        }
        let out = substitute(events, &self.rules, &mut emptied);
        (out, emptied)
    }

    /// [`Self::apply`], then the gaps around the forms the selected levels do not display: the
    /// forms stay in the stream, their spaces merge as if they were absent, and the returned set
    /// holds the elements the whitespace rules look past (emptied by substitution or not
    /// displayed). A request with no selected level is left as [`Self::apply`] returns it.
    pub fn apply_displayed(&self, events: Vec<RenderEvent>) -> (Vec<RenderEvent>, HashSet<NodeId>) {
        let (events, mut absent) = self.apply(events);
        if self.selected.iter().next().is_none() {
            return (events, absent);
        }
        let hidden = not_displayed(&events, &self.decl, &self.selected);
        if hidden.is_empty() {
            return (events, absent);
        }
        let events = merge_gaps(&events, &hidden);
        absent.extend(hidden);
        (events, absent)
    }
}

/// An element above a text node: its name, attributes and the names of its element children.
#[derive(Debug, Clone, Copy)]
pub struct Above<'a> {
    pub element: &'a str,
    pub attributes: &'a [(String, String)],
    pub children: &'a [String],
}

/// An [`Above`] that owns what it holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnedAbove {
    pub element: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<String>,
}

impl OwnedAbove {
    pub fn above(&self) -> Above<'_> {
        Above {
            element: &self.element,
            attributes: &self.attributes,
            children: &self.children,
        }
    }
}

/// The element hosting what the page does not display as text for a text node, by its position in
/// the elements above the node, nearest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hosted {
    /// The element's own text is what the page does not show as text: a form at a level other
    /// than the selected one, an optional element at `none`, or a node standing for an attribute
    /// the page does not print.
    Whole(usize),
    /// The element shows a value of `chars` characters in place of its text.
    Replaced { at: usize, chars: usize },
}

impl Hosted {
    /// The host's position in the elements above the node.
    pub fn at(&self) -> usize {
        match *self {
            Self::Whole(at) | Self::Replaced { at, .. } => at,
        }
    }
}

/// The token sequence a hit lies in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenSequence {
    Source,
    Normalised,
}

/// The value of attribute `name` of `above`.
fn carried<'a>(above: &Above<'a>, name: &str) -> Option<&'a str> {
    value_of(above.attributes, name)
}

fn value_of<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// The rule that replaces the text of element `name` carrying `attributes`, and the value it
/// shows: an element shows the first of its places whose attribute it carries. The painters
/// ([`substitute`]) and the landing hosts ([`RealisationRender::replacement`]) both read it here.
fn replacing<'r, 'a>(
    rules: &'r HashMap<String, Vec<Rule>>,
    name: &str,
    attributes: &'a [(String, String)],
) -> Option<(&'r Rule, &'a str)> {
    rules
        .get(name)?
        .iter()
        .find_map(|rule| value_of(attributes, &rule.attribute).map(|value| (rule, value)))
}

/// The names of the elements a place of `decl` names, as the element hosting it or as a form.
fn names_of(decl: &Declaration) -> HashSet<String> {
    let mut named = HashSet::new();
    for place in decl.realisations.iter().flat_map(|r| r.places()) {
        named.insert(place.element().as_str().to_string());
        if let PlaceKind::Pair { forms } = place.kind() {
            named.extend(forms.iter().map(|f| f.as_str().to_string()));
        }
    }
    named
}

/// The parent of the element at `at` among `above`, with its children's names.
fn parent_at<'s>(above: &'s [Above<'_>], children: &'s [Vec<&'s str>], at: usize) -> Option<Parent<'s>> {
    above
        .get(at + 1)
        .map(|p| Parent { element: p.element, children: &children[at + 1] })
}

/// What substitution does to one element name: the attribute is also the level it shows.
#[derive(Debug, Clone)]
struct Rule {
    realisation: RealisationName,
    attribute: String,
}

/// The value places of the realisations the view opts in on, in declaration order, for the level
/// each shows; a realisation that shows no level, shows `text`, or shows a level no value place
/// carries is absent.
fn substituting(decl: &Declaration, selected: &SelectedLevels, view: &ViewRealisations) -> Vec<(String, Rule)> {
    let mut found = Vec::new();
    for realisation in &decl.realisations {
        if !view.get(realisation.name()).is_some_and(|v| v.substitute) {
            continue;
        }
        let Some(level) = selected.level_of(realisation.name()) else {
            continue;
        };
        for place in realisation.places() {
            let PlaceKind::Value { attribute } = place.kind() else {
                continue;
            };
            if attribute.as_str() != level.as_str() {
                continue;
            }
            found.push((
                place.element().as_str().to_string(),
                Rule {
                    realisation: realisation.name().clone(),
                    attribute: attribute.as_str().to_string(),
                },
            ));
        }
    }
    found
}

fn substitute(
    events: Vec<RenderEvent>,
    rules: &HashMap<String, Vec<Rule>>,
    emptied: &mut HashSet<NodeId>,
) -> Vec<RenderEvent> {
    let mut out = Vec::with_capacity(events.len());
    let mut iter = events.into_iter();
    while let Some(event) = iter.next() {
        let RenderEvent::Open { node_id, name, attrs, .. } = &event else {
            out.push(event);
            continue;
        };
        let Some((rule, form)) = replacing(rules, name, attrs).map(|(rule, form)| (rule, form.to_string())) else {
            out.push(event);
            continue;
        };
        let element_id = *node_id;
        let (mut content, closed) = take_content(&mut iter);
        if !closed {
            out.push(event);
            out.extend(content);
            continue;
        }
        let mut open = event;
        let close = content.pop();

        let (kept, replaced, first_text) = split_content(content);
        if let RenderEvent::Open { datei_attrs, .. } = &mut open {
            debug_assert!(datei_attrs.is_empty());
            *datei_attrs = vec![
                (SUBSTITUTED_REALISATION_ATTR.to_string(), rule.realisation.as_str().to_string()),
                (SUBSTITUTED_LEVEL_ATTR.to_string(), rule.attribute.clone()),
                (SUBSTITUTED_TEXT_ATTR.to_string(), replaced),
            ];
        }
        out.push(open);
        if form.is_empty() {
            emptied.insert(element_id);
        } else {
            out.push(RenderEvent::Text { node_id: first_text.unwrap_or(element_id), text: form });
        }
        out.extend(substitute(kept, rules, emptied));
        out.extend(close);
    }
    out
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
            RenderEvent::Open { ref name, .. } if is_kept(name) => {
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

/// The events up to and including the `Close` matching the `Open` just read, and whether that
/// `Close` was reached.
fn take_content(iter: &mut impl Iterator<Item = RenderEvent>) -> (Vec<RenderEvent>, bool) {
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
            return (content, true);
        }
    }
    (content, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::realisation::{LevelSelector, ViewRealisation};
    use crate::processing::realisation::{analyse, select_levels};

    fn declaration(realisations: &str) -> Declaration {
        #[derive(serde::Deserialize)]
        struct Doc {
            realisation: Vec<crate::config::realisation::Realisation>,
        }
        let doc: Doc = toml::from_str(realisations).expect("realisation list");
        analyse(&doc.realisation)
    }

    const SPELLING: &str =
        "[[realisation]]\nname = \"spelling\"\nplaces = [ { element = \"w\", attribute = \"norm\" } ]\n";

    fn view_of(settings: &[(&str, &str, bool)]) -> ViewRealisations {
        settings
            .iter()
            .map(|(name, level, substitute)| {
                let name = RealisationName::try_from(name.to_string()).unwrap();
                let level = LevelSelector::try_from(level.to_string()).unwrap();
                (name, ViewRealisation { level: Some(level), substitute: *substitute })
            })
            .collect()
    }

    fn render_of(realisations: &str, settings: &[(&str, &str, bool)]) -> RealisationRender {
        let decl = declaration(realisations);
        let v = view_of(settings);
        let selected = select_levels(&decl, &v, &[]);
        RealisationRender::new(decl, selected, v)
    }

    fn run(events: Vec<RenderEvent>, level: &str, substitute_on: bool) -> (Vec<RenderEvent>, HashSet<NodeId>) {
        render_of(SPELLING, &[("spelling", level, substitute_on)]).apply(events)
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
    fn test_substitute_unchanged_when_view_does_not_opt_in() {
        let events = vec![open(1, "w", &[("norm", "n")]), text(2, "y"), close("w")];
        let (out, emptied) = run(events.clone(), "norm", false);
        assert_eq!(out, events);
        assert!(emptied.is_empty());
    }

    #[test]
    fn test_substitute_unchanged_at_text_level() {
        let events = vec![open(1, "w", &[("norm", "n")]), text(2, "y"), close("w")];
        let (out, emptied) = run(events.clone(), "text", true);
        assert_eq!(out, events);
        assert!(emptied.is_empty());
    }

    #[test]
    fn test_substitute_uses_the_selected_level_attribute() {
        let two_levels = "[[realisation]]\nname = \"spelling\"\nplaces = [ { element = \"w\", attribute = \"norm\" }, { element = \"w\", attribute = \"reg\" } ]\n";
        let events = vec![open(1, "w", &[("norm", "N"), ("reg", "R")]), text(2, "y"), close("w")];
        let (out, _) = render_of(two_levels, &[("spelling", "reg", true)]).apply(events);
        assert_eq!(out[1], text(2, "R"));
        match &out[0] {
            RenderEvent::Open { datei_attrs, .. } => {
                assert!(datei_attrs.contains(&(SUBSTITUTED_LEVEL_ATTR.to_string(), "reg".to_string())));
            }
            other => panic!("expected an open, got {other:?}"),
        }
    }

    #[test]
    fn test_substitute_truncated_stream_unchanged() {
        let events = vec![open(1, "w", &[("norm", "n")]), text(2, "y")];
        let (out, emptied) = run(events.clone(), "norm", true);
        assert_eq!(out, events);
        assert!(emptied.is_empty());
    }

    #[test]
    fn test_substitute_nested_element_goes_with_the_outer_content() {
        let events = vec![
            open(1, "w", &[("norm", "O")]),
            text(2, "a"),
            open(3, "w", &[("norm", "I")]),
            text(4, "b"),
            close("w"),
            close("w"),
        ];
        let (out, _) = run(events, "norm", true);
        assert_eq!(
            out,
            vec![marked(1, "w", &[("norm", "O")], "ab", "norm"), text(2, "O"), close("w")]
        );
    }

    #[test]
    fn test_substitute_element_inside_kept_note_is_substituted() {
        let events = vec![
            open(1, "w", &[("norm", "O")]),
            text(2, "a"),
            open(3, "note", &[]),
            open(4, "w", &[("norm", "I")]),
            text(5, "b"),
            close("w"),
            close("note"),
            close("w"),
        ];
        let (out, _) = run(events, "norm", true);
        assert_eq!(
            out,
            vec![
                marked(1, "w", &[("norm", "O")], "a", "norm"),
                text(2, "O"),
                open(3, "note", &[]),
                marked(4, "w", &[("norm", "I")], "b", "norm"),
                text(5, "I"),
                close("w"),
                close("note"),
                close("w"),
            ]
        );
    }

    #[test]
    fn test_substitute_two_places_on_one_element_first_declared_wins() {
        let both = "[[realisation]]\nname = \"spelling\"\nplaces = [ { element = \"w\", attribute = \"norm\" } ]\n\
                    [[realisation]]\nname = \"case\"\nplaces = [ { element = \"w\", attribute = \"lower\" } ]\n";
        let events = vec![open(1, "w", &[("lower", "l"), ("norm", "N")]), text(2, "y"), close("w")];
        let render = render_of(both, &[("spelling", "norm", true), ("case", "lower", true)]);
        let (out, _) = render.apply(events);
        assert_eq!(
            out,
            vec![
                marked(1, "w", &[("lower", "l"), ("norm", "N")], "y", "norm"),
                text(2, "N"),
                close("w")
            ]
        );
    }

    #[test]
    fn test_substitute_keeps_ptr_anchor_and_gb_inside() {
        for kept in ["ptr", "anchor", "gb"] {
            let events = vec![
                open(1, "w", &[("norm", "N")]),
                text(2, "a"),
                open(3, kept, &[]),
                close(kept),
                text(4, "b"),
                close("w"),
            ];
            let (out, _) = run(events, "norm", true);
            assert_eq!(
                out,
                vec![
                    marked(1, "w", &[("norm", "N")], "ab", "norm"),
                    text(2, "N"),
                    open(3, kept, &[]),
                    close(kept),
                    close("w"),
                ],
                "kept {kept}"
            );
        }
    }

    #[test]
    fn test_substitute_drops_space_events_inside_the_element() {
        let events = vec![
            open(1, "w", &[("norm", "N")]),
            text(2, "a"),
            RenderEvent::Space,
            close("w"),
        ];
        let (out, _) = run(events, "norm", true);
        assert_eq!(
            out,
            vec![marked(1, "w", &[("norm", "N")], "a", "norm"), text(2, "N"), close("w")]
        );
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
    const PLACES: &str = "[[realisation]]\nname = \"corrections\"\n\
         places = [ { element = \"choice\", forms = [\"sic\", \"corr\"] } ]\n\
         [[realisation]]\nname = \"spelling\"\n\
         places = [ { element = \"w\", attribute = \"norm\" } ]\n\
         [[realisation]]\nname = \"deletions\"\n\
         places = [ { element = \"del\", optional = true } ]\n";

    /// A view's realisation settings as `(realisation, level, substitute)`.
    type Settings<'a> = &'a [(&'a str, &'a str, bool)];

    type Element = OwnedAbove;

    fn element(name: &str, attributes: &[(&str, &str)], children: &[&str]) -> Element {
        OwnedAbove {
            element: name.to_string(),
            attributes: attributes.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            children: children.iter().map(|c| c.to_string()).collect(),
        }
    }

    fn above_of(chain: &[Element]) -> Vec<Above<'_>> {
        chain.iter().map(OwnedAbove::above).collect()
    }

    fn host(settings: Settings, chain: &[Element], sequence: TokenSequence) -> Option<Hosted> {
        render_of(PLACES, settings).host_of(&above_of(chain), sequence)
    }

    #[test]
    fn test_host_of_form_the_level_does_not_show_is_the_place_element() {
        let sic = || {
            [
                element("sic", &[], &[]),
                element("choice", &[], &["sic", "corr"]),
                element("p", &[], &[]),
            ]
        };
        let corr = || {
            [
                element("corr", &[], &[]),
                element("choice", &[], &["sic", "corr"]),
                element("p", &[], &[]),
            ]
        };
        let hidden = Some(Hosted::Whole(1));
        let cases: [(&str, Settings, Vec<Element>, Option<Hosted>); 5] = [
            ("sic under corr", &[("corrections", "corr", false)], sic().into(), hidden),
            ("corr under sic", &[("corrections", "sic", false)], corr().into(), hidden),
            ("sic under sic", &[("corrections", "sic", false)], sic().into(), None),
            ("sic under all", &[("corrections", "all", false)], sic().into(), None),
            (
                "choice without both forms",
                &[("corrections", "corr", false)],
                vec![element("sic", &[], &[]), element("choice", &[], &["sic"])],
                None,
            ),
        ];
        for (name, settings, chain, expected) in cases {
            assert_eq!(host(settings, &chain, TokenSequence::Source), expected, "{name}");
        }
    }

    #[test]
    fn test_host_of_optional_element_at_level_none_is_itself() {
        let chain = [element("del", &[], &[]), element("p", &[], &[])];
        assert_eq!(
            host(&[("deletions", "none", false)], &chain, TokenSequence::Source),
            Some(Hosted::Whole(0))
        );
        assert_eq!(host(&[("deletions", "del", false)], &chain, TokenSequence::Source), None);
    }

    #[test]
    fn test_host_of_value_place_depends_on_substitution_and_the_form_searched() {
        let w = || [element("w", &[("norm", "Outer")], &[]), element("p", &[], &[])];
        let replaced = Some(Hosted::Replaced { at: 0, chars: 5 });
        let attribute = Some(Hosted::Whole(0));
        // (case, view settings, sequence of the hit, host)
        let cases: [(&str, Settings, TokenSequence, Option<Hosted>); 5] = [
            ("substituted", &[("spelling", "norm", true)], TokenSequence::Source, replaced),
            (
                "substituted, attribute hit",
                &[("spelling", "norm", true)],
                TokenSequence::Normalised,
                replaced,
            ),
            (
                "text level, attribute hit",
                &[("spelling", "text", true)],
                TokenSequence::Normalised,
                attribute,
            ),
            (
                "norm level without substitution, attribute hit",
                &[("spelling", "norm", false)],
                TokenSequence::Normalised,
                attribute,
            ),
            (
                "text level, source hit",
                &[("spelling", "text", true)],
                TokenSequence::Source,
                None,
            ),
        ];
        for (name, settings, sequence, expected) in cases {
            assert_eq!(host(settings, &w(), sequence), expected, "{name}");
        }
    }

    #[test]
    fn test_attribute_form_follows_the_sequence_diplomatic_search_routes_it_into() {
        let w = [element("w", &[("norm", "Zeit")], &[]), element("p", &[], &[])];
        let list = |diplomatic: &str| {
            format!(
                "[[realisation]]\nname = \"spelling\"\nplaces = [ {{ element = \"w\", attribute = \"norm\" }} ]\n{diplomatic}"
            )
        };
        let default = list("");
        let routed = list("search = { diplomatic = [\"norm\"] }\n");
        let both = list("search = { diplomatic = [\"text\", \"norm\"] }\n");
        // (case, declaration, sequence of the token, the attribute it stands for)
        let cases: [(&str, &str, TokenSequence, Option<&str>); 6] = [
            ("default, normalised", &default, TokenSequence::Normalised, Some("Zeit")),
            ("default, source", &default, TokenSequence::Source, None),
            ("routed into source, source", &routed, TokenSequence::Source, Some("Zeit")),
            ("routed into source, normalised", &routed, TokenSequence::Normalised, None),
            ("text and attribute in source, source", &both, TokenSequence::Source, None),
            (
                "text and attribute in source, normalised",
                &both,
                TokenSequence::Normalised,
                Some("Zeit"),
            ),
        ];
        for (name, declared, sequence, expected) in cases {
            let render = render_of(declared, &[("spelling", "text", false)]);
            let found = render.attribute_form(&above_of(&w), sequence).map(|(_, value)| value);
            assert_eq!(found, expected, "{name}");
        }
    }

    #[test]
    fn test_replacement_is_the_outermost_substituted_value_up_to_a_kept_element() {
        let render = render_of(PLACES, &[("spelling", "norm", true)]);
        let find = |chain: &[Element]| render.replacement(&above_of(chain)).map(|(at, value)| (at, value.to_string()));
        let nested = [
            element("w", &[("norm", "In")], &[]),
            element("w", &[("norm", "Outer")], &[]),
        ];
        assert_eq!(find(&nested), Some((1, "Outer".to_string())));
        let behind_note = [element("note", &[], &[]), element("w", &[("norm", "Outer")], &[])];
        assert_eq!(find(&behind_note), None);
        assert_eq!(find(&[element("w", &[], &[])]), None);
    }

    #[test]
    fn test_host_of_ends_at_an_element_substitution_keeps() {
        let chain = [
            element("hi", &[], &[]),
            element("note", &[], &[]),
            element("w", &[("norm", "Outer")], &[]),
        ];
        assert_eq!(host(&[("spelling", "norm", true)], &chain, TokenSequence::Source), None);
    }

    #[test]
    fn test_host_of_outermost_host_wins() {
        let chain = [
            element("w", &[("norm", "In")], &[]),
            element("w", &[("norm", "Outer")], &[]),
        ];
        assert_eq!(
            host(&[("spelling", "norm", true)], &chain, TokenSequence::Source),
            Some(Hosted::Replaced { at: 1, chars: 5 })
        );
    }

    /// (case, view settings, chain, the chain position `not_displayed` hides, the host)
    type HidingCase<'a> = (&'a str, Settings<'a>, Vec<Element>, Option<usize>, Option<Hosted>);

    /// The events of `chain` (nearest first) as nested elements around text node 100 `"x"`, each
    /// element's children among its siblings: the element ids count down from the outermost.
    fn events_of(chain: &[Element]) -> Vec<RenderEvent> {
        let mut events = Vec::new();
        let last = chain.len() - 1;
        for (depth, e) in chain.iter().rev().enumerate() {
            let id = (depth + 1) as i64;
            let attrs: Vec<(&str, &str)> = e.attributes.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            events.push(open(id, &e.element, &attrs));
            let inner = (depth < last).then(|| chain[last - depth - 1].element.as_str());
            for (n, child) in e.children.iter().filter(|c| Some(c.as_str()) != inner).enumerate() {
                events.push(open(1000 + 10 * id + n as i64, child, &[]));
                events.push(close(child));
            }
        }
        events.push(text(100, "x"));
        for e in chain {
            events.push(close(&e.element));
        }
        events
    }

    #[test]
    fn test_hosts_agree_with_what_the_painters_render() {
        let render = render_of(PLACES, &[("spelling", "norm", true)]);
        let chains: [(&str, Vec<Element>); 5] = [
            ("a value", vec![element("w", &[("norm", "Outer")], &[])]),
            (
                "nested values",
                vec![
                    element("w", &[("norm", "In")], &[]),
                    element("w", &[("norm", "Outer")], &[]),
                ],
            ),
            (
                "behind a note",
                vec![
                    element("hi", &[], &[]),
                    element("note", &[], &[]),
                    element("w", &[("norm", "Outer")], &[]),
                ],
            ),
            (
                "a value inside the note",
                vec![
                    element("w", &[("norm", "In")], &[]),
                    element("note", &[], &[]),
                    element("w", &[("norm", "Outer")], &[]),
                ],
            ),
            ("no value", vec![element("w", &[], &[]), element("p", &[], &[])]),
        ];
        for (name, chain) in chains {
            let (out, _) = render.apply_displayed(events_of(&chain));
            let host = render.host_of(&above_of(&chain), TokenSequence::Source);
            let shown = out.contains(&text(100, "x"));
            if shown {
                assert_eq!(host, None, "{name}");
                continue;
            }
            let (id, form) = out
                .windows(2)
                .find_map(|w| match (&w[0], &w[1]) {
                    (RenderEvent::Open { node_id, datei_attrs, .. }, RenderEvent::Text { node_id: at, text })
                        if !datei_attrs.is_empty() && *at == NodeId(100) =>
                    {
                        Some((node_id.0, text.clone()))
                    }
                    _ => None,
                })
                .expect("a replaced text has a marked element");
            let at = chain.len() - id as usize;
            assert_eq!(host, Some(Hosted::Replaced { at, chars: form.chars().count() }), "{name}");
        }
    }

    #[test]
    fn test_the_outermost_host_wins_whichever_form_hides_inside_it() {
        // `del` is a form of `subst`; deletions are at `none` as well.
        let places = "[[realisation]]\nname = \"corrections\"\n\
             places = [ { element = \"subst\", forms = [\"del\", \"add\"] } ]\n\
             [[realisation]]\nname = \"deletions\"\n\
             places = [ { element = \"del\", optional = true } ]\n";
        let chain = [
            element("del", &[], &[]),
            element("subst", &[], &["del", "add"]),
            element("p", &[], &[]),
        ];
        let render = render_of(places, &[("corrections", "add", false), ("deletions", "none", false)]);
        assert_eq!(render.host_of(&above_of(&chain), TokenSequence::Source), Some(Hosted::Whole(1)));
    }

    #[test]
    fn test_a_hidden_form_and_a_replaced_text_of_one_element_tie_for_the_hidden_form() {
        let places = "[[realisation]]\nname = \"deletions\"\n\
             places = [ { element = \"del\", optional = true } ]\n\
             [[realisation]]\nname = \"spelling\"\n\
             places = [ { element = \"del\", attribute = \"norm\" } ]\n";
        let chain = [element("del", &[("norm", "x")], &[]), element("p", &[], &[])];
        let render = render_of(places, &[("deletions", "none", false), ("spelling", "norm", true)]);
        assert_eq!(render.host_of(&above_of(&chain), TokenSequence::Source), Some(Hosted::Whole(0)));
    }

    #[test]
    fn test_hiding_agrees_between_the_painters_and_the_hosts() {
        let corrections = "[[realisation]]\nname = \"corrections\"\n\
             places = [ { element = \"choice\", forms = [\"sic\", \"corr\"] } ]\n\
             [[realisation]]\nname = \"deletions\"\n\
             places = [ { element = \"del\", optional = true } ]\n";
        let choice = |inner: &str| {
            vec![
                element(inner, &[], &[]),
                element("choice", &[], &["sic", "corr"]),
                element("p", &[], &[]),
            ]
        };
        let lone = || vec![element("del", &[], &[]), element("p", &[], &[])];
        let cases: [HidingCase; 7] = [
            (
                "form not selected",
                &[("corrections", "corr", false)],
                choice("sic"),
                Some(0),
                Some(Hosted::Whole(1)),
            ),
            ("form selected", &[("corrections", "corr", false)], choice("corr"), None, None),
            ("all forms", &[("corrections", "all", false)], choice("sic"), None, None),
            (
                "optional at none",
                &[("deletions", "none", false)],
                lone(),
                Some(0),
                Some(Hosted::Whole(0)),
            ),
            ("optional shown", &[("deletions", "del", false)], lone(), None, None),
            (
                "inside a hidden form",
                &[("corrections", "corr", false)],
                vec![
                    element("hi", &[], &[]),
                    element("sic", &[], &[]),
                    element("choice", &[], &["sic", "corr"]),
                ],
                Some(1),
                Some(Hosted::Whole(2)),
            ),
            (
                "an optional inside a hidden form",
                &[("corrections", "corr", false), ("deletions", "none", false)],
                vec![
                    element("del", &[], &[]),
                    element("sic", &[], &[]),
                    element("choice", &[], &["sic", "corr"]),
                ],
                Some(1),
                Some(Hosted::Whole(2)),
            ),
        ];
        for (name, settings, chain, hides, expected) in cases {
            let render = render_of(corrections, settings);
            let events = events_of(&chain);
            let hidden = not_displayed(&events, &render.decl, &render.selected);
            let outermost = (0..chain.len())
                .rev()
                .find(|&at| hidden.contains(&NodeId((chain.len() - at) as i64)));
            assert_eq!(outermost, hides, "{name}: painters");
            assert_eq!(
                render.host_of(&above_of(&chain), TokenSequence::Source),
                expected,
                "{name}: hosts"
            );
        }
    }
}
