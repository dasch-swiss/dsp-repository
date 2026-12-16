//! The forms a realisation does not display, and the gaps around them.
//!
//! [`not_displayed`] names the elements whose form the selected level leaves out. They stay in
//! the event stream (the DOM keeps them); [`merge_gaps`] then takes their [`RenderEvent::Space`]
//! events out of the stream as if the elements were absent, and the whitespace rules treat them
//! as absent too.

use std::collections::HashSet;

use crate::config::realisation::{PlaceKind, NONE_LEVEL};
use crate::ir::{NodeId, RenderEvent};
use crate::processing::realisation::{form_of, place_levels, places_of, Declaration, Parent, SelectedLevels};
use crate::processing::whitespace::partners;

/// The elements whose form the selected level does not display.
///
/// - A form child of a pair place that is not at the selected level: `rdg` when `lem` is selected.
/// - An optional element, at level `none`.
/// - A value place contributes nothing: substitution handles it.
/// - A parent without the selected level's form, or a level the place does not have, contributes
///   nothing.
/// - A form not displayed takes its whole subtree: nothing nested in it is looked at.
pub fn not_displayed(events: &[RenderEvent], decl: &Declaration, selected: &SelectedLevels) -> HashSet<NodeId> {
    let mut hidden = HashSet::new();
    if selected.iter().next().is_none() {
        return hidden;
    }
    let partner = partners(events);

    let mut children: Vec<Vec<&str>> = vec![Vec::new(); events.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (i, event) in events.iter().enumerate() {
        match event {
            RenderEvent::Open { name, .. } => {
                if let Some(&parent) = stack.last() {
                    children[parent].push(name);
                }
                stack.push(i);
            }
            RenderEvent::Close { .. } => {
                stack.pop();
            }
            _ => {}
        }
    }

    let mut parents: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < events.len() {
        match &events[i] {
            RenderEvent::Open { node_id, name, .. } => {
                let parent = parents.last().map(|&p| match &events[p] {
                    RenderEvent::Open { name, .. } => Parent { element: name, children: &children[p] },
                    _ => unreachable!("a parent index points at an Open"),
                });
                if is_not_displayed(decl, selected, name, &children[i], parent) {
                    hidden.insert(*node_id);
                    i = partner[i].map_or(events.len(), |end| end + 1);
                    continue;
                }
                parents.push(i);
            }
            RenderEvent::Close { .. } => {
                parents.pop();
            }
            _ => {}
        }
        i += 1;
    }
    hidden
}

fn is_not_displayed(
    decl: &Declaration,
    selected: &SelectedLevels,
    element: &str,
    children: &[&str],
    parent: Option<Parent<'_>>,
) -> bool {
    if let Some(found) = parent.and_then(|p| form_of(decl, p, element)) {
        if let Some(level) = selected.level_of(found.realisation) {
            let levels = place_levels(found.place);
            if levels.contains(level) && level.as_str() != element {
                return true;
            }
        }
    }
    places_of(decl, element, children, parent).iter().any(|found| {
        matches!(found.place.kind(), PlaceKind::Optional)
            && selected
                .level_of(found.realisation)
                .is_some_and(|level| level.as_str() == NONE_LEVEL)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Space,
    Print,
    Element { hidden: bool, empty: bool, has_hidden: bool },
}

#[derive(Clone, Copy)]
struct Item {
    start: usize,
    end: usize,
    kind: Kind,
}

impl Item {
    fn is_space(&self) -> bool {
        self.kind == Kind::Space
    }

    /// An element that prints nothing at the selected level.
    fn prints_nothing(&self) -> bool {
        matches!(self.kind, Kind::Element { hidden, empty, .. } if hidden || empty)
    }

    fn has_hidden(&self) -> bool {
        matches!(self.kind, Kind::Element { hidden, has_hidden, .. } if hidden || has_hidden)
    }
}

struct Scan<'a> {
    events: &'a [RenderEvent],
    partner: Vec<Option<usize>>,
    /// Event `i` lies inside a hidden subtree.
    dead: Vec<bool>,
    /// `live_prints[k]`: printing events outside hidden subtrees among the first `k` events.
    live_prints: Vec<usize>,
    /// `hidden_roots[k]`: hidden subtrees opened among the first `k` events.
    hidden_roots: Vec<usize>,
}

fn is_print(event: &RenderEvent) -> bool {
    matches!(
        event,
        RenderEvent::Text { .. } | RenderEvent::LabelInsert { .. } | RenderEvent::IiifImages { .. }
    )
}

impl<'a> Scan<'a> {
    fn new(events: &'a [RenderEvent], hidden: &HashSet<NodeId>) -> Self {
        let partner = partners(events);
        let mut dead = vec![false; events.len()];
        let mut root = vec![false; events.len()];
        for (i, event) in events.iter().enumerate() {
            if let RenderEvent::Open { node_id, .. } = event {
                if hidden.contains(node_id) && !dead[i] {
                    root[i] = true;
                    let end = partner[i].unwrap_or(events.len() - 1);
                    dead[i..=end].fill(true);
                }
            }
        }
        let mut live_prints = vec![0; events.len() + 1];
        let mut hidden_roots = vec![0; events.len() + 1];
        for (i, event) in events.iter().enumerate() {
            live_prints[i + 1] = live_prints[i] + usize::from(!dead[i] && is_print(event));
            hidden_roots[i + 1] = hidden_roots[i] + usize::from(root[i]);
        }
        Self { events, partner, dead, live_prints, hidden_roots }
    }

    /// The items at one depth of `events[lo..hi]`.
    fn items(&self, lo: usize, hi: usize) -> Vec<Item> {
        let mut items = Vec::new();
        let mut i = lo;
        while i < hi {
            let (end, kind) = match &self.events[i] {
                RenderEvent::Space => (i, Kind::Space),
                RenderEvent::Open { .. } => {
                    let end = self.partner[i].filter(|&e| e < hi).unwrap_or(hi - 1);
                    let hidden = self.dead[i];
                    let prints = self.live_prints[end + 1] - self.live_prints[i] > 0;
                    let has_hidden = self.hidden_roots[end + 1] - self.hidden_roots[i] > 0;
                    (end, Kind::Element { hidden, empty: !hidden && !prints, has_hidden })
                }
                RenderEvent::Close { .. } => {
                    i += 1;
                    continue;
                }
                _ => (i, Kind::Print),
            };
            items.push(Item { start: i, end, kind });
            i = end + 1;
        }
        items
    }

    /// Whether a space opens the item's content before anything is printed in it.
    fn leading_edge(&self, item: &Item) -> bool {
        for event in &self.events[item.start + 1..item.end] {
            if matches!(event, RenderEvent::Space) {
                return true;
            }
            if is_print(event) {
                return false;
            }
        }
        false
    }

    /// Whether a space closes the item's content after the last thing printed in it.
    fn trailing_edge(&self, item: &Item) -> bool {
        for event in self.events[item.start + 1..item.end].iter().rev() {
            if matches!(event, RenderEvent::Space) {
                return true;
            }
            if is_print(event) {
                return false;
            }
        }
        false
    }

    fn level(&self, lo: usize, hi: usize, drop: &mut [bool], insert: &mut [bool]) {
        let items = self.items(lo, hi);
        let mut k = 0;
        while k < items.len() {
            if !items[k].prints_nothing() {
                if matches!(items[k].kind, Kind::Element { .. }) {
                    self.level(items[k].start + 1, items[k].end, drop, insert);
                }
                k += 1;
                continue;
            }
            let mut last = k;
            for (j, item) in items.iter().enumerate().skip(k + 1) {
                if item.prints_nothing() {
                    last = j;
                } else if !item.is_space() {
                    break;
                }
            }
            if items[k..=last].iter().any(Item::has_hidden) {
                self.merge_run(&items, k, last, drop, insert);
            }
            k = last + 1;
        }
    }

    /// One run of items that print nothing, `items[first..=last]`, with a hidden form in it.
    ///
    /// Its own gaps go. Around it, one space stays where the run had one on both sides at its
    /// level, and none otherwise; a run at the start or end of its parent leaves the gap there as
    /// it is, since the parent's own neighbours decide.
    fn merge_run(&self, items: &[Item], first: usize, last: usize, drop: &mut [bool], insert: &mut [bool]) {
        let (run_start, run_end) = (items[first].start, items[last].end);
        let span = &self.events[run_start..=run_end];
        for (flag, event) in drop[run_start..=run_end].iter_mut().zip(span) {
            if matches!(event, RenderEvent::Space) {
                *flag = true;
            }
        }
        let at_start = items[..first].iter().all(Item::is_space);
        let at_end = items[last + 1..].iter().all(Item::is_space);
        if at_start || at_end {
            return;
        }
        let before = items[..first].iter().rev().take_while(|i| i.is_space()).count();
        let after = items[last + 1..].iter().take_while(|i| i.is_space()).count();
        for item in items[first - before..first].iter().chain(&items[last + 1..last + 1 + after]) {
            drop[item.start] = true;
        }
        let left = before > 0 || self.leading_edge(&items[first]);
        let right = after > 0 || self.trailing_edge(&items[last]);
        if left && right {
            insert[run_start] = true;
        }
    }
}

/// `events` as if every hidden subtree were absent, as far as gaps go.
///
/// The hidden elements stay in the stream; only [`RenderEvent::Space`] events are dropped or
/// moved:
/// - Those inside a hidden subtree are dropped.
/// - A run of siblings that prints nothing and holds a hidden form (`<app><lem/><rdg>Y</rdg></app>`
///   with `rdg` hidden and `lem` empty, or one hidden `del`) keeps one space where it had a space
///   on each side, counting one inside its first or last hidden subtree at the edge, and none
///   otherwise.
///
/// With nothing hidden the stream comes back unchanged.
pub fn merge_gaps(events: &[RenderEvent], hidden: &HashSet<NodeId>) -> Vec<RenderEvent> {
    if hidden.is_empty() || events.is_empty() {
        return events.to_vec();
    }
    let scan = Scan::new(events, hidden);
    if !scan.dead.contains(&true) {
        return events.to_vec();
    }
    let mut drop = vec![false; events.len()];
    let mut insert = vec![false; events.len()];
    for (i, event) in events.iter().enumerate() {
        if scan.dead[i] && matches!(event, RenderEvent::Space) {
            drop[i] = true;
        }
    }
    scan.level(0, events.len(), &mut drop, &mut insert);

    let mut out = Vec::with_capacity(events.len());
    for (i, event) in events.iter().enumerate() {
        if insert[i] {
            out.push(RenderEvent::Space);
        }
        if !drop[i] {
            out.push(event.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use proptest::prelude::*;

    use super::*;
    use crate::config::realisation::{LevelSelector, Realisation, RealisationName, ViewRealisation, ViewRealisations};
    use crate::config::WhitespaceRule;
    use crate::processing::realisation::{analyse, select_levels};
    use crate::processing::whitespace::{apply_whitespace_rules, compile, events_to_text, WhitespaceRules};

    /// Events from `<name>`, `</name>`, `~` (a Space), `<name/>` and text. Elements are numbered
    /// from 1 in the order they open.
    fn events(src: &str) -> Vec<RenderEvent> {
        let mut out = Vec::new();
        let mut next_id = 1;
        let mut rest = src;
        while !rest.is_empty() {
            if let Some(tail) = rest.strip_prefix('~') {
                out.push(RenderEvent::Space);
                rest = tail;
            } else if let Some(tail) = rest.strip_prefix('<') {
                let (tag, tail) = tail.split_once('>').unwrap();
                rest = tail;
                if let Some(name) = tag.strip_prefix('/') {
                    out.push(RenderEvent::Close { name: name.into(), namespace: None });
                    continue;
                }
                let name = tag.trim_end_matches('/');
                out.push(RenderEvent::Open {
                    node_id: NodeId(next_id),
                    name: name.into(),
                    namespace: None,
                    xml_id: None,
                    durable_id: None,
                    datei_attrs: vec![],
                    attrs: vec![],
                });
                next_id += 1;
                if tag.ends_with('/') {
                    out.push(RenderEvent::Close { name: name.into(), namespace: None });
                }
            } else {
                let end = rest.find(['<', '~']).unwrap_or(rest.len());
                out.push(RenderEvent::Text { node_id: NodeId(0), text: rest[..end].into() });
                rest = &rest[end..];
            }
        }
        out
    }

    fn declaration(places: &[&str]) -> Declaration {
        #[derive(serde::Deserialize)]
        struct Doc {
            realisation: Vec<Realisation>,
        }
        let text: String = places
            .iter()
            .enumerate()
            .map(|(n, place)| format!("[[realisation]]\nname = \"r{n}\"\nplaces = [ {place} ]\n"))
            .collect();
        analyse(&toml::from_str::<Doc>(&text).unwrap().realisation)
    }

    const APP: &str = r#"{ element = "app", forms = ["lem", "rdg"] }"#;
    const CHOICE: &str = r#"{ element = "choice", forms = ["sic", "corr"] }"#;
    const DEL: &str = r#"{ element = "del", optional = true }"#;

    fn selected(decl: &Declaration, levels: &[(&str, &str)]) -> SelectedLevels {
        let view: ViewRealisations = levels
            .iter()
            .map(|(name, level)| {
                (
                    RealisationName::try_from(name.to_string()).unwrap(),
                    ViewRealisation {
                        level: Some(LevelSelector::try_from(level.to_string()).unwrap()),
                        substitute: false,
                    },
                )
            })
            .collect();
        select_levels(decl, &view, &[])
    }

    fn visible(events: &[RenderEvent], hidden: &HashSet<NodeId>) -> String {
        let mut keep = Vec::new();
        let mut skip_until = 0;
        let partner = partners(events);
        for (i, event) in events.iter().enumerate() {
            if i < skip_until {
                continue;
            }
            if let RenderEvent::Open { node_id, .. } = event {
                if hidden.contains(node_id) {
                    skip_until = partner[i].map_or(events.len(), |end| end + 1);
                    continue;
                }
            }
            keep.push(event.clone());
        }
        events_to_text(&keep)
    }

    /// The visible text of `src` with `places` declared and `levels` selected.
    fn shown(src: &str, places: &[&str], levels: &[(&str, &str)]) -> String {
        let decl = declaration(places);
        let selected = selected(&decl, levels);
        let stream = events(src);
        let hidden = not_displayed(&stream, &decl, &selected);
        let merged = merge_gaps(&stream, &hidden);
        let out = apply_whitespace_rules(merged, &WhitespaceRules::default(), &HashMap::new(), &hidden);
        visible(&out, &hidden)
    }

    const APP_SRC: &str = "X~<app><lem/><rdg>Y</rdg></app>,";

    #[test]
    fn test_merge_gaps_app_with_empty_lem_at_lem_drops_the_space_before_the_comma() {
        assert_eq!(shown(APP_SRC, &[APP], &[("r0", "lem")]), "X,");
    }

    #[test]
    fn test_merge_gaps_app_with_no_level_keeps_the_stream() {
        assert_eq!(shown(APP_SRC, &[APP], &[]), "X Y,");
        let decl = declaration(&[APP]);
        let stream = events(APP_SRC);
        assert!(not_displayed(&stream, &decl, &selected(&decl, &[])).is_empty());
        assert_eq!(merge_gaps(&stream, &HashSet::new()), stream);
    }

    #[test]
    fn test_merge_gaps_app_at_rdg_shows_the_reading() {
        assert_eq!(shown(APP_SRC, &[APP], &[("r0", "rdg")]), "X Y,");
    }

    #[test]
    fn test_merge_gaps_deletion_between_spaces_leaves_one_space_at_none() {
        assert_eq!(shown("X~<del>doch</del>~Y", &[DEL], &[("r0", "none")]), "X Y");
        let merged = {
            let decl = declaration(&[DEL]);
            let stream = events("X~<del>doch</del>~Y");
            let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "none")]));
            merge_gaps(&stream, &hidden)
        };
        let spaces = merged.iter().filter(|e| matches!(e, RenderEvent::Space)).count();
        assert_eq!(spaces, 1);
    }

    #[test]
    fn test_merge_gaps_deletion_at_its_own_level_is_unchanged() {
        assert_eq!(shown("X~<del>doch</del>~Y", &[DEL], &[("r0", "del")]), "X doch Y");
    }

    #[test]
    fn test_merge_gaps_deletion_with_inner_leading_space_counts_it_as_the_gap_before() {
        assert_eq!(shown("X<del>~doch</del>~Y", &[DEL], &[("r0", "none")]), "X Y");
    }

    #[test]
    fn test_merge_gaps_deletion_before_punctuation_drops_the_space_before_it() {
        assert_eq!(shown("X~<del>doch</del>,", &[DEL], &[("r0", "none")]), "X,");
    }

    #[test]
    fn test_merge_gaps_sic_corr_switch_spacing_in_both_states() {
        let src = "X~<choice><sic>a</sic><corr>b</corr></choice>~Y";
        assert_eq!(shown(src, &[CHOICE], &[("r0", "corr")]), "X b Y");
        assert_eq!(shown(src, &[CHOICE], &[("r0", "sic")]), "X a Y");
        let glued = "X<choice><sic>a</sic><corr>b</corr></choice>Y";
        assert_eq!(shown(glued, &[CHOICE], &[("r0", "corr")]), "XbY");
        assert_eq!(shown(glued, &[CHOICE], &[("r0", "sic")]), "XaY");
    }

    #[test]
    fn test_not_displayed_names_the_forms_not_at_the_selected_level() {
        let decl = declaration(&[CHOICE]);
        let stream = events("<choice><sic>a</sic><corr>b</corr></choice>");
        let at = |level| not_displayed(&stream, &decl, &selected(&decl, &[("r0", level)]));
        assert_eq!(at("corr"), HashSet::from([NodeId(2)]));
        assert_eq!(at("sic"), HashSet::from([NodeId(3)]));
    }

    #[test]
    fn test_not_displayed_parent_without_the_selected_form_contributes_nothing() {
        let decl = declaration(&[CHOICE]);
        let stream = events("<choice><sic>a</sic></choice>");
        assert!(not_displayed(&stream, &decl, &selected(&decl, &[("r0", "corr")])).is_empty());
    }

    #[test]
    fn test_not_displayed_level_the_place_lacks_contributes_nothing() {
        let decl = declaration(&[CHOICE, DEL]);
        let stream = events("<choice><sic>a</sic><corr>b</corr></choice><del>x</del>");
        assert!(not_displayed(&stream, &decl, &selected(&decl, &[("r0", "none")])).is_empty());
    }

    #[test]
    fn test_not_displayed_value_place_contributes_nothing() {
        let decl = declaration(&[r#"{ element = "w", attribute = "norm" }"#]);
        let stream = events("<w>a</w>");
        assert!(not_displayed(&stream, &decl, &selected(&decl, &[("r0", "norm")])).is_empty());
    }

    #[test]
    fn test_not_displayed_realisation_nested_in_a_hidden_form_takes_no_part() {
        let decl = declaration(&[APP, CHOICE]);
        let stream = events("<app><lem>a</lem><rdg><choice><sic>s</sic><corr>c</corr></choice></rdg></app>");
        let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "lem"), ("r1", "corr")]));
        assert_eq!(hidden, HashSet::from([NodeId(3)]));
    }

    #[test]
    fn test_not_displayed_realisation_nested_in_a_shown_form_still_hides() {
        let decl = declaration(&[APP, CHOICE]);
        let stream = events("<app><lem><choice><sic>s</sic><corr>c</corr></choice></lem><rdg>r</rdg></app>");
        let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "lem"), ("r1", "corr")]));
        assert_eq!(hidden, HashSet::from([NodeId(4), NodeId(6)]));
    }

    #[test]
    fn test_merge_gaps_keeps_hidden_elements_in_the_stream() {
        let decl = declaration(&[APP]);
        let stream = events(APP_SRC);
        let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "lem")]));
        let merged = merge_gaps(&stream, &hidden);
        let without_spaces = |s: &[RenderEvent]| {
            s.iter()
                .filter(|e| !matches!(e, RenderEvent::Space))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(without_spaces(&merged), without_spaces(&stream));
        assert!(merged.len() < stream.len());
    }

    fn word_rule() -> WhitespaceRules {
        compile(&[WhitespaceRule {
            after: "tei-hi".into(),
            unless_own_text: None,
            unless_next: vec![],
            look_past: vec![],
        }])
        .unwrap()
    }

    #[derive(Debug, Clone)]
    enum Item {
        Word(String),
        Space,
        Hi(String),
    }

    fn item() -> impl Strategy<Value = Item> {
        prop_oneof![
            "[a-z]{1,3}".prop_map(Item::Word),
            Just(Item::Space),
            "[a-z]{1,3}".prop_map(Item::Hi),
        ]
    }

    fn render(items: &[Item]) -> String {
        items
            .iter()
            .map(|i| match i {
                Item::Word(w) => w.clone(),
                Item::Space => "~".to_string(),
                Item::Hi(w) => format!("<hi>{w}</hi>"),
            })
            .collect()
    }

    proptest! {
        /// The visible text with one `del` hidden equals that of the stream without it, where the
        /// removal keeps one space exactly when both its sides had one.
        #[test]
        fn test_merge_gaps_visible_text_equals_the_stream_with_the_element_removed(
            before in prop::collection::vec(item(), 0..6),
            after in prop::collection::vec(item(), 0..6),
            lead in any::<bool>(),
            trail in any::<bool>(),
            inner in "[a-z]{1,3}",
        ) {
            let inside = format!("{}{inner}{}", if lead { "~" } else { "" }, if trail { "~" } else { "" });
            let src = format!("{}<del>{inside}</del>{}", render(&before), render(&after));
            let stream = events(&src);
            let hidden: HashSet<NodeId> = stream
                .iter()
                .filter_map(|e| match e {
                    RenderEvent::Open { node_id, name, .. } if name == "del" => Some(*node_id),
                    _ => None,
                })
                .collect();
            let rules = word_rule();
            let merged = merge_gaps(&stream, &hidden);
            let actual = visible(&apply_whitespace_rules(merged, &rules, &HashMap::new(), &hidden), &hidden);

            let at_start = before.iter().all(|i| matches!(i, Item::Space));
            let at_end = after.iter().all(|i| matches!(i, Item::Space));
            let mut head = before.clone();
            let mut tail = after.clone();
            let mut gap = String::new();
            if at_start || at_end {
                // The outer gaps stay as they are.
            } else {
                let had_before = matches!(head.last(), Some(Item::Space)) || lead;
                let had_after = matches!(tail.first(), Some(Item::Space)) || trail;
                while matches!(head.last(), Some(Item::Space)) { head.pop(); }
                while matches!(tail.first(), Some(Item::Space)) { tail.remove(0); }
                if had_before && had_after { gap.push('~'); }
            }
            let reference = format!("{}{gap}{}", render(&head), render(&tail));
            let expected = events_to_text(&apply_whitespace_rules(
                events(&reference),
                &rules,
                &HashMap::new(),
                &HashSet::new(),
            ));
            prop_assert_eq!(actual, expected);
        }
    }
}
